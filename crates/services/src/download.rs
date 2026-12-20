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

    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_per_read(Some(Duration::from_secs(30)))
        .build()
        .new_agent();
    let mut failures = Vec::new();
    for url in urls {
        if done == size {
            break;
        }
        let response = match agent
            .get(url)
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
}
