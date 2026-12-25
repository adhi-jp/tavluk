use crate::language::{Locale, text};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    path.with_extension(format!(
        "{}.{now}.{suffix}",
        path.extension().unwrap_or_default().to_string_lossy()
    ))
}

pub fn preserve(
    path: &Path,
    error: impl std::fmt::Display,
    locale: Locale,
) -> Result<String, String> {
    let backup = sibling(path, "broken");
    if !path.is_file() || backup.exists() {
        return Err(text::file_read_failed(locale, path.display(), error));
    }
    fs::rename(path, &backup).map_err(|e| text::file_preserve_failed(locale, path.display(), e))?;
    Ok(text::file_preserved(
        locale,
        path.display(),
        backup.display(),
        error,
    ))
}

pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = sibling(path, "tmp");
    let mut file = File::create_new(&tmp)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
