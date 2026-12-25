use std::{
    fs,
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tavluk_lib::{
    git::{Report, Service, Status},
    images::{Images, recent},
    paths::{Context, Environment, LocalFiles},
};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, OpenProcess, PROCESS_SYNCHRONIZE};

fn run(cmd: &mut Command, success: bool) -> String {
    let output = cmd
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{cmd:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn files() -> LocalFiles {
    LocalFiles {
        local_drive: |letter| letter == 'C',
        ..LocalFiles::new(vec![])
    }
}

fn git(dir: &Path, args: &[&str]) {
    run(
        Command::new("git.exe")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .arg("-C")
            .arg(dir)
            .args(args),
        true,
    );
}

fn repo(path: &Path) {
    fs::create_dir(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.name", "Test"]);
    git(path, &["config", "user.email", "test@example.invalid"]);
    fs::write(path.join("猫.txt"), "base\n").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-m", "base"]);
}

// Loose Git objects are read-only, which prevents ordinary TempDir cleanup
// on Windows. Only touch regular files inside this test's fresh directory.
struct RepositoryDir(tempfile::TempDir);

impl RepositoryDir {
    fn new() -> Self {
        Self(tempfile::tempdir_in("target").unwrap())
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for RepositoryDir {
    fn drop(&mut self) {
        fn writable(dir: &Path) {
            use std::os::windows::fs::MetadataExt;
            use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            for item in fs::read_dir(dir).into_iter().flatten().flatten() {
                let Ok(meta) = item.metadata() else { continue };
                if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                    continue;
                }
                if meta.is_dir() {
                    writable(&item.path());
                } else if meta.permissions().readonly() {
                    let mut permissions = meta.permissions();
                    #[expect(
                        clippy::permissions_set_readonly_false,
                        reason = "Windows read-only attribute on a temporary Git object"
                    )]
                    permissions.set_readonly(false);
                    let _ = fs::set_permissions(item.path(), permissions);
                }
            }
        }
        writable(self.path());
    }
}

fn status(service: &Service, env: &Environment, dir: &str) -> Status {
    match service.query(env, dir) {
        Report::Repository(result) => *result,
        report => panic!("{report:?}"),
    }
}

#[test]
fn embedded_bare_repository_is_not_a_worktree() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    git(&base, &["init"]);
    let path = base.join("x.git");
    git(&base, &["init", "--bare", "x.git"]);
    fs::write(path.join("file.txt"), "before\n").unwrap();
    git(&path, &["--git-dir=.", "--work-tree=.", "add", "file.txt"]);
    git(&path, &["--git-dir=.", "config", "core.bare", "false"]);
    git(&path, &["--git-dir=.", "config", "core.worktree", "."]);
    git(
        &path,
        &[
            "--git-dir=.",
            "config",
            "filter.mark.clean",
            "cat > filter.called",
        ],
    );
    fs::write(path.join(".gitattributes"), "*.txt filter=mark\n").unwrap();
    fs::write(path.join("file.txt"), "edited\n").unwrap();
    fs::File::options()
        .write(true)
        .open(path.join("file.txt"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(30))
        .unwrap();
    let service = Service::new(files());
    let dir = path.to_str().unwrap();
    assert!(matches!(
        service.query(&Environment::Windows, dir),
        Report::NoRepository { .. }
    ));
    assert!(matches!(
        service.refresh(&Environment::Windows, dir),
        Report::NoRepository { .. }
    ));
    assert!(!path.join("filter.called").exists());
}

#[test]
fn worktrees_divergence_conflict_rename_and_detached_head() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let path = base.join("repo 絵");
    let second = base.join("other");
    let service = Service::new(files());
    let get = |dir: &Path| status(&service, &Environment::Windows, dir.to_str().unwrap());
    git(&base, &["init", "--bare", "bare"]);
    assert!(matches!(
        service.query(&Environment::Windows, base.join("bare").to_str().unwrap()),
        Report::NoRepository { .. }
    ));
    repo(&path);
    fs::create_dir(path.join("child")).unwrap();
    let main = get(&path.join("child"));
    assert_eq!(main.branch, "main");
    assert_eq!(Path::new(&main.root), path);
    assert_eq!((main.upstream, main.ahead, main.behind), (None, None, None));
    git(&path, &["worktree", "add", "-b", "other", "../other"]);
    git(&path, &["branch", "--set-upstream-to=other"]);
    let level = get(&path);
    assert_eq!((level.ahead, level.behind), (Some(0), Some(0)));
    git(&second, &["mv", "猫.txt", "新 1.txt"]);
    fs::write(second.join("次.txt"), "new").unwrap();
    let other = get(&second);
    assert_eq!(other.branch, "other");
    assert_eq!((other.staged, other.untracked), (1, 1));
    assert_eq!(get(&path).staged, 0);
    git(&second, &["mv", "新 1.txt", "猫.txt"]);
    for (dir, content) in [(&path, "here"), (&second, "there")] {
        fs::write(dir.join("猫.txt"), content).unwrap();
        assert_eq!(get(dir).unstaged, 1);
        git(dir, &["commit", "-am", content]);
    }
    let both = get(&path);
    assert_eq!((both.ahead, both.behind), (Some(1), Some(1)));
    run(
        Command::new("git.exe")
            .arg("-C")
            .arg(&path)
            .args(["merge", "other", "--no-edit"]),
        false,
    );
    let conflict = get(&path);
    assert_eq!(
        (conflict.conflicted, conflict.staged, conflict.unstaged),
        (1, 0, 0)
    );
    git(&second, &["switch", "--detach"]);
    let detached = get(&second);
    assert!(detached.detached && detached.branch.len() == 8);
    git(&path, &["branch", "-D", "other"]);
    let gone = get(&path);
    assert_eq!(gone.upstream.as_deref(), Some("other"));
    assert_eq!((gone.ahead, gone.behind), (None, None));
}

#[test]
fn monitor_v2() {
    // Git invokes the hook with "2" as its first argument. This selects
    // this test alone in the child copy of the test executable.
    if std::env::args().nth(1).as_deref() == Some("2") && Path::new("stall").is_file() {
        fs::write("monitor.called", []).unwrap();
    }
}

// Git can start a clean filter directly without a shell if it takes no
// arguments. In that copy of this test binary only the helper should run.
fn running_as_filter() -> bool {
    std::env::current_exe().unwrap().ends_with("stall.exe")
}

#[test]
fn stall_helper() {
    if running_as_filter() {
        fs::write("helper.pid", std::process::id().to_string()).unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }
}

#[test]
fn stalled_git_and_its_helper_end() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    let path = std::env::current_dir()
        .unwrap()
        .join(tmp.path())
        .join("repo");
    repo(&path);
    git(&path, &["worktree", "add", "-b", "nested", "child"]);
    let service = Service::new(files());
    let child = path.join("child");
    let root = status(&service, &Environment::Windows, child.to_str().unwrap()).root;
    git(&path, &["worktree", "remove", "child"]);
    fs::create_dir(&child).unwrap();
    assert!(matches!(
        service.refresh(&Environment::Windows, &root),
        Report::NoRepository { .. }
    ));
    fs::write(child.join("one"), []).unwrap();
    fs::write(child.join("two"), []).unwrap();
    fs::write(path.join("stall"), []).unwrap();
    git(&path, &["config", "core.fsmonitorHookVersion", "2"]);
    git(
        &path,
        &[
            "config",
            "core.fsmonitor",
            &std::env::current_exe()
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/"),
        ],
    );
    assert_eq!(
        status(&service, &Environment::Windows, path.to_str().unwrap()).untracked,
        2
    );
    assert!(!path.join("monitor.called").exists());
    fs::copy(
        std::env::current_exe().unwrap(),
        path.join(".git/stall.exe"),
    )
    .unwrap();
    git(&path, &["config", "filter.stall.clean", "./.git/stall.exe"]);
    git(&path, &["config", "filter.stall.required", "true"]);
    fs::write(path.join(".gitattributes"), "*.txt filter=stall\n").unwrap();
    fs::write(path.join("猫.txt"), "edit\n").unwrap();
    fs::File::options()
        .write(true)
        .open(path.join("猫.txt"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(30))
        .unwrap();
    let start = Instant::now();
    let report = service.refresh(&Environment::Windows, path.to_str().unwrap());
    assert!(matches!(report, Report::Timeout { .. }), "{report:?}");
    assert!(start.elapsed() < Duration::from_secs(20));
    let pid = fs::read_to_string(path.join("helper.pid"))
        .unwrap()
        .parse()
        .unwrap();
    // A dead process may still have an outstanding handle elsewhere.
    if let Ok(handle) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        use windows::Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::Threading::WaitForSingleObject,
        };
        unsafe {
            let status = WaitForSingleObject(handle, 1000);
            CloseHandle(handle).unwrap();
            assert_eq!(status, WAIT_OBJECT_0);
        }
    }
}

