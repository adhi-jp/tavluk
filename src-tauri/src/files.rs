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

pub fn preserve(path: &Path, error: impl std::fmt::Display) -> Result<String, String> {
    let backup = sibling(path, "broken");
    if !path.is_file() || backup.exists() {
        return Err(format!(
            "{} を読めません。ファイルと権限を確認してください。({error})",
            path.display()
        ));
    }
    fs::rename(path, &backup).map_err(|e| {
        format!(
            "{} を退避できません。権限を確認してください。({e})",
            path.display()
        )
    })?;
    Ok(format!(
        "{} を読めないため {} に退避しました。内容を確認してください。({error})",
        path.display(),
        backup.display()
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
