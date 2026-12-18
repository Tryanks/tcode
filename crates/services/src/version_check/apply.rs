use std::io::Read as _;
use std::path::{Path, PathBuf};

const APPLY_UPDATE: &str = "--apply-update";

pub fn handle_cli() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("{}", tcode_protocol::app_version());
            Some(0)
        }
        [flag, staged, target] if flag == APPLY_UPDATE => {
            match install(Path::new(staged), Path::new(target)) {
                Ok(()) => Some(0),
                Err(error) => {
                    eprintln!("{error}");
                    Some(1)
                }
            }
        }
        _ => {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::fs::remove_file(previous_of(&exe));
            }
            None
        }
    }
}

pub fn previous_of(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".previous");
    target.with_file_name(name)
}

pub fn extract(archive: &Path, inner: &str, to: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive)
        .map_err(|error| format!("could not open {}: {error}", archive.display()))?;
    let unreadable =
        |error: &dyn std::fmt::Display| format!("could not read {}: {error}", archive.display());
    let mut bytes = Vec::new();
    if archive.extension().is_some_and(|ext| ext == "zip") {
        let mut zip = zip::ZipArchive::new(file).map_err(|error| unreadable(&error))?;
        let mut entry = zip.by_name(inner).map_err(|error| unreadable(&error))?;
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| unreadable(&error))?;
    } else {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        let entries = tar.entries().map_err(|error| unreadable(&error))?;
        let mut found = false;
        for entry in entries {
            let mut entry = entry.map_err(|error| unreadable(&error))?;
            if entry.path().is_ok_and(|path| path == Path::new(inner)) {
                entry
                    .read_to_end(&mut bytes)
                    .map_err(|error| unreadable(&error))?;
                found = true;
                break;
            }
        }
        if !found {
            return Err(unreadable(&format!("{inner} is missing")));
        }
    }
    std::fs::write(to, &bytes)
        .map_err(|error| format!("could not write {}: {error}", to.display()))?;
    executable(to)
}

#[cfg(unix)]
fn executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("could not mark {} executable: {error}", path.display()))
}

#[cfg(not(unix))]
fn executable(_: &Path) -> Result<(), String> {
    Ok(())
}

pub fn preflight(binary: &Path, version: &str) -> Result<(), String> {
    let output = crate::process::command(binary)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("the downloaded Tcode {version} does not start: {error}"))?;
    let reported = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || reported.trim() != version {
        return Err(format!(
            "the downloaded Tcode reports {:?} where {version} was expected",
            reported.trim()
        ));
    }
    Ok(())
}

pub fn install(staged: &Path, target: &Path) -> Result<(), String> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let incoming = target.with_file_name(format!(".{name}.incoming"));
    std::fs::copy(staged, &incoming).map_err(|error| {
        format!(
            "could not copy the update next to {}: {error}",
            target.display()
        )
    })?;
    executable(&incoming)?;
    let previous = previous_of(target);
    let _ = std::fs::remove_file(&previous);
    if let Err(error) = std::fs::rename(target, &previous) {
        let _ = std::fs::remove_file(&incoming);
        return Err(format!(
            "could not move {} aside: {error}",
            target.display()
        ));
    }
    if let Err(error) = std::fs::rename(&incoming, target) {
        let _ = std::fs::rename(&previous, target);
        let _ = std::fs::remove_file(&incoming);
        return Err(format!("could not put the update in place: {error}"));
    }
    Ok(())
}

pub fn install_elevated(staged: &Path, target: &Path) -> Result<(), String> {
    let mut command = if cfg!(target_os = "linux") {
        let mut command = crate::process::command("pkexec");
        command
            .arg(staged)
            .arg(APPLY_UPDATE)
            .arg(staged)
            .arg(target);
        command
    } else if cfg!(windows) {
        let quote = |text: &str| format!("'{}'", text.replace('\'', "''"));
        let arguments = format!(
            "{APPLY_UPDATE} \"{}\" \"{}\"",
            staged.display(),
            target.display()
        );
        let mut command = crate::process::command("powershell");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!(
                "$p = Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
                quote(&staged.display().to_string()),
                quote(&arguments),
            ),
        ]);
        command
    } else {
        return Err("this system has no way to ask for administrator rights".into());
    };
    let output = command
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("could not ask for administrator rights: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(match said.trim() {
        "" => "the update was not given administrator rights".into(),
        said => said.to_owned(),
    })
}

pub fn staging_dir(version: &str) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "tcode-update-{version}-{}-{nanos}",
        std::process::id()
    ));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    Ok(dir)
}

pub fn deliver(file: &Path, name: &str) -> Result<PathBuf, String> {
    let downloads = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
        .ok_or("this account has no Downloads folder")?;
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let to = (0..)
        .map(|n| match n {
            0 => downloads.join(name),
            n => downloads.join(format!("{stem} ({n}).{ext}")),
        })
        .find(|path| !path.exists())
        .expect("an unused name exists");
    if std::fs::rename(file, &to).is_err() {
        std::fs::copy(file, &to)
            .map_err(|error| format!("could not save {}: {error}", to.display()))?;
        let _ = std::fs::remove_file(file);
    }
    Ok(to)
}

pub fn open(path: &Path) -> Result<(), String> {
    crate::process::command("open")
        .arg(path)
        .spawn()
        .map(drop)
        .map_err(|error| format!("could not open {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tcode-apply-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn install_keeps_the_running_binary_beside_the_update() {
        let dir = scratch();
        let target = dir.join("tcode");
        let staged = dir.join("staged");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&staged, b"new").unwrap();

        install(&staged, &target).unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_eq!(std::fs::read(previous_of(&target)).unwrap(), b"old");
        assert!(!dir.join(".tcode.incoming").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn extract_takes_the_named_binary_from_each_archive_the_release_ships() {
        let dir = scratch();
        let tarball = dir.join("tcode-0.6.1-linux-x64.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(
                std::fs::File::create(&tarball).unwrap(),
                flate2::Compression::fast(),
            );
            let mut tar = tar::Builder::new(gz);
            for (path, body) in [
                ("tcode-0.6.1-linux-x64/README.txt", &b"readme"[..]),
                ("tcode-0.6.1-linux-x64/bin/tcode", &b"binary"[..]),
            ] {
                let mut header = tar::Header::new_gnu();
                header.set_size(body.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                tar.append_data(&mut header, path, body).unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
        }
        let zipped = dir.join("tcode-0.6.1-windows-x64.zip");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&zipped).unwrap());
            for (path, body) in [("README.txt", &b"readme"[..]), ("tcode.exe", &b"exe"[..])] {
                zip.start_file(path, zip::write::SimpleFileOptions::default())
                    .unwrap();
                std::io::Write::write_all(&mut zip, body).unwrap();
            }
            zip.finish().unwrap();
        }

        let out = dir.join("out");
        extract(&tarball, "tcode-0.6.1-linux-x64/bin/tcode", &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"binary");
        extract(&zipped, "tcode.exe", &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"exe");
        assert!(extract(&tarball, "tcode-0.6.1-linux-x64/bin/missing", &out).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
