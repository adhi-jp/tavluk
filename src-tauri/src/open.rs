use crate::language::Text;
use std::{ffi::OsStr, path::Path};
use windows::{
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, PCWSTR, w},
};

pub(crate) fn execute(target: &OsStr) -> Result<(), String> {
    run(w!("open"), target)
}

fn run(verb: PCWSTR, target: &OsStr) -> Result<(), String> {
    let target = HSTRING::from(target);
    // Shell extensions can use COM. Both S_OK and S_FALSE require a matching
    // uninitialize on this worker, but an existing different apartment does not.
    let result = unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if init.is_err() && init != RPC_E_CHANGED_MODE {
            return Err(Text::OpenRetry.get().into());
        }
        let result = ShellExecuteW(None, verb, &target, None, None, SW_SHOWNORMAL);
        if init.is_ok() {
            CoUninitialize();
        }
        result
    };
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(Text::OpenDefaultApp.get().into())
    }
}

fn web_url(text: &str) -> Option<tauri::Url> {
    if text.len() > 16384
        || text.contains(['\\', '"'])
        || text.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (scheme, _) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    tauri::Url::parse(text)
        .ok()
        .filter(|url| url.has_host() && url.username().is_empty() && url.password().is_none())
}

pub(crate) fn browser(text: &str) -> Result<(), String> {
    let url = web_url(text).ok_or(Text::WebLink.get())?;
    execute(OsStr::new(url.as_str()))
}

pub(crate) fn viewer(path: &Path) -> Result<(), String> {
    execute(path.as_os_str())
}

/// Shows a folder from `Projects::folder`. Unlike "open", "explore" never starts a program.
pub(crate) fn explorer(folder: &Path) -> Result<(), String> {
    run(w!("explore"), folder.as_os_str()).map_err(|_| Text::OpenRetry.get().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_accepts_only_explicit_web_urls() {
        assert!(web_url("HTTPS://example.invalid/猫?a=1&b=2").is_some());
        assert!(web_url("https://example.invalid/@name").is_some());
        let long = format!("https://github.com{}@evil.example/x", "a".repeat(5000));
        for value in [
            &long,
            "http://name@example.invalid",
            "https://:pass@example.invalid",
            "file:///C:/a",
            "shell:open",
            "http:example.invalid",
            "https://",
            "https://x\\y",
            "http://x\0",
            "https://x/\"a",
            "//server/share",
        ] {
            assert!(web_url(value).is_none());
        }
    }
}
