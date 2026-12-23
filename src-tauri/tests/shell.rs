use std::path::Path;
use tavluk_lib::paths::LocalFiles;
use tavluk_lib::shell::{Profile, Shell, parse_shell};

fn files() -> LocalFiles {
    LocalFiles {
        local_drive: |letter| letter == 'C',
        ..LocalFiles::new(vec!["Test".into()])
    }
}

#[test]
fn repeat_accepts_only_existing_local_directories() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let profile = Profile {
        shell: "powershell".into(),
        directory: "~".into(),
    };
    let repeat = |s: &str| profile.clone().repeat_directory(&files(), s).unwrap();
    assert_eq!(repeat(dir), dir);
    for path in [
        format!(r"{dir}\missing-folder"),
        format!(r"{dir}\Cargo.toml"),
        r"Z:\work".into(),
        r"\\server\share".into(),
    ] {
        assert_eq!(repeat(&path), "~");
    }
    let denied = LocalFiles {
        local_drive: |_| false,
        ..files()
    };
    assert_eq!(profile.repeat_directory(&denied, dir).unwrap(), "~");
}

#[test]
fn repeat_checks_directory_link_targets_before_validation() {
    use std::os::windows::fs::symlink_dir;
    let tmp = tempfile::tempdir_in("target").unwrap();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let link = base.join("local");
    let target = base.join("real");
    std::fs::create_dir(&target).unwrap();
    if let Err(e) = symlink_dir(&target, &link) {
        if e.raw_os_error() == Some(1314) {
            eprintln!("Skipped directory symbolic links: {e}");
            return;
        }
        panic!("{e}");
    }
    let profile = Profile {
        shell: "powershell".into(),
        directory: "~".into(),
    };
    let repeat = |path: &Path| {
        profile
            .clone()
            .repeat_directory(&files(), path.to_str().unwrap())
            .unwrap()
    };
    assert_eq!(repeat(&link), link.to_str().unwrap());
    let remote = base.join("remote");
    symlink_dir(r"\\server.invalid\share", &remote).unwrap();
    assert_eq!(repeat(&remote), "~");
}

#[test]
fn explicit_windows_shell_and_directory_are_independent_of_default() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let mut profile = Profile {
        shell: "powershell".into(),
        directory: dir.into(),
    };
    profile.validate().unwrap();
    let (shell, launch) = profile.launch(Path::new(dir), 1).unwrap();
    assert!(matches!(shell, Shell::PowerShell));
    assert_eq!(launch.cwd, Path::new(dir));
    assert!(
        launch.command.contains(
            r#"\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoExit -EncodedCommand "#
        )
    );
    profile.directory.push_str(r"\missing-folder");
    assert!(profile.validate().is_err());
    profile.directory = format!(r"\\?\{dir}");
    profile.validate().unwrap();
    profile.directory = format!(r"{dir}\Cargo.toml");
    assert!(profile.validate().is_err());
}

#[test]
fn distribution_and_directory_are_separate_arguments() {
    for invalid in ["wsl:", "wsl:-e", "wsl:X\" --exec ls", "wsl:a b", "unknown"] {
        assert!(parse_shell(invalid).is_none());
    }
    let profile = Profile {
        shell: "wsl:Ubuntu-24.04".into(),
        directory: "/home/猫 x/\"a".into(),
    };
    let (_, launch) = profile.launch(Path::new("resources"), 12).unwrap();
    assert!(
        launch
            .command
            .contains(r#" -d Ubuntu-24.04 --cd "/home/猫 x/\"a" --exec /bin/sh "#)
    );
    assert!(launch.command.contains("--init-file"));
}

#[test]
fn relative_start_directories_are_rejected_before_probing() {
    for (shell, directory) in [
        ("powershell", "."),
        ("powershell", r"C:work"),
        ("wsl", "work"),
        ("wsl", r"C:\work"),
    ] {
        let profile = Profile {
            shell: shell.into(),
            directory: directory.into(),
        };
        assert!(profile.validate().unwrap_err().contains("絶対パス"));
    }
}

#[test]
fn powershell_can_start_in_a_user_selected_wsl_share() {
    let distro = tavluk_lib::shell::distributions().unwrap().remove(0);
    let directory = format!(r"\\wsl.localhost\{distro}\");
    let profile = Profile {
        shell: "powershell".into(),
        directory: directory.clone(),
    };
    profile.validate().unwrap();
    let (_, launch) = profile.launch(Path::new("resources"), 1).unwrap();
    assert_eq!(launch.cwd, Path::new(&directory));
}

#[test]
fn wsl_checks_a_real_directory_before_launch() {
    let mut profile = Profile {
        shell: "wsl".into(),
        directory: "/".into(),
    };
    profile.validate().unwrap();
    profile.directory = "/tmp/..".into();
    profile.validate().unwrap();
    profile.directory = "/dev/null".into();
    assert!(profile.validate().is_err());
}

#[test]
fn wsl_repeat_falls_back_for_a_nonlocal_mount_and_missing_directory() {
    let name = tavluk_lib::shell::distributions().unwrap().remove(0);
    let files = LocalFiles {
        local_drive: |_| false,
        ..LocalFiles::new(vec![name.clone()])
    };
    let profile = Profile {
        shell: format!("wsl:{name}"),
        directory: "~".into(),
    };
    let repeat = |dir: &str| profile.clone().repeat_directory(&files, dir).unwrap();
    assert_eq!(repeat("/"), "/");
    assert_eq!(repeat("/mnt/c/Windows"), "~");
    assert_eq!(repeat("/dev/null/missing"), "~");
}
