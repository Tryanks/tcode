use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest as _, Sha256};

pub fn fetch(
    urls: &[String],
    size: u64,
    sha256: &str,
    to: &Path,
    mut progress: impl FnMut(u64) -> bool,
) -> Result<(), String> {
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_per_read(Some(Duration::from_secs(30)));
    if let Some(proxy) = crate::proxy::proxy()? {
        config = config.proxy(Some(proxy));
    }
    let agent = config.build().new_agent();
    let unwritable = |error| format!("could not write {}: {error}", to.display());
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(to)
        .map_err(unwritable)?;
    let mut hasher = Sha256::new();
    let mut done = 0;
    let mut buffer = vec![0; 256 * 1024];
    loop {
        match file.read(&mut buffer).map_err(unwritable)? {
            0 => break,
            read => {
                hasher.update(&buffer[..read]);
                done += read as u64;
            }
        }
    }

    let mut failures = Vec::new();
    for url in urls {
        if done == size {
            break;
        }
        let response = match agent
            .get(url.as_str())
            .header("User-Agent", "tcode")
            .header("Accept-Encoding", "identity")
            .header("Range", format!("bytes={done}-"))
            .call()
        {
            Ok(response) => response,
            Err(error) => {
                failures.push(format!("could not fetch {url}: {error}"));
                continue;
            }
        };
        match response.status().as_u16() {
            206 => {}
            200 => {
                file.set_len(0).map_err(unwritable)?;
                hasher = Sha256::new();
                done = 0;
            }
            status => {
                failures.push(format!("{url} answered {status}"));
                continue;
            }
        }
        let mut body = response
            .into_body()
            .into_reader()
            .take(size.saturating_sub(done));
        while done < size {
            if !progress(done) {
                return Err("the download was cancelled".into());
            }
            match body.read(&mut buffer) {
                Ok(0) => {
                    failures.push(format!("{url} ended after {done} of {size} bytes"));
                    break;
                }
                Ok(read) => {
                    file.write_all(&buffer[..read]).map_err(unwritable)?;
                    hasher.update(&buffer[..read]);
                    done += read as u64;
                }
                Err(error) => {
                    failures.push(format!("{url} stopped: {error}"));
                    break;
                }
            }
        }
    }
    if done < size {
        return Err(failures.join("; "));
    }
    file.sync_all().map_err(unwritable)?;
    drop(file);
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if done != size || !digest.eq_ignore_ascii_case(sha256) {
        let _ = std::fs::remove_file(to);
        return Err(format!(
            "what was downloaded to {} is not what was published (size {done} of {size}, sha256 {digest})",
            to.display()
        ));
    }
    progress(done);
    Ok(())
}

pub fn gunzip(archive: &Path, to: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| {
        format!(
            "could not unpack {} into {}: {error}",
            archive.display(),
            to.display()
        )
    };
    let file = std::fs::File::open(archive).map_err(failed)?;
    let mut unpacked = std::fs::File::create(to).map_err(failed)?;
    std::io::copy(&mut flate2::read::GzDecoder::new(file), &mut unpacked).map_err(failed)?;
    unpacked.sync_all().map_err(failed)
}

pub fn unpack(archive: &Path, dir: &str, to: &Path) -> Result<(), String> {
    let failed = |error: &dyn std::fmt::Display| {
        format!(
            "could not unpack {} into {}: {error}",
            archive.display(),
            to.display()
        )
    };
    let file = std::fs::File::open(archive).map_err(|error| failed(&error))?;
    std::fs::create_dir_all(to).map_err(|error| failed(&error))?;
    let name = |path: &Path| {
        path.parent()
            .filter(|parent| *parent == Path::new(dir))
            .and(path.file_name())
            .map(|name| to.join(name))
    };
    let write = |entry: &mut dyn std::io::Read, path: &Path| {
        let mut file = std::fs::File::create(path).map_err(|error| failed(&error))?;
        std::io::copy(entry, &mut file).map_err(|error| failed(&error))?;
        Ok::<_, String>(())
    };
    if archive
        .extension()
        .is_some_and(|extension| extension == "zip")
    {
        let mut zip = zip::ZipArchive::new(file).map_err(|error| failed(&error))?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(|error| failed(&error))?;
            let path = entry.enclosed_name().filter(|_| entry.is_file());
            if let Some(to) = path.as_deref().and_then(name) {
                write(&mut entry, &to)?;
            }
        }
    } else {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for entry in tar.entries().map_err(|error| failed(&error))? {
            let mut entry = entry.map_err(|error| failed(&error))?;
            let path = entry.path().map_err(|error| failed(&error))?.into_owned();
            if entry.header().entry_type().is_file()
                && let Some(to) = name(&path)
            {
                write(&mut entry, &to)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader};

    const PUBLISHED: &[u8] = b"published";

    fn host(answer: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/model", listener.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let range = BufReader::new(&stream)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .find_map(|line| line.strip_prefix("range: bytes=").map(str::to_owned))
                .unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
            range
        });
        (url, asked)
    }

    fn fetch_published(urls: &[String], to: &Path) -> Result<(), String> {
        let sha256 = "b04e5ea201bb040cae53f693f6a38a3e00b62da6039ca248fecd59b7fc842894";
        fetch(urls, PUBLISHED.len() as u64, sha256, to, |_| true)
    }

    #[test]
    fn a_download_goes_on_where_one_address_broke_off_and_only_the_published_file_stays() {
        let to = std::env::temp_dir().join(format!("tcode-download-{}", std::process::id()));
        let (broken, _) = host("HTTP/1.1 206 OK\r\ncontent-length: 9\r\n\r\npubl");
        let (mirror, asked) = host("HTTP/1.1 206 OK\r\ncontent-length: 5\r\n\r\nished");
        fetch_published(&[broken, mirror], &to).unwrap();
        assert_eq!(asked.join().unwrap(), "4-");
        assert_eq!(std::fs::read(&to).unwrap(), PUBLISHED);

        std::fs::remove_file(&to).unwrap();
        let (altered, _) = host("HTTP/1.1 206 OK\r\ncontent-length: 9\r\n\r\npubLished");
        assert!(fetch_published(&[altered], &to).is_err());
        assert!(!to.exists());
    }

    #[test]
    fn only_the_files_directly_in_the_named_directory_are_unpacked() {
        let scratch = std::env::temp_dir().join(format!("tcode-unpack-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let entries = [
            ("package/library", &b"library"[..]),
            ("package/licenses/LICENSE", &b"license"[..]),
            ("package-1.0.dist-info/RECORD", &b"record"[..]),
            ("library", &b"elsewhere"[..]),
        ];
        let zipped = scratch.join("package.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zipped).unwrap());
        for (path, body) in entries {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
        let tarball = scratch.join("package.tar.gz");
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            std::fs::File::create(&tarball).unwrap(),
            flate2::Compression::fast(),
        ));
        for (path, body) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, path, body).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();

        for archive in [zipped, tarball] {
            let to = scratch.join("unpacked");
            unpack(&archive, "package", &to).unwrap();
            let unpacked: Vec<_> = std::fs::read_dir(&to)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(unpacked, ["library"], "{}", archive.display());
            assert_eq!(std::fs::read(to.join("library")).unwrap(), b"library");
            std::fs::remove_dir_all(&to).unwrap();
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }
}
