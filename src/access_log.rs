//! アクセスログをサイズ単位でローテーションする。
use std::{env, fs::{self, File, OpenOptions}, io::{self, Write}, path::{Path, PathBuf}};

pub fn config_value(name: &str, default: u64, allow_zero: bool) -> Result<u64, String> {
    let value = match env::var(name) {
        Ok(value) => value.parse::<u64>().map_err(|_| format!("{name} は整数で指定してください"))?,
        Err(env::VarError::NotPresent) => default,
        Err(_) => return Err(format!("{name} を読み取れません")),
    };
    if value == 0 && !allow_zero { return Err(format!("{name} は 1 以上を指定してください")); }
    Ok(value)
}

pub struct AccessLogWriter {
    directory: PathBuf,
    file_name: String,
    archive_prefix: String,
    max_size: u64,
    max_files: u64,
    size: u64,
    file: Option<File>,
}

impl AccessLogWriter {
    pub fn new(directory: impl AsRef<Path>, file_name: &str, max_size: u64, max_files: u64) -> io::Result<Self> {
        if max_size == 0 { return Err(io::Error::new(io::ErrorKind::InvalidInput, "ログサイズは 1 バイト以上必要です")); }
        let stem = file_name.strip_suffix(".log").filter(|s| !s.is_empty()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ACCESS_LOG_FILE_NAME は .log で終わるファイル名を指定してください"))?;
        let reserved = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
        if file_name.chars().any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)) || stem.ends_with([' ', '.']) || matches!(reserved.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9") {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "ACCESS_LOG_FILE_NAME に使用できない文字またはファイル名です"));
        }
        // 既定の退避ファイル名との互換性を維持する。
        let archive_prefix = if file_name == "access.log" { "Access" } else { stem }.to_owned();
        let directory = directory.as_ref().to_owned();
        fs::create_dir_all(&directory)?;
        let file = open_active(&directory, file_name)?;
        let size = file.metadata()?.len();
        let mut writer = Self { directory, file_name: file_name.to_owned(), archive_prefix, max_size, max_files, size, file: Some(file) };
        if size >= max_size { writer.rotate(time::OffsetDateTime::now_utc())?; }
        writer.prune()?;
        Ok(writer)
    }

    fn rotate(&mut self, now: time::OffsetDateTime) -> io::Result<()> {
        if self.size == 0 { return Ok(()); }
        let timestamp = format!("{:04}{:02}{:02}_{:02}{:02}{:02}", now.year(), u8::from(now.month()), now.day(), now.hour(), now.minute(), now.second());
        let mut sequence = 0u64;
        let destination = loop {
            let name = if sequence == 0 { format!("{}.{timestamp}.log", self.archive_prefix) } else { format!("{}.{timestamp}.{sequence:010}.log", self.archive_prefix) };
            let path = self.directory.join(name);
            if !path.exists() { break path; }
            sequence = sequence.checked_add(1).ok_or_else(|| io::Error::other("ログ番号が上限を超えました"))?;
        };
        // Windows では開いたファイルをリネームできないため、先にハンドルを閉じる。
        drop(self.file.take());
        if let Err(error) = fs::rename(self.directory.join(&self.file_name), destination) {
            self.file = open_active(&self.directory, &self.file_name).ok();
            return Err(error);
        }
        self.file = Some(open_active(&self.directory, &self.file_name)?);
        self.size = 0;
        self.prune()
    }

    fn prune(&self) -> io::Result<()> {
        if self.max_files == 0 { return Ok(()); }
        let mut files = archived_files(&self.directory, &self.archive_prefix)?;
        files.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        let excess = (files.len() as u64 + 1).saturating_sub(self.max_files) as usize;
        for (_, _, path) in files.into_iter().take(excess) { fs::remove_file(path)?; }
        Ok(())
    }

    fn write_at(&mut self, bytes: &[u8], now: time::OffsetDateTime) -> io::Result<usize> {
        if self.file.is_none() {
            let file = open_active(&self.directory, &self.file_name)?;
            self.size = file.metadata()?.len();
            self.file = Some(file);
        }
        // 1 件の記録は分割せず、上限を超える場合は書き込み前に切り替える。
        if self.size > 0 && self.size.saturating_add(bytes.len() as u64) > self.max_size { self.rotate(now)?; }
        let file = self.file.as_mut().ok_or_else(|| io::Error::other("ログファイルを開けません"))?;
        file.write_all(bytes)?;
        self.size = self.size.saturating_add(bytes.len() as u64);
        if self.size >= self.max_size { self.rotate(now)?; }
        Ok(bytes.len())
    }
}

impl Write for AccessLogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> { self.write_at(bytes, time::OffsetDateTime::now_utc()) }
    fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = &mut self.file { file.flush() } else { Ok(()) }
    }
}

fn open_active(directory: &Path, file_name: &str) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(directory.join(file_name))
}

