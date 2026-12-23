use crate::shell::Launch;
use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Diagnostics::ToolHelp::*, JobObjects::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, PCWSTR, PWSTR, Result as WinResult},
};

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn environment(overrides: &[(String, OsString)]) -> Vec<u16> {
    let mut vars: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy();
            !overrides.iter().any(|(k, _)| name.eq_ignore_ascii_case(k))
        })
        .collect();
    vars.extend(
        overrides
            .iter()
            .map(|(k, v)| (OsString::from(k), v.clone())),
    );
    vars.sort_by_cached_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (k, v) in vars {
        block.extend(k.encode_wide());
        block.push(b'=' as u16);
        block.extend(wide(&v));
    }
    block.push(0);
    block
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn job() -> WinResult<OwnedHandle> {
    // This unnamed job belongs to this session alone.
    let handle = unsafe { OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    // Use the exact size of the extended limits record.
    unsafe {
        SetInformationJobObject(
            raw(&handle),
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
    }?;
    Ok(handle)
}

struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for Attributes {
    fn drop(&mut self) {
        // The backing storage and values outlive the initialized list.
        unsafe { DeleteProcThreadAttributeList(self.0) }
    }
}

pub struct Child {
    pub root: OwnedHandle,
    job: OwnedHandle,
}

impl Child {
    pub fn spawn(launch: &Launch, console: isize) -> WinResult<Self> {
        let job = job()?;
        // Keep Store PowerShell descendants in the same job unless explicitly detached.
        let policy = 0x02u32;
        let values = [
            (
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                console as *const _,
                size_of::<isize>(),
            ),
            (
                PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY,
                ptr::from_ref(&policy).cast(),
                size_of_val(&policy),
            ),
        ];
        let count = values.len() as u32;
        let mut bytes = 0;
        // The first call returns the required byte count.
        unsafe {
            let _ = InitializeProcThreadAttributeList(None, count, None, &mut bytes);
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
        // The aligned allocation stays in scope until the list is destroyed.
        unsafe { InitializeProcThreadAttributeList(Some(list), count, None, &mut bytes) }?;
        let attributes = Attributes(list);
        for (key, value, len) in values {
            // Pseudoconsole takes the handle directly. The policy takes a pointer.
            unsafe {
                UpdateProcThreadAttribute(
                    attributes.0,
                    0,
                    key as usize,
                    Some(value),
                    len,
                    None,
                    None,
                )
            }?;
        }

        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // Explicit null handles suppress copying the parent's redirected streams.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.lpAttributeList = attributes.0;
        let mut info = PROCESS_INFORMATION::default();
        let mut command = wide(launch.command.as_ref());
        let cwd = wide(launch.cwd.as_os_str());
        let env = environment(&launch.env);
        // All buffers, including the writable command line and extended startup info, live through the call.
        unsafe {
            CreateProcessW(
                None,
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
                Some(env.as_ptr().cast()),
                PCWSTR(cwd.as_ptr()),
                &startup.StartupInfo,
                &mut info,
            )
        }?;
        // Successful creation returns two owned handles.
        let (root, thread) = unsafe {
            (
                OwnedHandle::from_raw_handle(info.hProcess.0),
                OwnedHandle::from_raw_handle(info.hThread.0),
            )
        };
        // Windows puts every process of one Store package into a shared job. Naming our job
        // at creation (PROC_THREAD_ATTRIBUTE_JOB_LIST) therefore works for the first Store
        // PowerShell only: a second one is refused, because its job cannot contain the shared
        // one. Assigning afterwards nests our job inside, and the suspended start keeps the
        // process from creating children before that.
        let started = unsafe {
            AssignProcessToJobObject(raw(&job), raw(&root)).and_then(|()| {
                if ResumeThread(raw(&thread)) == u32::MAX {
                    Err(windows::core::Error::from_thread())
                } else {
                    Ok(())
                }
            })
        };
        if let Err(e) = started {
            // It never ran, so nothing else can depend on it.
            unsafe {
                let _ = TerminateProcess(raw(&root), 1);
            }
            return Err(e);
        }
        Ok(Self { root, job })
    }

    fn members(&self) -> WinResult<Vec<u32>> {
        let mut buffer = vec![0usize; 32];
        loop {
            // The first two DWORDs are counts, followed by a variable array of ULONG_PTR.
            let result = unsafe {
                QueryInformationJobObject(
                    Some(raw(&self.job)),
                    JobObjectBasicProcessIdList,
                    buffer.as_mut_ptr().cast(),
                    size_of_val(buffer.as_slice()) as u32,
                    None,
                )
            };
            if let Err(e) = result {
                if e.code() == ERROR_MORE_DATA.to_hresult() {
                    buffer.resize(buffer.len() * 2, 0);
                    continue;
                }
                return Err(e);
            }
            // The allocation is pointer-aligned and large enough for at least one PID.
            let list = unsafe { &*buffer.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() };
            if list.NumberOfAssignedProcesses > list.NumberOfProcessIdsInList {
                buffer.resize(buffer.len() * 2, 0);
                continue;
            }
            let offset = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList)
                / size_of::<usize>();
            return Ok(buffer[offset..]
                .iter()
                .take(list.NumberOfProcessIdsInList as usize)
                .map(|&id| id as u32)
                .collect());
        }
    }

    pub fn has_work(&self) -> WinResult<bool> {
        // The open handle keeps the shell's PID reserved even during exit.
        let shell = unsafe { GetProcessId(raw(&self.root)) };
        Ok(self.targets()?.into_iter().any(|pid| pid != shell))
    }

    pub fn finish_job(&self) -> WinResult<()> {
        finish_targets(
            Instant::now() + Duration::from_secs(5),
            || self.targets(),
            |pid, deadline| self.terminate(pid, deadline),
        )
    }

    fn targets(&self) -> WinResult<Vec<u32>> {
        let mut members = self.members()?;
        if members.is_empty() {
            return Ok(members);
        }
        let parents = parents()?;
        let mut keep = HashSet::new();
        // EnumWindows invokes the callback synchronously with this borrowed set.
        unsafe {
            EnumWindows(
                Some(visible_owner),
                LPARAM(ptr::from_mut(&mut keep) as isize),
            )
        }?;
        // The terminal's own window is outside the job and must never protect the shell.
        keep.retain(|pid| members.contains(pid));
        loop {
            let before = keep.len();
            for (&child, parent) in &parents {
                if keep.contains(parent) {
                    keep.insert(child);
                }
            }
            if keep.len() == before {
                break;
            }
        }
        members.retain(|pid| !keep.contains(pid));
        Ok(members)
    }

    fn terminate(&self, pid: u32, deadline: Instant) -> WinResult<()> {
        // A process may have exited since the job query.
        let result = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
        };
        let process = match result {
            // This successful OpenProcess transfers one handle.
            Ok(h) => unsafe { OwnedHandle::from_raw_handle(h.0) },
            Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut member = BOOL::default();
        // Recheck membership on the open handle to guard against PID reuse.
        unsafe { IsProcessInJob(raw(&process), Some(raw(&self.job)), &mut member) }?;
        if member.as_bool() {
            // Only an unprotected process in our own job can reach this point.
            let result = unsafe { TerminateProcess(raw(&process), 1) };
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(100);
            // Ending a process that is already on its way out reports access denied. This
            // is no refusal: the handle was opened with the right to end it.
            if unsafe { WaitForSingleObject(raw(&process), wait as u32) } != WAIT_OBJECT_0
                && let Err(e) = result
                && e.code() != ERROR_ACCESS_DENIED.to_hresult()
            {
                return Err(e);
            }
        }
        Ok(())
    }
}

fn finish_targets(
    deadline: Instant,
    mut targets: impl FnMut() -> WinResult<Vec<u32>>,
    mut terminate: impl FnMut(u32, Instant) -> WinResult<()>,
) -> WinResult<()> {
    let mut failed = HashSet::new();
    let mut result = Ok(());
    while Instant::now() < deadline {
        let members = match targets() {
            Ok(members) => members,
            Err(e) => return result.and(Err(e)),
        };
        let mut attempted = false;
        for pid in members {
            if failed.contains(&pid) {
                continue;
            }
            if Instant::now() >= deadline {
                break;
            }
            attempted = true;
            if let Err(e) = terminate(pid, deadline) {
                failed.insert(pid);
                result = result.and(Err(e));
            }
        }
        // Even a process gone before OpenProcess could have spawned a new child.
        if !attempted && Instant::now() < deadline {
            return result;
        }
    }
    result.and(Err(windows::core::Error::from_hresult(
        ERROR_TIMEOUT.to_hresult(),
    )))
}

fn parents() -> WinResult<HashMap<u32, u32>> {
    // Snapshot handles are closed with CloseHandle.
    let snapshot =
        unsafe { OwnedHandle::from_raw_handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?.0) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut parents = HashMap::new();
    // The snapshot stays alive and dwSize identifies the record layout.
    unsafe { Process32FirstW(raw(&snapshot), &mut entry) }?;
    loop {
        parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
        // Same initialized entry, advanced within the same snapshot.
        if let Err(e) = unsafe { Process32NextW(raw(&snapshot), &mut entry) } {
            if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                return Ok(parents);
            }
            return Err(e);
        }
    }
}

unsafe extern "system" fn visible_owner(window: HWND, data: LPARAM) -> BOOL {
    // Only top-level windows reach this callback. A console window belongs to its host.
    if unsafe { IsWindowVisible(window) }.as_bool() {
        let mut class = [0u16; 64];
        // Console hosts can be job members when a child allocates a separate console.
        let n = unsafe { GetClassNameW(window, &mut class) } as usize;
        if class[..n]
            .iter()
            .copied()
            .eq("ConsoleWindowClass".encode_utf16())
        {
            return BOOL(1);
        }
        let mut pid = 0;
        // The OS writes the owning PID during the call.
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut pid));
        }
        // The EnumWindows caller owns this set exclusively until enumeration returns.
        unsafe {
            (*(data.0 as *mut HashSet<u32>)).insert(pid);
        }
    }
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Error;

    #[test]
    fn inaccessible_members_do_not_protect_others_or_get_retried() {
        let mut rounds = [vec![1, 2, 3], vec![1, 3, 4], vec![1, 3]].into_iter();
        let mut attempts = vec![];
        let error = finish_targets(
            Instant::now() + Duration::from_secs(5),
            || Ok(rounds.next().unwrap()),
            |pid, _| {
                attempts.push(pid);
                match pid {
                    1 => Err(Error::from_hresult(ERROR_ACCESS_DENIED.to_hresult())),
                    3 => Err(Error::from_hresult(ERROR_INVALID_HANDLE.to_hresult())),
                    _ => Ok(()),
                }
            },
        )
        .unwrap_err();
        assert_eq!(error.code(), ERROR_ACCESS_DENIED.to_hresult());
        assert_eq!(attempts, [1, 2, 3, 4]);
    }

    #[test]
    fn a_persistent_member_cannot_keep_cleanup_running() {
        let start = Instant::now();
        let error = finish_targets(
            start + Duration::from_millis(20),
            || Ok(vec![1]),
            |_, _| Ok(()),
        )
        .unwrap_err();
        assert_eq!(error.code(), ERROR_TIMEOUT.to_hresult());
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