struct WslTemp {
    distro: String,
    path: String,
}
impl WslTemp {
    fn shell(&self, script: &str) -> String {
        run(
            Command::new("wsl.exe").args([
                "-d",
                &self.distro,
                "--cd",
                &self.path,
                "--exec",
                "sh",
                "-ec",
                script,
            ]),
            true,
        )
    }
}
impl Drop for WslTemp {
    fn drop(&mut self) {
        let result = Command::new("wsl.exe")
            .creation_flags(CREATE_NO_WINDOW.0)
            .args([
                "-d",
                &self.distro,
                "--exec",
                "find",
                "-P",
                &self.path,
                "-depth",
                "-delete",
            ])
            .output();
        if !result.is_ok_and(|r| r.status.success()) {
            eprintln!("Could not remove {}", self.path);
        }
    }
}

#[test]
fn wsl_repository_recent_files_and_stalled_linux_process_group() {
    if running_as_filter() {
        return;
    }
    let distro = run(
        Command::new("wsl.exe").args(["--exec", "printenv", "WSL_DISTRO_NAME"]),
        true,
    );
    let path = run(
        Command::new("wsl.exe").args([
            "-d",
            &distro,
            "--exec",
            "mktemp",
            "-d",
            "/tmp/tavluk.XXXXXXXXXX",
        ]),
        true,
    );
    assert!(
        path.strip_prefix("/tmp/tavluk.")
            .is_some_and(|s| s.len() == 10 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
    );
    let temp = WslTemp {
        distro: distro.clone(),
        path: path.clone(),
    };
    let env = Environment::Wsl(distro.clone());
    let files = LocalFiles::new(vec![distro]);
    let service = Service::new(files.clone());
    temp.shell(
        r#"
        git init -b main
        git config user.name Test
        git config user.email test@example.invalid
        echo base > 猫.txt
        git add .
        git commit -m base
        mkdir child target
        touch '画像 1.png' target/skip.jpeg
        ln -s '画像 1.png' link.png
        git mv 猫.txt '新 1.txt'
    "#,
    );
    let s = status(&service, &env, &format!("{path}/child"));
    assert_eq!(s.root, path);
    assert_eq!((s.staged, s.untracked, s.upstream), (1, 3, None));
    let ctx = Context {
        environment: &env,
        hostname: Some("host"),
        home: None,
        directory: &path,
        root: None,
    };
    let expected = format!(
        r"\\wsl.localhost\{}{}\画像 1.png",
        temp.distro,
        path.replace('/', "\\")
    );
    for target in [
        "画像%201.png".to_owned(),
        format!("file://host{path}/画像%201.png:12:3"),
        format!("file://wsl.localhost/{}{path}/画像%201.png", temp.distro),
    ] {
        assert_eq!(files.resolve(&target, &ctx).unwrap(), Path::new(&expected));
    }
    let list = recent(&files, &env, &path).unwrap();
    assert!(!list.incomplete);
    assert_eq!(list.images.len(), 1);
    assert_eq!(
        list.images[0].path,
        Path::new(&format!("{path}/画像 1.png"))
    );
    temp.shell(
        r#"
        mkdir -p real/sub aux/a:b
        touch 'real/sub/shot-10:30:00.png' 'aux/a:b/saved.png'
        ln -s real relative
        ln -s "$PWD/real" absolute
        ln -s real/sub/shot-10:30:00.png rel.png
        ln -s "$PWD/real/sub/shot-10:30:00.png" abs.png
    "#,
    );
    let image = files.resolve("real/sub/shot-10:30:00.png", &ctx).unwrap();
    image::DynamicImage::new_rgb8(3, 2).save(&image).unwrap();
    let store = Images::new(files.clone(), |_| {});
    for name in [
        "rel.png",
        "abs.png",
        "relative/sub/shot-10:30:00.png",
        "absolute/sub/shot-10:30:00.png",
        "real/sub/shot-10:30:00.png",
    ] {
        let resolved = files.resolve(name, &ctx).unwrap();
        let info = store.open(&resolved).unwrap();
        assert_eq!((info.width, info.height), (3, 2));
        store.close(&info.id);
    }
    files
        .resolve(
            &format!("file://wsl$/{}{path}/画像%201.png", temp.distro),
            &ctx,
        )
        .unwrap();
    for sub in ["absolute", "relative/sub", "aux/a:b"] {
        let dir = format!("{path}/{sub}");
        assert_eq!(status(&service, &env, &dir).root, path);
        let list = recent(&files, &env, &dir).unwrap();
        assert!(!list.incomplete);
        assert_eq!(list.images.len(), 1);
    }
    temp.shell("ln -s real/sub alias; touch real/picture.png picture.png");
    assert_eq!(
        files.resolve("aux/../picture.png", &ctx).unwrap(),
        files.resolve("picture.png", &ctx).unwrap()
    );
    temp.shell("ln -s missing child/alias");
    let child = format!("{path}/child");
    let nested = Context {
        directory: &child,
        root: Some(&path),
        ..ctx
    };
    assert_eq!(
        files.resolve("alias/../picture.png", &nested).unwrap(),
        files.resolve("real/picture.png", &ctx).unwrap()
    );
    assert_eq!(
        files.resolve("alias/../picture.png", &ctx).unwrap(),
        files.resolve("real/picture.png", &ctx).unwrap()
    );
    temp.shell("touch regular-file real/regular-file; ln -s real/regular-file link-to-file");
    for prefix in ["regular-file", "link-to-file", "missing"] {
        let result = files.resolve(&format!("{prefix}/../picture.png"), &ctx);
        assert!(result.is_err(), "{prefix}: {result:?}");
    }
    assert_eq!(
        files.resolve("real/../picture.png", &nested).unwrap(),
        files.resolve("picture.png", &ctx).unwrap()
    );
    assert!(matches!(
        service.refresh(&env, &format!("{path}/child")),
        Report::NoRepository { .. }
    ));
    temp.shell(
        r#"
        git mv '新 1.txt' 猫.txt
        git branch other
        git branch --set-upstream-to=other
    "#,
    );
    let s = status(&service, &env, &path);
    assert_eq!((s.ahead, s.behind), (Some(0), Some(0)));
    temp.shell(
        r#"
        git worktree add other
        echo here > 猫.txt
        git commit -am here
        echo there > other/猫.txt
        git -C other commit -am there
    "#,
    );
    assert_eq!(
        status(&service, &env, &format!("{path}/other")).branch,
        "other"
    );
    let s = status(&service, &env, &path);
    assert_eq!((s.ahead, s.behind), (Some(1), Some(1)));
    temp.shell("git merge other || test $? = 1");
    assert_eq!(status(&service, &env, &path).conflicted, 1);
    temp.shell(
        r#"
        cd other
        printf '%s\n' '#!/bin/sh' 'touch monitor.called' > monitor
        chmod +x monitor
        git config core.fsmonitor ./monitor
    "#,
    );
    assert_eq!(
        status(&service, &env, &format!("{path}/other")).branch,
        "other"
    );
    temp.shell(r#"
        cd other
        test ! -e monitor.called
        git config --unset core.fsmonitor
        printf '%s\n' '#!/bin/sh' 'echo $$ > helper.pid; echo $PPID > git.pid; exec sleep 60' > stall
        chmod +x stall
        git config filter.stall.clean ./stall
        echo '*.txt filter=stall' > .gitattributes
        echo edits > 猫.txt
    "#);
    let report = service.refresh(&env, &format!("{path}/other"));
    assert!(matches!(report, Report::Timeout { .. }), "{report:?}");
    temp.shell(
        r#"
        cd other
        for file in helper.pid git.pid; do
            pid=$(cat "$file")
            for n in $(seq 1 25); do
                test -e /proc/$pid || break
                sleep .2
            done
            test ! -e /proc/$pid
        done
    "#,
    );
}
