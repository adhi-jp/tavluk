#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings =
    test_data::Strings::new(include_str!("fixtures/git_windows.json"));

use std::{
    fs,
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use tavluk_lib::{
    folders::{Decision, Store},
    git::{Change, Commit, CommitReport, LIMIT, Place, Report, Service, Status},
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
    git_output(dir, args);
}

fn git_output(dir: &Path, args: &[&str]) -> String {
    run(
        Command::new("git.exe")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .arg("-C")
            .arg(dir)
            .args(args),
        true,
    )
}

fn repo(path: &Path) {
    fs::create_dir(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.name", "Test"]);
    git(path, &["config", "user.email", "test@example.invalid"]);
    fs::write(path.join(STRINGS.get("tracked_unicode_file")), "base\n").unwrap();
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
                        reason = "FILE_ATTRIBUTE_READONLY"
                    )]
                    permissions.set_readonly(false);
                    let _ = fs::set_permissions(item.path(), permissions);
                }
            }
        }
        writable(self.path());
    }
}

struct Git {
    service: Service,
    folders: Arc<Store>,
    _data: tempfile::TempDir,
}

impl Git {
    fn new(files: LocalFiles) -> Self {
        let data = tempfile::tempdir_in("target").unwrap();
        let folders = Arc::new(Store::load(data.path()));
        Self {
            service: Service::new(files, folders.clone()),
            folders,
            _data: data,
        }
    }

    fn trust(&self, env: &Environment, path: &str, trusted: bool) {
        let decision = Decision {
            environment: env.clone(),
            path: path.into(),
            trusted,
        };
        self.folders.decide(decision).unwrap();
    }

    fn locate(&self, env: &Environment, dir: &str) -> Result<Place, Report> {
        self.service.locate(env, dir, Instant::now() + LIMIT)
    }

    fn refresh(&self, env: &Environment, root: &str) -> Report {
        self.service.status(env, root, Instant::now() + LIMIT)
    }

    fn query(&self, env: &Environment, dir: &str) -> Report {
        self.refresh(env, &self.locate(env, dir).unwrap().root.unwrap())
    }
}

fn status(git: &Git, env: &Environment, dir: &str) -> Status {
    git.trust(env, &git.locate(env, dir).unwrap().root.unwrap(), true);
    match git.query(env, dir) {
        Report::Repository(result) => *result,
        report => panic!("{report:?}"),
    }
}

fn names(files: &[Change]) -> Vec<(char, &str, Option<&str>)> {
    files
        .iter()
        .map(|file| (file.state, file.path.as_str(), file.from.as_deref()))
        .collect()
}

// The filter leaves a file beside the one that it reads.
fn add_filter(path: &Path) {
    git(
        path,
        &["config", "filter.mark.clean", "cat > filter.called"],
    );
    fs::write(path.join(".gitattributes"), "*.txt filter=mark\n").unwrap();
    edit(&path.join(STRINGS.get("tracked_unicode_file")));
}

// Git compares the content only if the size is the same and the time is not.
fn edit(file: &Path) {
    fs::write(file, "edit\n").unwrap();
    fs::File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(30))
        .unwrap();
}

fn filtered(path: &Path) -> bool {
    path.join("filter.called").exists()
}

fn junction(link: &Path, target: &Path) {
    run(
        Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/j"])
            .args([link, target]),
        true,
    );
}

#[test]
fn a_failed_status_identifies_only_a_root_already_checked_for_trust() {
    let tmp = RepositoryDir::new();
    let path = std::env::current_dir().unwrap().join(tmp.path());
    git(&path, &["init"]);
    fs::write(path.join(".git/config"), "[broken").unwrap();
    let service = Git::new(files());
    let env = Environment::Windows;
    let root = service
        .locate(&env, path.to_str().unwrap())
        .unwrap()
        .root
        .unwrap();
    let status =
        |deadline| serde_json::to_value(service.service.status(&env, &root, deadline)).unwrap();
    assert_eq!(status(Instant::now())["kind"], "untrusted");
    service.trust(&env, &root, true);
    let failure = status(Instant::now() + LIMIT);
    assert_eq!(failure["kind"], "failed");
    assert_eq!(failure["trustedRoot"], root);
    let timeout = status(Instant::now());
    assert_eq!(timeout["kind"], "timeout");
    assert_eq!(timeout["trustedRoot"], root);
    service.trust(&env, &root, false);
    assert!(status(Instant::now()).get("trustedRoot").is_none());
}