// この形式の退避ファイルだけを削除対象とし、従来のログは変更しない。
fn archived_files(directory: &Path, prefix: &str) -> io::Result<Vec<(String, u64, PathBuf)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() { continue; }
        let name = entry.file_name(); let Some(name) = name.to_str() else { continue; };
        // Windows はファイル名の大小文字を区別しないので、日時の形式も確認する。
        let Some(rest) = name.strip_prefix(prefix).and_then(|s| s.strip_prefix('.')).and_then(|s| s.strip_suffix(".log")) else { continue; };
        let (timestamp, sequence) = match rest.split_once('.') {
            Some((timestamp, sequence)) if sequence.len() == 10 && sequence.bytes().all(|b| b.is_ascii_digit()) => (timestamp, sequence.parse::<u64>().unwrap_or(0)),
            Some(_) => continue,
            None => (rest, 0),
        };
        let old_format = timestamp.len() == 19 && timestamp.bytes().enumerate().all(|(i, b)| match i { 4 | 7 | 13 | 16 => b == b'-', 10 => b == b'_', _ => b.is_ascii_digit() });
        let new_format = timestamp.len() == 15 && timestamp.bytes().enumerate().all(|(i, b)| if i == 8 { b == b'_' } else { b.is_ascii_digit() });
        // 旧形式も保持数の対象とし、両形式を日時順で比較する。
        if old_format || new_format { files.push((timestamp.replace('-', ""), sequence, entry.path())); }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_size_and_preserves_complete_records() {
        let directory = tempfile::tempdir().unwrap();
        let now = time::OffsetDateTime::UNIX_EPOCH;
        let mut writer = AccessLogWriter::new(directory.path(), "access.log", 8, 0).unwrap();
        writer.write_at(b"one\n", now).unwrap();
        writer.write_at(b"two\n", now).unwrap();
        assert_eq!(fs::read_to_string(directory.path().join("Access.19700101_000000.log")).unwrap(), "one\ntwo\n");
        writer.write_at(b"123456789\n", now).unwrap();
        writer.write_at(b"last\n", now).unwrap();
        assert_eq!(fs::read_to_string(directory.path().join("Access.19700101_000000.0000000001.log")).unwrap(), "123456789\n");
        assert_eq!(fs::read_to_string(directory.path().join("access.log")).unwrap(), "last\n");
    }

    #[test]
    fn retains_only_configured_files_and_preserves_legacy_files() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("access.2026-01-01.0000000001.log"), "legacy").unwrap();
        let now = time::OffsetDateTime::UNIX_EPOCH;
        let mut writer = AccessLogWriter::new(directory.path(), "access.log", 2, 2).unwrap();
        writer.write_at(b"a\n", now).unwrap();
        writer.write_at(b"b\n", now).unwrap();
        assert_eq!(archived_files(directory.path(), "Access").unwrap().len(), 1);
        assert_eq!(fs::read_to_string(directory.path().join("Access.19700101_000000.0000000001.log")).unwrap(), "b\n");
        assert_eq!(fs::read_to_string(directory.path().join("access.2026-01-01.0000000001.log")).unwrap(), "legacy");
    }

    #[test]
    fn resumes_active_file_without_overwriting() {
        let directory = tempfile::tempdir().unwrap();
        { let mut writer = AccessLogWriter::new(directory.path(), "access.log", 5, 0).unwrap(); writer.write_all(b"1234").unwrap(); }
        { let mut writer = AccessLogWriter::new(directory.path(), "access.log", 5, 0).unwrap(); writer.write_all(b"56").unwrap(); }
        let archives = archived_files(directory.path(), "Access").unwrap();
        assert_eq!(archives.len(), 1);
        assert_eq!(fs::read_to_string(&archives[0].2).unwrap(), "1234");
        assert_eq!(fs::read_to_string(directory.path().join("access.log")).unwrap(), "56");
    }

    #[test]
    fn configurable_name_rotates_and_retains_only_matching_archives() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("Access.1970-01-01_00-00-00.log"), "other").unwrap();
        let now = time::OffsetDateTime::UNIX_EPOCH;
        let mut writer = AccessLogWriter::new(directory.path(), "server.log", 2, 2).unwrap();
        writer.write_at(b"a\n", now).unwrap();
        writer.write_at(b"b\n", now).unwrap();
        assert_eq!(fs::read_to_string(directory.path().join("server.19700101_000000.0000000001.log")).unwrap(), "b\n");
        assert!(directory.path().join("server.log").exists());
        assert_eq!(fs::read_to_string(directory.path().join("Access.1970-01-01_00-00-00.log")).unwrap(), "other");
        for name in ["../other.log", "C:\\other.log", "", ".log", "bad.txt", "CON.log"] {
            assert!(AccessLogWriter::new(directory.path(), name, 10, 0).is_err(), "{name}");
        }
    }

    #[test]
    fn retention_orders_old_and_new_timestamp_formats() {
        let directory = tempfile::tempdir().unwrap();
        let older = directory.path().join("Access.1969-12-31_23-59-59.log");
        fs::write(&older, "old").unwrap();
        let mut writer = AccessLogWriter::new(directory.path(), "access.log", 2, 2).unwrap();
        writer.write_at(b"a\n", time::OffsetDateTime::UNIX_EPOCH).unwrap();
        assert!(!older.exists());
        assert_eq!(fs::read_to_string(directory.path().join("Access.19700101_000000.log")).unwrap(), "a\n");
    }
}
