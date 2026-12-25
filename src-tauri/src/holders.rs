use std::{
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::PathBuf,
    process,
};
use windows::{
    Win32::{
        Foundation::ERROR_MORE_DATA,
        System::{RestartManager::*, Threading::*},
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

pub fn users(files: &[PathBuf]) -> io::Result<Vec<RM_PROCESS_INFO>> {
    let names: Vec<_> = files.iter().map(|p| HSTRING::from(p.as_os_str())).collect();
    let paths: Vec<_> = names.iter().map(|name| PCWSTR(name.as_ptr())).collect();
    let mut key = [0; CCH_RM_SESSION_KEY as usize + 1];
    let mut handle = 0;
    // The strings stay alive through registration. The process list can grow between calls.
    unsafe {
        RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())).ok()?;
        let session = Session(handle);
        RmRegisterResources(session.0, Some(&paths), None, None).ok()?;
        let mut list = Vec::new();
        let mut needed = 0;
        let mut reasons = 0;
        loop {
            let mut count = list.len() as u32;
            let buffer = (!list.is_empty()).then_some(list.as_mut_ptr());
            let result = RmGetList(session.0, &mut needed, &mut count, buffer, &mut reasons);
            if result != ERROR_MORE_DATA {
                result.ok()?;
                list.truncate(count as usize);
                list.retain(|info: &RM_PROCESS_INFO| info.Process.dwProcessId != process::id());
                return Ok(list);
            }
            list.resize(needed as usize, RM_PROCESS_INFO::default());
        }
    }
}

pub fn image(pid: u32) -> Option<PathBuf> {
    let mut path = vec![0; 32768];
    let mut size = path.len() as u32;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let _owned = OwnedHandle::from_raw_handle(handle.0);
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut size,
        )
        .ok()?;
    }
    Some(String::from_utf16(&path[..size as usize]).ok()?.into())
}
