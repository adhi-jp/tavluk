#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!("fixtures/paths.json"));

use std::{fs, os::windows::process::CommandExt, path::PathBuf, process::Command};
use tavluk_lib::{
    images::recent,
    paths::{Context, Environment, LocalFiles, ResolveError},
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

fn context(environment: &Environment) -> Context<'_> {
    Context {
        environment,
        hostname: Some("host"),
        home: Some(STRINGS.get("wsl_home")),
        directory: "file://host/home/%E7%8C%AB/work",
        root: Some(STRINGS.get("wsl_home")),
    }
}

#[test]
fn wsl_host_home_and_mounts() {
    let env = Environment::Wsl("Ubuntu".into());
    let ctx = context(&env);
    assert_eq!(
        ctx.directory_path().unwrap(),
        STRINGS.get("wsl_working_directory")
    );
    for (value, expected) in [
        (
            STRINGS.get("home_relative_image"),
            STRINGS.get("windows_home_relative_image"),
        ),
        (
            STRINGS.get("parent_relative_image"),
            STRINGS.get("windows_parent_relative_image"),
        ),
        (
            STRINGS.get("wsl_mounted_drive_image"),
            STRINGS.get("windows_mounted_drive_image"),
        ),
        ("/mnt/c/../d/image.gif", r"D:\image.gif"),
        (
            r#"/tmp/<>:"|?*\.png"#,
            STRINGS.get("windows_mapped_reserved_path"),
        ),
    ] {
        assert_eq!(ctx.windows_path(value, ctx.directory).unwrap(), expected);
    }
    let files = LocalFiles::new(vec!["Ubuntu".into()]);
    for path in [r"\\wsl$\Ubuntu\a", r"\\wsl.localhost\Ubuntu\a"] {
        assert_eq!(files.normalize(path).unwrap(), PathBuf::from(path));
    }
}

#[test]
fn printed_directory_precedes_root_and_literal_percent_precedes_decoding() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let root = std::env::current_dir().unwrap().join(tmp.path());
    let sub = root.join(STRINGS.get("unicode_image_folder"));
    fs::create_dir(&sub).unwrap();
    let files = LocalFiles {
        local_drive: |letter| letter == 'C',
        ..LocalFiles::new(vec![])
    };
    let cwd = sub.to_str().unwrap();
    let ctx = Context {
        directory: cwd,
        root: root.to_str(),
        ..context(&Environment::Windows)
    };
    let file = sub.join(STRINGS.get("image_name"));
    fs::write(&file, []).unwrap();
    fs::write(root.join(STRINGS.get("image_name")), []).unwrap();
    let encoded = sub.join(STRINGS.get("encoded_image_name"));
    fs::write(&encoded, []).unwrap();
    assert_eq!(
        files
            .resolve(STRINGS.get("encoded_image_name"), &ctx)
            .unwrap(),
        encoded
    );
    assert_eq!(
        files
            .resolve(STRINGS.get("image_with_source_position"), &ctx)
            .unwrap(),
        file
    );
    let url = format!(
        "file://localhost/{}:12",
        file.to_str()
            .unwrap()
            .replace('\\', "/")
            .replace(' ', "%20")
    );
    assert_eq!(files.resolve(&url, &ctx).unwrap(), file);
    let wsl = Environment::Wsl("Ubuntu".into());
    assert_eq!(
        files
            .resolve(&url.replace("localhost", ""), &context(&wsl))
            .unwrap(),
        file
    );
    fs::remove_file(&encoded).unwrap();
    assert_eq!(
        files
            .resolve(STRINGS.get("encoded_image_name"), &ctx)
            .unwrap(),
        file
    );
    fs::remove_file(&file).unwrap();
    assert_eq!(
        files.resolve(STRINGS.get("image_name"), &ctx).unwrap(),
        root.join(STRINGS.get("image_name"))
    );
    assert!(
        matches!(files.resolve("none.gif", &ctx), Err(ResolveError::NotFound(paths))
        if paths == [sub.join("none.gif"),root.join("none.gif")])
    );
}