#[test]
fn only_a_trusted_root_starts_git() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let outer = base.join(STRINGS.get("outer_unicode_directory"));
    let nested = outer.join("nested");
    let worktree = base.join("worktree");
    repo(&outer);
    git(&outer, &["worktree", "add", "-b", "other", "../worktree"]);
    repo(&nested);
    let service = Git::new(files());
    let env = Environment::Windows;
    let untrusted = |root: &Path| Report::Untrusted {
        root: root.to_str().unwrap().into(),
    };
    let check_untrusted = |root: &Path| {
        let sub = root.join("sub");
        assert_eq!(service.query(&env, sub.to_str().unwrap()), untrusted(root));
        assert_eq!(
            service.refresh(&env, root.to_str().unwrap()),
            untrusted(root)
        );
        assert!(!filtered(root));
    };
    let trust = |root: &Path, trusted| service.trust(&env, root.to_str().unwrap(), trusted);
    for root in [&outer, &nested, &worktree] {
        add_filter(root);
        fs::create_dir(root.join("sub")).unwrap();
        check_untrusted(root);
        trust(root, false);
        check_untrusted(root);
    }
    let link = base.join("link");
    junction(&link, &outer);
    trust(&link, true);
    assert_eq!(
        service.refresh(&env, link.to_str().unwrap()),
        untrusted(&outer)
    );
    assert!(!filtered(&outer));

    for (root, below) in [
        (&outer, &[&nested, &worktree][..]),
        (&nested, &[&worktree]),
        (&worktree, &[]),
    ] {
        trust(root, true);
        let Report::Repository(state) = service.query(&env, root.join("sub").to_str().unwrap())
        else {
            panic!()
        };
        assert_eq!(Path::new(&state.root), root);
        assert_eq!(state.unstaged, 1);
        assert!(filtered(root));
        for other in below {
            check_untrusted(other);
        }
    }
    trust(&outer, false);
    fs::remove_file(outer.join("filter.called")).unwrap();
    check_untrusted(&outer);
}

#[test]
fn a_trusted_root_that_is_no_repository_any_more_starts_no_git_above_it() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    // The separator keeps Git from reading the folder where its search has to end.
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let (outer, worktree) = (base.join("a;b"), base.join("c;d"));
    repo(&outer);
    git(&outer, &["worktree", "add", "-b", "other", "../c;d"]);
    add_filter(&outer);
    fs::create_dir(outer.join("plain")).unwrap();
    fs::create_dir_all(outer.join("damaged/.git")).unwrap();
    fs::write(outer.join("damaged/.git/HEAD"), "damaged").unwrap();
    let service = Git::new(files());
    let env = Environment::Windows;
    for name in ["plain", "damaged"] {
        let root = outer.join(name);
        service.trust(&env, root.to_str().unwrap(), true);
        let report = service.refresh(&env, root.to_str().unwrap());
        assert!(matches!(report, Report::NoRepository { .. }), "{report:?}");
        assert!(!filtered(&outer));
    }
    assert_eq!(status(&service, &env, outer.to_str().unwrap()).unstaged, 1);
    assert!(filtered(&outer));
    let state = status(&service, &env, worktree.to_str().unwrap());
    assert_eq!((state.branch.as_str(), state.unstaged), ("other", 0));
}

#[test]
fn a_trusted_repository_starts_no_git_in_its_submodules() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let (inner, outer) = (base.join("inner"), base.join("outer"));
    repo(&inner);
    repo(&outer);
    let source = inner.to_str().unwrap();
    git(
        &outer,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            source,
            "sub",
        ],
    );
    git(&outer, &["commit", "-m", "submodule"]);
    let sub = outer.join("sub");
    git(&sub, &["config", "user.name", "Test"]);
    git(&sub, &["config", "user.email", "test@example.invalid"]);
    add_filter(&sub);
    let service = Git::new(files());
    let env = Environment::Windows;
    let get = |dir: &Path| status(&service, &env, dir.to_str().unwrap());
    let state = get(&outer);
    assert!(!filtered(&sub));
    assert_eq!((state.staged, state.unstaged, state.untracked), (0, 0, 0));
    let root = sub.to_str().unwrap().to_owned();
    assert_eq!(service.query(&env, &root), Report::Untrusted { root });
    assert!(!filtered(&sub));
    assert_eq!(get(&sub).unstaged, 1);
    assert!(filtered(&sub));
    git(&sub, &["commit", "-am", "new"]);
    fs::remove_file(sub.join("filter.called")).unwrap();
    edit(&sub.join(STRINGS.get("tracked_unicode_file")));
    assert_eq!(get(&outer).unstaged, 1);
    assert!(!filtered(&sub));
}

