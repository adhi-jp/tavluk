use crate::language::{Locale, Text, text};
use std::{
    fs::File,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HANDLE, HMODULE},
        System::{Console::COORD, LibraryLoader::*, Pipes::CreatePipe},
    },
    core::{HRESULT, PCSTR, PCWSTR},
};

type Create = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut isize) -> HRESULT;
type Resize = unsafe extern "system" fn(isize, COORD) -> HRESULT;
type Release = unsafe extern "system" fn(isize) -> HRESULT;
type Close = unsafe extern "system" fn(isize);

struct Library(isize);

impl Drop for Library {
    fn drop(&mut self) {
        // The last call through this module was ClosePseudoConsole.
        unsafe {
            let _ = FreeLibrary(HMODULE(self.0 as _));
        }
    }
}

pub struct Console {
    pub handle: isize,
    resize: Resize,
    release: Release,
    close: Close,
    _library: Library,
}

fn pipe() -> Result<(File, File), String> {
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    // Null security attributes give two new non-inheritable handles.
    unsafe { CreatePipe(&mut read, &mut write, None, 0) }
        .map_err(|e| format!("CreatePipe: {e}"))?;
    // Transfer each handle to exactly one owning File.
    Ok(unsafe {
        (
            File::from_raw_handle(read.0),
            File::from_raw_handle(write.0),
        )
    })
}

fn size(cols: i16, rows: i16) -> Result<COORD, String> {
    if cols < 1 || rows < 1 {
        return Err(Text::TerminalSizeInvalid.get().into());
    }
    Ok(COORD { X: cols, Y: rows })
}

impl Console {
    pub fn open(resources: &Path, cols: i16, rows: i16) -> Result<(Self, File, File), String> {
        let dir = resources.join("conpty");
        for name in ["conpty.dll", "OpenConsole.exe"] {
            let path = dir.join(name);
            if !path.is_absolute() || !path.is_file() {
                return Err(text::conpty_required_file(
                    Locale::current(),
                    path.display(),
                ));
            }
        }
        let path: Vec<_> = dir
            .join("conpty.dll")
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        // Only load the bundled module, with dependencies from its directory or System32.
        let module = unsafe {
            LoadLibraryExW(
                PCWSTR(path.as_ptr()),
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|e| format!("conpty.dll: {e}"))?;
        let library = Library(module.0 as isize);
        macro_rules! export {
            ($name:literal, $ty:ty) => {{
                let name = concat!("Conpty", $name, "PseudoConsole\0");
                // The module is live and each name is paired with its published ABI.
                let proc =
                    unsafe { GetProcAddress(module, PCSTR(name.as_ptr())) }.ok_or_else(|| {
                        text::conpty_missing_export(Locale::current(), name.trim_end_matches('\0'))
                    })?;
                // These exports are function pointers of the indicated system ABI.
                unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(proc) }
            }};
        }
        let create = export!("Create", Create);
        let resize = export!("Resize", Resize);
        let release = export!("Release", Release);
        let close = export!("Close", Close);
        let (input, writer) = pipe()?;
        let (reader, output) = pipe()?;
        let mut handle = 0;
        let dimensions = size(cols, rows)?;
        // The server duplicates the pipe ends during creation. Flags zero avoid a cursor handshake.
        unsafe {
            create(
                dimensions,
                HANDLE(input.as_raw_handle()),
                HANDLE(output.as_raw_handle()),
                0,
                &mut handle,
            )
        }
        .ok()
        .map_err(|e| format!("CreatePseudoConsole: {e}"))?;
        Ok((
            Self {
                handle,
                resize,
                release,
                close,
                _library: library,
            },
            reader,
            writer,
        ))
    }

    pub fn release(&self) -> Result<(), String> {
        // Drop the server reference after spawn so the reader gets EOF on child exit.
        unsafe { (self.release)(self.handle) }
            .ok()
            .map_err(|e| format!("ReleasePseudoConsole: {e}"))
    }

    pub fn resize(&self, cols: i16, rows: i16) -> Result<(), String> {
        let dimensions = size(cols, rows)?;
        // Borrowing the console keeps the handle and the module alive.
        unsafe { (self.resize)(self.handle, dimensions) }
            .ok()
            .map_err(|e| format!("ResizePseudoConsole: {e}"))
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // The console uniquely owns this handle, including after release.
        unsafe { (self.close)(self.handle) }
    }
}