#[test]
fn refuses_nonlocal_and_special_paths() {
    let files = LocalFiles {
        local_drive: |letter| letter == 'C',
        ..LocalFiles::new(vec!["D".into()])
    };
    let ctx = Context {
        directory: "C:\\",
        root: None,
        ..context(&Environment::Windows)
    };
    for input in [
        "file://host/C:/image.png",
        "file://server/image.png",
        "file://wsl.localhost/Unknown/image.png",
        "file://wsl$/D/mnt/z/image.png",
        "file:////server/share/a.png",
        r"\\wsl$\Bad\a.png",
        r"\\wsl$\D\mnt\z\never.png",
        r"\\wsl.localhost\D\mnt\c\image.png:stream",
        r"\\wsl.localhost.evil\D\a.png",
        r"\\server\share\a.png",
        r"\\?\C:\a.png",
        r"\\.\NUL",
        r"\\?\UNC\server\share\a.png",
        r"\??\C:\x",
        "Z:/a.gif",
        "R:/a.gif",
        "file:///Z%3A/foo",
        "CON",
        "NUL.png",
        "con .png",
        "aux",
        STRINGS.get("superscript_reserved_device"),
        "c:relative.png",
        "x.jpg:stream",
        "file:///C:/a.jpg%3Astream",
        "file:///C:/%00.jpg",
        "http://host/x.jpg",
        "a/../NUL.png",
    ] {
        assert!(
            matches!(files.resolve(input, &ctx), Err(ResolveError::Refused(_))),
            "{input}"
        );
    }
}

#[test]
fn junction_target_is_checked_before_traversal() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    fs::create_dir(base.join("real")).unwrap();
    fs::write(base.join("real/a.png"), []).unwrap();
    let output = Command::new("mountvol.exe")
        .creation_flags(CREATE_NO_WINDOW.0)
        .args(["C:", "/L"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let volume = String::from_utf8(output.stdout).unwrap();
    let volume = volume.trim();
    assert!(volume.starts_with(r"\\?\Volume{") && volume.ends_with(r"}\"));
    for (name, target) in [
        ("link", base.join("real")),
        ("blocked", PathBuf::from(volume)),
    ] {
        let result = Command::new("cmd.exe")
            .creation_flags(CREATE_NO_WINDOW.0)
            .args(["/d", "/c", "mklink", "/j", name])
            .arg(target)
            .current_dir(&base)
            .output()
            .unwrap();
        assert!(result.status.success(), "{name} {result:?}");
    }
    let ctx = Context {
        directory: base.to_str().unwrap(),
        root: None,
        ..context(&Environment::Windows)
    };
    let files = LocalFiles {
        local_drive: |letter| letter != 'Z',
        ..LocalFiles::new(vec![])
    };
    assert!(files.resolve("link/a.png", &ctx).is_ok());
    let list = recent(
        &files,
        &Environment::Windows,
        base.join("link").to_str().unwrap(),
    )
    .unwrap();
    assert!(!list.incomplete);
    assert_eq!(list.images[0].path, base.join("real/a.png"));
    fs::create_dir(base.join("real/sub")).unwrap();
    fs::write(base.join("real/sub/b.png"), []).unwrap();
    let list = recent(
        &files,
        &Environment::Windows,
        base.join("link/sub").to_str().unwrap(),
    )
    .unwrap();
    assert!(!list.incomplete);
    assert_eq!(list.images[0].path, base.join("real/sub/b.png"));
    let blocked = base.join("real/a.png");
    let below = blocked.strip_prefix(r"C:\").unwrap();
    assert!(matches!(
        files.resolve(&format!(r"blocked\{}", below.display()), &ctx),
        Err(ResolveError::Refused(_))
    ));
}