#[test]
fn the_nearest_git_entry_is_the_root_and_a_link_is_not_followed() {
    if running_as_filter() {
        return;
    }
    let tmp = tempfile::tempdir_in("target").unwrap();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let env = Environment::Windows;
    let service = Git::new(files());
    let locate = |dir: &Path| service.locate(&env, dir.to_str().unwrap());
    let place = |directory: &Path, root: &Path| {
        Ok(Place {
            directory: directory.to_str().unwrap().into(),
            root: Some(root.to_str().unwrap().into()),
        })
    };
    // The checkout with this test can itself be a repository.
    let above = locate(&base).unwrap().root;
    let plain = base.join("plain");
    fs::create_dir(&plain).unwrap();
    assert_eq!(locate(&plain).unwrap().root, above);

    let outer = base.join(STRINGS.get("outer_unicode_directory"));
    fs::create_dir_all(outer.join(".git")).unwrap();
    assert_eq!(locate(&outer).unwrap().root, above);
    fs::write(outer.join(".git/HEAD"), []).unwrap();
    for name in ["empty", "file", "linked", "dangling"] {
        fs::create_dir_all(outer.join(name).join("sub")).unwrap();
    }
    fs::create_dir(outer.join("empty/.git")).unwrap();
    fs::write(outer.join("file/.git"), "gitdir: //server.invalid/share").unwrap();
    junction(&outer.join("linked/.git"), &plain);
    junction(&outer.join("dangling/.git"), &base.join("missing"));
    junction(&base.join("link"), &outer.join("file"));
    for (dir, root) in [
        (outer.clone(), outer.clone()),
        (outer.join(r"empty\sub"), outer.clone()),
        (outer.join(r"file\sub"), outer.join("file")),
        (outer.join(r"linked\sub"), outer.join("linked")),
        (outer.join(r"dangling\sub"), outer.join("dangling")),
    ] {
        assert_eq!(locate(&dir), place(&dir, &root));
    }
    assert_eq!(
        locate(&base.join("link").join("sub")),
        place(&outer.join("file").join("sub"), &outer.join("file"))
    );
    // A decision counts for the name on the disk, not for the one that was typed.
    assert_eq!(
        locate(&base.join(STRINGS.get("outer_mixed_case_subpath"))),
        place(&outer.join(r"file\sub"), &outer.join("file"))
    );
    for path in [base.join("missing"), outer.join("file/.git")] {
        assert!(matches!(locate(&path), Err(Report::Failed { .. })));
    }
    let network = Git::new(LocalFiles {
        local_drive: |_| false,
        ..files()
    });
    assert!(matches!(
        network.locate(&env, outer.to_str().unwrap()),
        Err(Report::Failed { .. })
    ));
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
    let service = Git::new(files());
    let dir = path.to_str().unwrap();
    let around = status(&service, &Environment::Windows, dir);
    assert_eq!(Path::new(&around.root), base);
    assert_eq!(around.untracked, 1);
    service.trust(&Environment::Windows, dir, true);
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
    let path = base.join(STRINGS.get("unicode_checkout_name"));
    let second = base.join("other");
    let service = Git::new(files());
    let get = |dir: &Path| status(&service, &Environment::Windows, dir.to_str().unwrap());
    git(&base, &["init", "--bare", "bare"]);
    let bare = base.join("bare");
    let bare = bare.to_str().unwrap();
    let above = |dir| service.locate(&Environment::Windows, dir).unwrap().root;
    assert_eq!(above(bare), above(base.to_str().unwrap()));
    service.trust(&Environment::Windows, bare, true);
    assert!(matches!(
        service.refresh(&Environment::Windows, bare),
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
    git(
        &second,
        &[
            "mv",
            STRINGS.get("tracked_unicode_file"),
            STRINGS.get("renamed_unicode_file"),
        ],
    );
    fs::create_dir(second.join(STRINGS.get("untracked_unicode_directory"))).unwrap();
    for name in [
        STRINGS.get("untracked_first_file"),
        STRINGS.get("untracked_second_file"),
        "twice.txt",
    ] {
        fs::write(second.join(name), "new").unwrap();
    }
    git(&second, &["add", "twice.txt"]);
    fs::write(second.join("twice.txt"), "newer").unwrap();
    let other = get(&second);
    assert_eq!(other.branch, "other");
    assert_eq!((other.staged, other.unstaged, other.untracked), (2, 1, 1));
    assert_eq!(
        names(&other.files.staged),
        [
            ('A', "twice.txt", None),
            (
                'R',
                STRINGS.get("renamed_unicode_file"),
                Some(STRINGS.get("tracked_unicode_file"))
            )
        ]
    );
    assert_eq!(names(&other.files.unstaged), [('M', "twice.txt", None)]);
    assert_eq!(
        names(&other.files.untracked),
        [('?', STRINGS.get("untracked_directory_status"), None)]
    );
    git(&second, &["rm", "-f", "twice.txt"]);
    fs::remove_file(second.join(STRINGS.get("renamed_unicode_file"))).unwrap();
    assert_eq!(
        names(&get(&second).files.unstaged),
        [('D', STRINGS.get("renamed_unicode_file"), None)]
    );
    fs::write(second.join(STRINGS.get("renamed_unicode_file")), "base\n").unwrap();
    assert_eq!(get(&path).staged, 0);
    git(
        &second,
        &[
            "mv",
            STRINGS.get("renamed_unicode_file"),
            STRINGS.get("tracked_unicode_file"),
        ],
    );
    for (dir, content) in [(&path, "here"), (&second, "there")] {
        fs::write(dir.join(STRINGS.get("tracked_unicode_file")), content).unwrap();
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
    assert_eq!(
        names(&conflict.files.conflicted),
        [('U', STRINGS.get("tracked_unicode_file"), None)]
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
    let service = Git::new(files());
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
    fs::write(path.join(STRINGS.get("tracked_unicode_file")), "edit\n").unwrap();
    fs::File::options()
        .write(true)
        .open(path.join(STRINGS.get("tracked_unicode_file")))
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
    fn new() -> Self {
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
        Self { distro, path }
    }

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
                "sh",
                STRINGS.get("tracked_unicode_file"),
                STRINGS.get("renamed_unicode_file"),
                STRINGS.get("untracked_unicode_image"),
                STRINGS.get("nested_directory_without_git"),
                STRINGS.get("nested_checkout"),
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
            eprintln!(
                include_str!("fixtures/git_windows/temporary_checkout_cleanup_failed.txt"),
                path = self.path
            );
        }
    }
}

#[test]
fn wsl_repository_recent_files_and_stalled_linux_process_group() {
    if running_as_filter() {
        return;
    }
    let temp = WslTemp::new();
    let distro = temp.distro.clone();
    let path = temp.path.clone();
    let env = Environment::Wsl(distro.clone());
    let files = LocalFiles::new(vec![distro]);
    let service = Git::new(files.clone());
    temp.shell(include_str!("fixtures/git_windows/wsl_rename_checkout.sh"));
    let untrusted = |root: &str| Report::Untrusted { root: root.into() };
    assert_eq!(
        service.query(&env, &format!("{path}/child")),
        untrusted(&path)
    );
    let s = status(&service, &env, &format!("{path}/child"));
    assert_eq!(s.root, path);
    assert_eq!((s.staged, s.untracked, s.upstream), (1, 3, None));
    assert_eq!(
        names(&s.files.staged),
        [(
            'R',
            STRINGS.get("renamed_unicode_file"),
            Some(STRINGS.get("tracked_unicode_file"))
        )]
    );
    assert_eq!(
        names(&s.files.untracked),
        [
            ('?', "link.png", None),
            ('?', "target/", None),
            ('?', STRINGS.get("untracked_unicode_image"), None)
        ]
    );
    temp.shell(include_str!(
        "fixtures/git_windows/wsl_nested_repositories.sh"
    ));
    for (dir, directory, root) in [
        ("", "", ""),
        (
            STRINGS.get("nested_directory_without_git"),
            STRINGS.get("nested_directory_without_git"),
            "",
        ),
        ("/to-sub", STRINGS.get("nested_directory_without_git"), ""),
        (
            STRINGS.get("nested_checkout_child"),
            STRINGS.get("nested_checkout_child"),
            STRINGS.get("nested_checkout"),
        ),
        (
            "/to-nested",
            STRINGS.get("nested_checkout_child"),
            STRINGS.get("nested_checkout"),
        ),
        ("/empty/.git/x", "/empty/.git/x", ""),
        ("/dangling", "/dangling", "/dangling"),
        ("/head", "/head", "/head"),
    ] {
        assert_eq!(
            service.locate(&env, &format!("{path}{dir}")),
            Ok(Place {
                directory: format!("{path}{directory}"),
                root: Some(format!("{path}{root}")),
            })
        );
    }
    assert_eq!(service.locate(&env, "/").unwrap().directory, "/");
    let share = |path: &str| {
        format!(
            r"\\wsl.localhost\{}{}",
            temp.distro,
            path.replace('/', "\\")
        )
    };
    let (windows, root) = (Environment::Windows, share(&path));
    assert_eq!(
        service.locate(&windows, &share(&format!("{path}/child"))),
        Ok(Place {
            directory: share(&format!("{path}/child")),
            root: Some(root.clone()),
        })
    );
    service.trust(&windows, &root, true);
    match service.refresh(&windows, &root) {
        Report::Repository(state) => assert_eq!(state.root, root),
        // Git for Windows can refuse the folder of a Linux user, but it has to find it.
        Report::Failed { reason, .. } => assert!(
            reason.contains(STRINGS.get("git_ownership_error")),
            "{reason}"
        ),
        report => panic!("{report:?}"),
    }
    // A trusted root became a link to another repository, or an ordinary folder in one.
    temp.shell(
        r#"
        git init a:b
        cd a:b
        echo base > x.txt
        echo '*.txt filter=mark' > .gitattributes
        git add .
        git config filter.mark.clean 'cat > filter.called'
        echo edit > x.txt
        touch -d '-1 minute' x.txt
        mkdir -p plain damaged/.git
        ln -s . link
        line='feed
'
        git init "$line"
        ln -s "$line" feed
    "#,
    );
    let other = format!("{path}/a:b");
    let filtered = || temp.shell("[ -e a:b/filter.called ] && echo yes || echo no") == "yes";
    for name in ["plain", "damaged", "link", "feed"] {
        let root = format!("{other}/{name}");
        service.trust(&env, &root, true);
        let report = service.refresh(&env, &root);
        assert!(matches!(report, Report::NoRepository { .. }), "{report:?}");
        assert!(!filtered());
    }
    assert_eq!(status(&service, &env, &other).root, other);
    assert!(filtered());
    let drive = format!("{path}/to-drive");
    assert_eq!(
        service.locate(&env, &drive).unwrap().directory,
        "/mnt/c/Windows"
    );
    let network = Git::new(LocalFiles {
        local_drive: |_| false,
        ..files.clone()
    });
    assert!(matches!(
        network.locate(&env, &drive),
        Err(Report::Failed { .. })
    ));
    for missing in ["/missing", STRINGS.get("missing_unicode_path")] {
        assert!(matches!(
            service.locate(&env, &format!("{path}{missing}")),
            Err(Report::Failed { .. })
        ));
    }
    let ctx = Context {
        environment: &env,
        hostname: Some("host"),
        home: None,
        directory: &path,
        root: None,
    };
    let expected = format!(
        include_str!("fixtures/git_windows/windows_wsl_unc_image.txt"),
        temp.distro,
        path.replace('/', "\\")
    );
    for target in [
        STRINGS.get("encoded_image_name").to_owned(),
        format!(
            include_str!("fixtures/git_windows/qualified_image_with_position.txt"),
            path = path
        ),
        format!(
            include_str!("fixtures/git_windows/wsl_localhost_image_url.txt"),
            temp.distro,
            path = path
        ),
    ] {
        assert_eq!(files.resolve(&target, &ctx).unwrap(), Path::new(&expected));
    }
    let list = recent(&files, &env, &path).unwrap();
    assert!(!list.incomplete);
    assert_eq!(list.images.len(), 1);
    assert_eq!(
        list.images[0].path,
        Path::new(&format!(
            include_str!("fixtures/git_windows/wsl_image_path.txt"),
            path = path
        ))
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
            &format!(
                include_str!("fixtures/git_windows/wsl_dollar_image_url.txt"),
                temp.distro,
                path = path
            ),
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
    temp.shell(STRINGS.get("create_regular_file_fixtures"));
    for prefix in ["regular-file", "link-to-file", "missing"] {
        let result = files.resolve(&format!("{prefix}/../picture.png"), &ctx);
        assert!(result.is_err(), "{prefix}: {result:?}");
    }
    assert_eq!(
        files.resolve("real/../picture.png", &nested).unwrap(),
        files.resolve("picture.png", &ctx).unwrap()
    );
    service.trust(&env, &format!("{path}/child"), true);
    assert!(matches!(
        service.refresh(&env, &format!("{path}/child")),
        Report::NoRepository { .. }
    ));
    temp.shell(include_str!(
        "fixtures/git_windows/wsl_rename_and_branch.sh"
    ));
    let s = status(&service, &env, &path);
    assert_eq!((s.ahead, s.behind), (Some(0), Some(0)));
    temp.shell(include_str!(
        "fixtures/git_windows/wsl_divergent_worktree.sh"
    ));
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
    temp.shell(include_str!("fixtures/git_windows/wsl_stalled_worktree.sh"));
    let other = format!("{path}/other");
    service.trust(&env, &other, false);
    assert_eq!(service.refresh(&env, &other), untrusted(&other));
    temp.shell("test ! -e other/helper.pid");
    service.trust(&env, &other, true);
    let report = service.refresh(&env, &other);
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

fn inspected(report: CommitReport) -> Commit {
    match report {
        CommitReport::Commit(commit) => *commit,
        error => panic!("{error:?}"),
    }
}

#[test]
fn preview_reads_loose_and_packed_objects_beyond_the_legacy_path_limit() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let src = base.join("src");
    repo(&src);
    let oid = git_output(&src, &["rev-parse", "HEAD"]);
    let root = base.join("x".repeat(214usize.saturating_sub(base.as_os_str().len()).max(1)));
    let directory = root.to_str().unwrap();
    let service = Git::new(files());
    let env = Environment::Windows;
    service.trust(&env, directory, true);
    for packed in [false, true] {
        if packed {
            git(&src, &["repack", "-ad"]);
        }
        fs::rename(&src, &root).unwrap();
        let result =
            service
                .service
                .commit(&env, directory, None, None, &oid, Instant::now() + LIMIT);
        fs::rename(&root, &src).unwrap();
        assert_eq!(inspected(result).id, oid);
    }
}

#[test]
fn preview_follows_a_worktree_case_change_only_after_trusting_the_new_spelling() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let main = base.join("main");
    repo(&main);
    let id = git_output(&main, &["rev-parse", "HEAD"]);
    git(&main, &["worktree", "add", "--detach", "../Work/mass"]);

    let service = Git::new(files());
    let env = Environment::Windows;
    let linked = base.join("work").join("mass");
    let dir = linked.to_str().unwrap();
    let root = || service.locate(&env, dir).unwrap().root.unwrap();
    let preview = || {
        service
            .service
            .commit(&env, dir, None, None, &id, Instant::now() + LIMIT)
    };
    let old = root();
    service.trust(&env, &old, true);
    assert_eq!(inspected(preview()).id, id);

    // Git keeps the old spelling in .git/worktrees/mass/gitdir.
    fs::rename(base.join("Work"), base.join("work")).unwrap();
    let new = root();
    assert_ne!(old, new);
    assert!(matches!(preview(), CommitReport::Untrusted));
    service.trust(&env, &new, true);
    assert_eq!(inspected(preview()).id, id);

    // Both names uppercase to MASS, but they are different directories.
    let other = linked.with_file_name("maß");
    git(&main, &["worktree", "add", "--detach", "../work/maß"]);
    fs::write(
        main.join(".git/worktrees/mass/gitdir"),
        other.join(".git").to_str().unwrap().replace('\\', "/"),
    )
    .unwrap();
    assert!(matches!(preview(), CommitReport::Unsupported));

    fs::rename(&other, base.join("moved")).unwrap();
    junction(&other, &linked);
    assert!(matches!(preview(), CommitReport::Unsupported));
    fs::remove_dir(other).unwrap();
}

#[test]
fn preview_reads_the_exact_object_and_its_first_parent_without_repository_commands() {
    if running_as_filter() {
        return;
    }
    let tmp = RepositoryDir::new();
    let base = std::env::current_dir().unwrap().join(tmp.path());
    let dir = base.join("a;b");
    let linked = base.join("b");
    fs::create_dir(&dir).unwrap();
    let run = |args: &[&str]| git(&dir, args);
    let oid = |name: &str| git_output(&dir, &["rev-parse", name]);
    run(&["init", "-b", "main", "--object-format=sha1"]);
    run(&["config", "user.name", "0"]);
    run(&["config", "user.email", "0@0.invalid"]);
    run(&["config", "core.autocrlf", "false"]);
    fs::write(dir.join("a"), b"1\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "1"]);
    let first = oid("HEAD");
    let blob = oid("HEAD:a");
    let date = git_output(&dir, &["show", "-s", "--format=%aI", "HEAD"]);
    run(&["branch", "b"]);
    run(&["mv", "--", "a", "- x"]);
    fs::write(dir.join("b"), [0, 1, 2]).unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "2"]);
    let second = oid("HEAD");
    run(&["branch", &first[..8]]);
    run(&["tag", "-a", "t", "-m", "0"]);
    let tag = oid("t");
    run(&["worktree", "add", "../b", "b"]);
    fs::write(linked.join("c"), b"3\n").unwrap();
    git(&linked, &["add", "."]);
    git(&linked, &["commit", "-m", "3"]);
    let side = oid("refs/heads/b");
    run(&["merge", "--no-ff", "-m", "4", "refs/heads/b"]);
    let merge = oid("HEAD");
    let short = git_output(&dir, &["rev-parse", "--short=4", &first]);
    run(&["replace", &first, &side]);
    for name in ["diff.external", "diff.x.textconv", "core.fsmonitor"] {
        run(&["config", name, "touch x.called"]);
    }
    fs::write(dir.join(".gitattributes"), b"* diff=x\n").unwrap();

    let service = Git::new(files());
    let env = Environment::Windows;
    let root = dir.to_str().unwrap();
    let other = linked.to_str().unwrap();
    let read = |folder: &str, known: Option<&str>, hash: &str| {
        service
            .service
            .commit(&env, folder, None, known, hash, Instant::now() + LIMIT)
    };
    let query = |hash: &str| read(root, None, hash);
    let id = |hash: &str| {
        service
            .service
            .commit_id(&env, root, None, None, hash, Instant::now() + LIMIT)
    };
    assert!(matches!(id(&short), Err(CommitReport::Untrusted)));
    assert!(matches!(query("abcd^"), CommitReport::Invalid));
    assert!(matches!(query(&first), CommitReport::Untrusted));
    service.trust(&env, root, true);
    assert!(matches!(
        read(root, Some(other), &first),
        CommitReport::NoRepository
    ));
    assert!(matches!(read(other, None, &side), CommitReport::Untrusted));
    assert!(matches!(query(&"a".repeat(41)), CommitReport::Invalid));
    assert!(matches!(query(&"0".repeat(40)), CommitReport::Unknown));
    for hash in [&tag, &blob] {
        assert!(matches!(query(hash), CommitReport::NotCommit));
    }
    let commit = inspected(query(&first[..8].to_ascii_uppercase()));
    assert_eq!(commit.root, root);
    assert_eq!(commit.id, first);
    assert_eq!(commit.message, "1\n");
    assert_eq!(commit.author, "0 <0@0.invalid>");
    assert_eq!(commit.date, date);
    assert!(commit.parents.is_empty());
    assert_eq!(commit.files.len(), 1);
    assert_eq!(commit.files[0].state, 'A');
    assert_eq!(commit.files[0].path, "a");
    assert!(commit.files[0].patch.contains("\n+1\n"));
    let commit = inspected(query(&second));
    assert_eq!(commit.files.len(), 2);
    assert_eq!(commit.files[0].state, 'R');
    assert_eq!(commit.files[0].from.as_deref(), Some("a"));
    assert_eq!(commit.files[0].path, "- x");
    assert!(commit.files[1].binary);
    let commit = inspected(read(root, Some(root), &merge));
    assert_eq!(commit.parents, [second, side.clone()]);
    assert_eq!(commit.files.len(), 1);
    assert_eq!(commit.files[0].path, "c");
    assert!(commit.files[0].patch.contains("\n+3\n"));
    assert!(!dir.join("x.called").exists());

    service.trust(&env, root, false);
    service.trust(&env, other, true);
    assert_eq!(inspected(read(other, None, &side)).id, side);
    assert!(matches!(query(&first), CommitReport::Untrusted));
    fs::write(
        linked.join(".git"),
        "gitdir: //s.invalid/x/.git/worktrees/b\n",
    )
    .unwrap();
    assert!(matches!(
        read(other, None, &side),
        CommitReport::Unsupported
    ));

    // A second loose object name with the same prefix must veto a lookup
    // before Git can choose by type, even if that object is damaged.
    service.trust(&env, root, true);
    let objects = dir.join(".git/objects");
    let loose = |id: &str| objects.join(&id[..2]).join(&id[2..]);
    let duplicate = loose(&format!("{short}{}", "0".repeat(40 - short.len())));
    fs::copy(loose(&blob), &duplicate).unwrap();
    assert!(matches!(query(&short), CommitReport::Ambiguous));
    assert!(matches!(id(&short), Err(CommitReport::Ambiguous)));
    fs::rename(duplicate, base.join("0")).unwrap();
    assert_eq!(inspected(query(&short)).id, first);

    // Neither a broken include nor a partial clone is a reason to consult a
    // helper. Missing content must stay missing.
    fs::write(dir.join(".git/invalid"), b"[\n").unwrap();
    let config = dir.join(".git/config");
    let mut contents = fs::read_to_string(&config).unwrap();
    contents.push_str("[remote \"origin\"]\n promisor = true\n url = ext::touch fetch.called\n[include]\n path = invalid\n");
    fs::write(config, contents).unwrap();
    assert_eq!(inspected(query(&first)).id, first);
    fs::rename(loose(&blob), base.join("1")).unwrap();
    assert!(matches!(query(&first), CommitReport::Unavailable));
    assert_eq!(id(&short).unwrap(), first);
    assert!(!loose(&blob).exists());
    assert!(!dir.join("fetch.called").exists());
    fs::write(objects.join("info/alternates"), b"../x\n").unwrap();
    assert!(matches!(query(&first), CommitReport::Unsupported));
}

#[test]
fn wsl_commit_objects_keep_raw_names_and_never_follow_a_link_to_another_store() {
    if running_as_filter() {
        return;
    }
    let temp = WslTemp::new();
    let env = Environment::Wsl(temp.distro.clone());
    let service = Git::new(LocalFiles::new(vec![temp.distro.clone()]));
    let id = temp.shell(
        r#"
        export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
        export GIT_AUTHOR_DATE='@1000000000 +0000' GIT_COMMITTER_DATE='@1000000000 +0000'
        git init -q --object-format=sha256 -b main
        git config user.name 0
        git config user.email 0@0.invalid
        printf '1\n' > "$(printf 'a\tb\nc')"
        git add .
        git commit -qm 1
        mkdir d
        git repack -adq
        git config diff.external 'touch x.called'
        git config remote.origin.promisor true
        git config remote.origin.url 'ext::touch fetch.called'
        git rev-parse HEAD
    "#,
    );
    let dir = format!("{}/d", temp.path);
    let host = temp.shell("cat /proc/sys/kernel/hostname");
    let read = |token: &str| {
        service.service.commit(
            &env,
            &dir,
            Some(&host),
            Some(&temp.path),
            token,
            Instant::now() + LIMIT,
        )
    };
    assert_eq!(id.len(), 64);
    assert!(matches!(read(&id), CommitReport::Untrusted));
    service.trust(&env, &temp.path, true);
    assert!(matches!(
        service.service.commit(
            &env,
            &dir,
            Some("another-host.invalid"),
            Some(&temp.path),
            &id,
            Instant::now() + LIMIT
        ),
        CommitReport::Unsupported
    ));
    for n in [4, 40, 63, 64] {
        let commit = inspected(read(&id[..n]));
        assert_eq!(commit.id, id);
        assert_eq!(commit.files[0].path, "a\tb\nc");
        assert!(commit.files[0].patch.contains("\n+1"));
    }
    assert!(matches!(read(&"a".repeat(65)), CommitReport::Invalid));
    assert!(matches!(read(&"0".repeat(64)), CommitReport::Unknown));
    temp.shell("test ! -e x.called && test ! -e fetch.called && ln -s ../.. .git/objects/x");
    assert!(matches!(read(&id), CommitReport::Unsupported));
}

#[test]
fn repository_file_uses_the_trusted_worktree_and_reads_only_bounded_text() {
    use tavluk_lib::git::FileReport::*;
    if running_as_filter() {
        return;
    }
    let temp = RepositoryDir::new();
    let base = std::env::current_dir().unwrap().join(temp.path());
    let path = base.join("repo");
    repo(&path);
    let docs = path.join("docs");
    fs::create_dir_all(docs.join("plans")).unwrap();
    let file = docs.join("plans/a.md");
    fs::write(&file, "abc").unwrap();
    fs::write(path.join(".gitignore"), "docs/").unwrap();
    let git = Git::new(files());
    let env = Environment::Windows;
    let dir = docs.to_str().unwrap();
    let root = git.locate(&env, dir).unwrap().root.unwrap();
    let read = |name, known| {
        git.service
            .repository_file(&env, dir, None, known, name, Instant::now() + LIMIT)
    };
    let external = |name, known| {
        git.service
            .repository_path(&env, dir, None, known, name, Instant::now() + LIMIT)
    };
    let name = "docs/plans/a.md";
    assert!(matches!(read(name, None), Untrusted));
    assert!(matches!(external(name, None), Err(Untrusted)));
    git.trust(&env, &root, true);
    assert_eq!(
        external(name, Some(&root)).unwrap(),
        Path::new(&root).join(name)
    );
    assert!(matches!(external(name, Some(dir)), Err(Unavailable)));
    assert!(matches!(read(name, Some(&root)), File { text, .. } if text == "abc"));
    fs::write(path.join("README.md"), "123").unwrap();
    assert!(matches!(read("README.md", None), File { text, .. } if text == "123"));
    assert!(matches!(read(name, Some(dir)), Unavailable));
    junction(&path.join("link"), &docs);
    for bad in [
        "link/plans/a.md",
        "docs/../docs/plans/a.md",
        ".git/HEAD",
        "docs/plans/a.md:stream",
        "//server/share/a.md",
        "C:/a.md",
        "docs/plans",
    ] {
        assert!(matches!(read(bad, None), Unavailable), "{bad}");
        assert!(matches!(external(bad, None), Err(Unavailable)), "{bad}");
    }
    fs::write(&file, vec![b'a'; 1024 * 1024]).unwrap();
    assert!(matches!(read(name, None), File { text, .. } if text.len() == 1024 * 1024));
    fs::write(&file, vec![b'a'; 1024 * 1024 + 1]).unwrap();
    assert!(matches!(read(name, None), TooLarge));
    assert!(external(name, None).is_ok());
    for bytes in [b"\x00", b"\xff"] {
        fs::write(&file, bytes).unwrap();
        assert!(matches!(read(name, None), Unsupported));
    }
    fs::write(&file, "xyz").unwrap();
    git_output(&docs.join("plans"), &["init", "-b", "main"]);
    assert!(matches!(read(name, None), Unavailable));
    assert!(matches!(external(name, None), Err(Unavailable)));
}

#[test]
fn wsl_repository_file_rejects_links_and_pipes() {
    use tavluk_lib::git::FileReport::*;
    if running_as_filter() {
        return;
    }
    let temp = WslTemp::new();
    temp.shell(include_str!("fixtures/git_windows/wsl_text_files.sh"));
    let env = Environment::Wsl(temp.distro.clone());
    let git = Git::new(LocalFiles::new(vec![temp.distro.clone()]));
    git.trust(&env, &temp.path, true);
    let read = |name, host| {
        git.service
            .repository_file(&env, &temp.path, host, None, name, Instant::now() + LIMIT)
    };
    let external = |name, host| {
        git.service
            .repository_path(&env, &temp.path, host, None, name, Instant::now() + LIMIT)
    };
    assert!(external("docs/a.md", None).unwrap().is_absolute());
    for (name, host) in [
        ("docs/a.md", Some("another-host.invalid")),
        ("docs/b.md", None),
        ("docs/c.md", None),
    ] {
        assert!(matches!(external(name, host), Err(Unavailable)));
    }
    assert!(matches!(read("docs/a.md", None), File { text, .. } if text == "abc\n"));
    assert!(matches!(
        read("docs/a.md", Some("another-host.invalid")),
        Unavailable
    ));
    assert!(matches!(read("docs/b.md", None), Unavailable));
    assert!(matches!(read("docs/c.md", None), Unavailable));
}
