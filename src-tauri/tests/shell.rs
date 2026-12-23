use std::path::Path;
use tavluk_lib::shell::{Profile, Shell, parse_shell};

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
