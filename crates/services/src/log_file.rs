use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

const DIR: &str = "logs";
pub const DEFAULT_FILTER: &str = "warn,tcode_traverse=info";
const NAME: &str = "tcode.log";
const FILE_BYTES: u64 = 8 << 20;
const KEPT: usize = 2;

pub struct LogFile {
    path: PathBuf,
    file: File,
    written: u64,
    file_bytes: u64,
}

impl LogFile {
    pub fn open(data_dir: &Path) -> io::Result<Self> {
        Self::open_with(&data_dir.join(DIR), FILE_BYTES)
    }

    fn open_with(dir: &Path, file_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(NAME);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let written = file.metadata()?.len();
        Ok(Self {
            path,
            file,
            written,
            file_bytes,
        })
    }

    fn kept(&self, index: usize) -> PathBuf {
        self.path.with_extension(format!("log.{index}"))
    }

    fn rotate(&mut self) -> io::Result<()> {
        for index in (1..KEPT).rev() {
            let older = self.kept(index);
            if older.exists() {
                fs::rename(&older, self.kept(index + 1))?;
            }
        }
        fs::rename(&self.path, self.kept(1))?;
        self.file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.path)?;
        self.written = 0;
        Ok(())
    }
}

impl Write for LogFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written > 0 && self.written + buf.len() as u64 > self.file_bytes {
            self.rotate()?;
        }
        let written = self.file.write(buf)?;
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_run_keeps_the_newest_lines_within_the_kept_files() {
        let dir = std::env::temp_dir().join(format!("tcode-log-{}", uuid::Uuid::new_v4()));
        let mut log = LogFile::open_with(&dir, 100).unwrap();
        for index in 0..50 {
            writeln!(log, "line {index:02} of a long running host").unwrap();
        }
        let mut names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["tcode.log", "tcode.log.1", "tcode.log.2"]);
        let total: u64 = names
            .iter()
            .map(|name| fs::metadata(dir.join(name)).unwrap().len())
            .sum();
        assert!(total <= 3 * 100);
        let newest = fs::read_to_string(dir.join("tcode.log")).unwrap();
        assert!(newest.ends_with("line 49 of a long running host\n"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
