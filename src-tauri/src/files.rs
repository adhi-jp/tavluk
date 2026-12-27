use crate::language::{Locale, text};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::HANDLE,
    Security::{
        DACL_SECURITY_INFORMATION, GetKernelObjectSecurity, PSECURITY_DESCRIPTOR,
        SE_DACL_AUTO_INHERIT_REQ, SetKernelObjectSecurity, SetSecurityDescriptorControl,
    },
    Storage::FileSystem::{FILE_GENERIC_WRITE, GetVolumeInformationByHandleW, WRITE_DAC},
};

const FILE_PERSISTENT_ACLS: u32 = 8;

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
    Staged::write(path, data, None)?.commit()
}

/// Lets the same users read and write `to` as `from`.
fn copy_permissions(from: &File, to: &File) -> windows::core::Result<()> {
    let [from, to] = [from, to].map(|file| HANDLE(file.as_raw_handle()));
    let kind = DACL_SECURITY_INFORMATION;
    let mut length = 0;
    // The first call only tells the length. The buffer lives until the last one.
    unsafe {
        let _ = GetKernelObjectSecurity(from, kind.0, None, 0, &mut length);
        let mut buffer = vec![0u64; length.div_ceil(8) as usize];
        let rights = PSECURITY_DESCRIPTOR(buffer.as_mut_ptr().cast());
        GetKernelObjectSecurity(from, kind.0, Some(rights), length, &mut length)?;
        // Rights that come from the folder keep following it.
        let follow = SE_DACL_AUTO_INHERIT_REQ;
        SetSecurityDescriptorControl(rights, follow, follow)?;
        SetKernelObjectSecurity(to, kind, rights)
    }
}

/// Files have none on a memory card or in a folder of WSL.
pub fn has_permissions(file: &File) -> bool {
    let mut flags = 0;
    let volume = HANDLE(file.as_raw_handle());
    let known =
        unsafe { GetVolumeInformationByHandleW(volume, None, None, None, Some(&mut flags), None) };
    known.is_err() || flags & FILE_PERSISTENT_ACLS != 0
}

/// The complete new content beside the file that it is going to replace.
/// Without `commit` it goes away.
pub struct Staged<'a> {
    path: &'a Path,
    tmp: PathBuf,
}

impl<'a> Staged<'a> {
    /// `old` is the file that goes, if its permissions have to stay.
    pub fn write(path: &'a Path, data: &[u8], old: Option<&File>) -> io::Result<Self> {
        let tmp = sibling(path, "tmp");
        let mut file = File::options()
            .write(true)
            .access_mode((FILE_GENERIC_WRITE | WRITE_DAC).0)
            .create_new(true)
            .open(&tmp)?;
        let staged = Self { path, tmp };
        if let Some(old) = old
            && let Err(error) = copy_permissions(old, &file)
            && has_permissions(old)
        {
            return Err(error.into());
        }
        let result = file.write_all(data).and_then(|()| file.sync_all());
        drop(file);
        result.map(|()| staged)
    }

    /// The file keeps its time and size when it takes the place of the other one.
    pub fn metadata(&self) -> io::Result<fs::Metadata> {
        fs::metadata(&self.tmp)
    }

    pub fn commit(&self) -> io::Result<()> {
        fs::rename(&self.tmp, self.path)
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::FILE_READ_DATA;

    #[test]
    fn nothing_is_written_if_the_permissions_cannot_be_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        fs::write(&path, "old").unwrap();
        let readable = File::open(&path).unwrap();
        assert!(Staged::write(&path, b"new", Some(&readable)).is_ok());
        // This handle may not tell the permissions.
        let closed = File::options()
            .access_mode(FILE_READ_DATA.0)
            .open(&path)
            .unwrap();
        assert!(Staged::write(&path, b"new", Some(&closed)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
