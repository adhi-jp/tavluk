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
fn wsl_checks_a_real_directory_before_launch() {
    let mut profile = Profile {
        shell: "wsl".into(),
        directory: "/".into(),
    };
    profile.validate().unwrap();
    profile.directory = "/dev/null".into();
    assert!(profile.validate().is_err());
}
