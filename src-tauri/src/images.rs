use crate::language::Text;
use crate::{
    git,
    paths::{Environment, LocalFiles},
};
use image::{
    AnimationDecoder, ImageDecoder, ImageFormat, ImageReader,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Cursor, Read},
    os::windows::{fs::MetadataExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::http::{Response, header};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
    },
};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 100_000_000;
const DAY: u64 = 86_400_000;
const SEARCH_TIME: Duration = Duration::from_secs(5);
const LINK_REFRESH: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageInfo {
    pub id: String,
    pub media_type: &'static str,
    pub width: u32,
    pub height: u32,
    pub size: u64,
    pub modified: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Change {
    Updated(ImageInfo),
    Waiting { id: String },
    Gone { id: String },
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Stamp {
    time: SystemTime,
    size: u64,
    identity: Option<(u32, u32, u32)>,
}

impl Stamp {
    fn read(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::other(Text::NotRegularFile.get()));
        }
        // A replacement may preserve both size and mtime. Some filesystems
        // cannot report a file index, so keep watching those by time and size.
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let identity =
            unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
                .ok()
                .map(|_| {
                    (
                        info.dwVolumeSerialNumber,
                        info.nFileIndexHigh,
                        info.nFileIndexLow,
                    )
                });
        Ok(Self {
            identity,
            time: meta.modified()?,
            size: meta.len(),
        })
    }
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

struct Image {
    info: ImageInfo,
    path: PathBuf,
    bytes: Vec<u8>,
    stamp: Stamp,
}

fn frames<'a>(decoder: impl AnimationDecoder<'a>) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut any = false;
    for frame in decoder.into_frames() {
        frame.map_err(io::Error::other)?;
        any = true;
        if Instant::now() >= deadline {
            break;
        }
    }
    if !any {
        return Err(io::Error::other(Text::ImageHasNoFrames.get()));
    }
    Ok(())
}

fn jpeg_scan_complete(bytes: &[u8]) -> bool {
    // Skip embedded thumbnails by segment length. A motion photo's trailer
    // can contain a spurious scan marker after the real end of the image.
    let Some(mut rest) = bytes.strip_prefix(b"\xff\xd8") else {
        return false;
    };
    while let [0xff, marker, segment @ ..] = rest {
        match marker {
            0xff => {
                rest = &rest[1..];
                continue;
            }
            0x00 | 0xd8 | 0xd9 => return false,
            _ => {}
        }
        let Some(&length) = segment.first_chunk::<2>() else {
            return false;
        };
        let length = u16::from_be_bytes(length) as usize;
        if length < 2 || length > segment.len() {
            return false;
        }
        rest = &segment[length..];
        if *marker == 0xda {
            return rest.windows(2).any(|pair| pair == b"\xff\xd9");
        }
    }
    false
}

fn check_image(bytes: &[u8], modified: SystemTime) -> io::Result<(&'static str, u32, u32)> {
    let format = image::guess_format(bytes).map_err(io::Error::other)?;
    // Some decoders accept a missing trailer after the last scanline.
    let settled = modified
        .elapsed()
        .is_ok_and(|age| age >= Duration::from_secs(2));
    let media = match format {
        ImageFormat::Png if settled || bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82") => "image/png",
        ImageFormat::Jpeg
            if bytes.ends_with(b"\xff\xd9") || (settled && jpeg_scan_complete(bytes)) =>
        {
            "image/jpeg"
        }
        ImageFormat::Gif if bytes.ends_with(b";") => "image/gif",
        ImageFormat::WebP
            if bytes.len() >= 12
                && u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize + 8
                    == bytes.len() =>
        {
            "image/webp"
        }
        _ => return Err(io::Error::other(Text::UnsupportedOrIncompleteImage.get())),
    };
    let reader = || ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader().into_dimensions().map_err(io::Error::other)?;
    if !(1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height))) {
        return Err(io::Error::other(Text::ImagePixelLimit.get()));
    }
    let input = Cursor::new(bytes);
    match format {
        ImageFormat::Gif => {
            let mut gif = GifDecoder::new(input).map_err(io::Error::other)?;
            gif.set_limits(image::Limits::default())
                .map_err(io::Error::other)?;
            frames(gif)?;
        }
        ImageFormat::Png => {
            let png = PngDecoder::with_limits(input, image::Limits::default())
                .map_err(io::Error::other)?;
            if png.is_apng().map_err(io::Error::other)? {
                frames(png.apng().map_err(io::Error::other)?)?;
            } else {
                decode(png)?;
            }
        }
        ImageFormat::WebP => {
            let webp = WebPDecoder::new(input).map_err(io::Error::other)?;
            if webp.has_animation() {
                frames(webp)?;
            } else {
                decode(webp)?;
            }
        }
        _ => decode(reader().into_decoder().map_err(io::Error::other)?)?,
    }
    Ok((media, width, height))
}

fn decode(decoder: impl ImageDecoder) -> io::Result<()> {
    let mut pixels = Vec::new();
    let count = decoder.total_bytes() as usize;
    pixels.try_reserve_exact(count).map_err(io::Error::other)?;
    pixels.resize(count, 0);
    decoder.read_image(&mut pixels).map_err(io::Error::other)
}

fn load(file: File, id: String, path: PathBuf) -> io::Result<Image> {
    let stamp = Stamp::read(&file)?;
    if stamp.size > MAX_BYTES {
        return Err(io::Error::other(Text::ImageSizeLimit.get()));
    }
    let mut bytes = Vec::with_capacity(stamp.size as usize);
    (&file).take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != stamp.size || Stamp::read(&file)? != stamp {
        return Err(io::Error::other(Text::FileChanging.get()));
    }
    drop(file);
    let (media_type, width, height) = check_image(&bytes, stamp.time)?;
    let info = ImageInfo {
        id,
        media_type,
        width,
        height,
        size: stamp.size,
        modified: millis(stamp.time),
    };
    Ok(Image {
        info,
        bytes,
        stamp,
        path,
    })
}

/// Validate the image without installing a preview or a file watcher.
pub(crate) fn external_path(files: &LocalFiles, path: &Path) -> io::Result<PathBuf> {
    let file = files.open(path, true, true)?;
    let stamp = load(file, String::new(), path.to_owned())?.stamp;
    checked_viewer_path(files, path, stamp)
}

fn checked_viewer_path(files: &LocalFiles, path: &Path, stamp: Stamp) -> io::Result<PathBuf> {
    let (file, resolved) = files.checked_open(path, false, true)?;
    // ShellExecute chooses the application by extension, even for files
    // that decoded successfully under a different name.
    if !image_name(&resolved) || stamp != Stamp::read(&file)? {
        return Err(io::Error::other(Text::CheckImageFile.get()));
    }
    Ok(resolved)
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ready,
    Waiting,
    Gone,
}

#[derive(Default)]
struct Retry {
    stamp: Option<Stamp>,
    attempts: usize,
    next: Option<Instant>,
}

impl Retry {
    fn due(&self, stamp: Stamp, now: Instant) -> bool {
        self.stamp != Some(stamp) || self.next.is_some_and(|next| now >= next)
    }

    fn failed(&mut self, stamp: Stamp, now: Instant) {
        if self.stamp != Some(stamp) {
            self.stamp = Some(stamp);
            self.attempts = 0;
        }
        // A final write may leave both the timestamp and the length unchanged.
        self.next = [1, 2, 4, 8]
            .get(self.attempts)
            .map(|&s| now + Duration::from_secs(s));
        self.attempts += 1;
    }
}

struct Store {
    files: LocalFiles,
    open: Mutex<HashMap<String, Image>>,
    notify: Box<dyn Fn(Change) + Send + Sync>,
}

pub struct Images(Arc<Store>);

impl Images {
    pub fn new(files: LocalFiles, notify: impl Fn(Change) + Send + Sync + 'static) -> Self {
        Self(Arc::new(Store {
            files,
            open: Mutex::default(),
            notify: Box::new(notify),
        }))
    }

    pub fn open(&self, path: &Path) -> io::Result<ImageInfo> {
        let id = format!(
            "{:?}",
            windows::core::GUID::new().map_err(io::Error::other)?
        );
        let (file, resolved) = self.0.files.checked_open(path, true, true)?;
        let image = load(file, id.clone(), path.to_owned())?;
        let info = image.info.clone();
        let mut open = self.0.open.lock().unwrap();
        // An individual frame decode cannot be interrupted. Keep slow files
        // from holding up polling for other previews.
        let store = Arc::downgrade(&self.0);
        let path = WatchPath {
            original: path.to_owned(),
            resolved,
            refresh: Instant::now() + LINK_REFRESH,
            missing: false,
        };
        let stamp = image.stamp;
        thread::Builder::new().spawn(move || watch(store, id, path, stamp))?;
        open.insert(info.id.clone(), image);
        Ok(info)
    }

    pub fn close(&self, id: &str) {
        self.0.open.lock().unwrap().remove(id);
    }

    pub(crate) fn clear(&self) {
        self.0.open.lock().unwrap().clear();
    }

    pub(crate) fn viewer_path(&self, id: &str) -> io::Result<PathBuf> {
        let (path, stamp) = {
            let open = self.0.open.lock().unwrap();
            let image = open.get(id).ok_or(io::ErrorKind::NotFound)?;
            (image.path.clone(), image.stamp)
        };
        checked_viewer_path(&self.0.files, &path, stamp)
    }

    pub fn response(&self, id: &str) -> Response<Vec<u8>> {
        let response = Response::builder()
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
        let open = self.0.open.lock().unwrap();
        match open.get(id) {
            Some(item) => response
                .header(header::CONTENT_TYPE, item.info.media_type)
                .body(item.bytes.clone())
                .unwrap(),
            None => response.status(404).body(Vec::new()).unwrap(),
        }
    }
}

struct WatchPath {
    original: PathBuf,
    resolved: PathBuf,
    refresh: Instant,
    missing: bool,
}

impl WatchPath {
    fn poll(&mut self, files: &LocalFiles, now: Instant) -> io::Result<(Stamp, bool)> {
        let inspect = |path: &Path| -> io::Result<_> {
            let (file, resolved) = files.checked_open(path, false, true)?;
            Ok((Stamp::read(&file)?, resolved))
        };
        let mut target = inspect(&self.resolved);
        let missing = target
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
        // Resolving a Linux link starts wsl.exe. Keep using a live target
        // even if the periodic lookup times out.
        if self.original != self.resolved && ((missing && !self.missing) || now >= self.refresh) {
            self.refresh = now + LINK_REFRESH;
            target = inspect(&self.original).or(target);
        }
        self.missing = missing && target.is_err();
        let (stamp, resolved) = target?;
        let changed = self.resolved != resolved;
        self.resolved = resolved;
        Ok((stamp, changed))
    }
}

fn watch(store: Weak<Store>, id: String, mut path: WatchPath, mut stamp: Stamp) {
    let mut state = State::Ready;
    let mut retry = Retry::default();
    loop {
        thread::sleep(Duration::from_secs(1));
        let Some(store) = store.upgrade() else { return };
        if !store.open.lock().unwrap().contains_key(&id) {
            return;
        }
        let result = (|| -> io::Result<Option<Image>> {
            let (current, changed) = path.poll(&store.files, Instant::now())?;
            if changed {
                retry = Retry::default();
            } else if (state == State::Ready && current == stamp)
                || !retry.due(current, Instant::now())
            {
                return Ok(None);
            }
            let file = store.files.open(&path.resolved, true, true)?;
            load(file, id.clone(), path.original.clone())
                .map(Some)
                .inspect_err(|_| retry.failed(current, Instant::now()))
        })();
        let mut open = store.open.lock().unwrap();
        let Some(item) = open.get_mut(&id) else {
            return;
        };
        let change = match result {
            Ok(None) => continue,
            Ok(Some(image)) => {
                stamp = image.stamp;
                *item = image;
                state = State::Ready;
                retry = Retry::default();
                Change::Updated(item.info.clone())
            }
            Err(e) => {
                let gone = e.kind() == io::ErrorKind::NotFound;
                let next = if gone { State::Gone } else { State::Waiting };
                if gone {
                    retry = Retry::default();
                }
                if next == state {
                    continue;
                }
                state = next;
                if gone {
                    Change::Gone { id: id.clone() }
                } else {
                    Change::Waiting { id: id.clone() }
                }
            }
        };
        drop(open);
        (store.notify)(change);
    }
}

#[derive(Debug, Serialize)]
pub struct RecentImage {
    pub path: PathBuf,
    pub size: u64,
    pub modified: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Recent {
    pub images: Vec<RecentImage>,
    pub incomplete: bool,
}

pub(crate) fn image_name(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp"
            )
        })
}

impl Recent {
    fn insert(&mut self, item: RecentImage, since: u64) {
        if item.modified < since {
            return;
        }
        let pos = self
            .images
            .partition_point(|entry| entry.modified >= item.modified);
        if pos < 30 {
            self.images.insert(pos, item);
            self.images.truncate(30);
        }
    }

    fn walk(
        &mut self,
        files: &LocalFiles,
        root: PathBuf,
        since: u64,
        end: Instant,
    ) -> io::Result<()> {
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            if Instant::now() >= end {
                self.incomplete = true;
                break;
            }
            let Ok(_guard) = files.open(&dir, false, false) else {
                self.incomplete = true;
                continue;
            };
            let Ok(entries) = fs::read_dir(&dir) else {
                self.incomplete = true;
                continue;
            };
            for entry in entries {
                if Instant::now() >= end {
                    self.incomplete = true;
                    break;
                }
                let Ok(entry) = entry else {
                    self.incomplete = true;
                    continue;
                };
                let Ok(meta) = entry.metadata() else {
                    self.incomplete = true;
                    continue;
                };
                if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                    continue;
                }
                let path = entry.path();
                if meta.is_dir() {
                    if !matches!(
                        entry
                            .file_name()
                            .to_string_lossy()
                            .to_ascii_lowercase()
                            .as_str(),
                        ".git" | "node_modules" | "target" | ".venv"
                    ) {
                        stack.push(path);
                    }
                } else if meta.is_file() && image_name(&path) {
                    self.insert(
                        RecentImage {
                            path,
                            size: meta.len(),
                            modified: millis(meta.modified()?),
                        },
                        since,
                    );
                }
            }
        }
        Ok(())
    }

    fn find(&mut self, distro: &str, dir: &str, since: u64, end: Instant) -> io::Result<()> {
        let mut command = git::wsl(distro, "/", end.saturating_duration_since(Instant::now()));
        command.args([
            "env",
            "LC_ALL=C",
            "stdbuf",
            "-o0",
            "find",
            "-P",
            dir,
            "-xdev",
            "(",
            "-name",
            ".git",
            "-o",
            "-name",
            "node_modules",
            "-o",
            "-name",
            "target",
            "-o",
            "-name",
            ".venv",
            ")",
            "-prune",
            "-o",
            "-type",
            "f",
            "-mmin",
            "-1440",
            "(",
            "-iname",
            "*.png",
            "-o",
            "-iname",
            "*.jpg",
            "-o",
            "-iname",
            "*.jpeg",
            "-o",
            "-iname",
            "*.webp",
            "-o",
            "-iname",
            "*.gif",
            ")",
            "-printf",
            r"%T@ %s %P\0",
        ]);
        let output = git::run(&mut command, end)?;
        self.incomplete = output.timed_out || output.incomplete || !output.status.success();
        for record in output.stdout.split_inclusive(|b| *b == 0) {
            let Some(bytes) = record.strip_suffix(&[0]) else {
                break;
            };
            let Ok(text) = std::str::from_utf8(bytes) else {
                self.incomplete = true;
                continue;
            };
            let mut parts = text.splitn(3, ' ');
            if let (Some(time), Some(length), Some(name)) =
                (parts.next(), parts.next(), parts.next())
                && let (Ok(seconds), Ok(size)) = (time.parse::<f64>(), length.parse())
                && !name.chars().any(char::is_control)
            {
                self.insert(
                    RecentImage {
                        path: format!("{}/{}", dir.trim_end_matches('/'), name).into(),
                        size,
                        modified: (seconds * 1000.0) as u64,
                    },
                    since,
                );
            }
        }
        Ok(())
    }
}

pub fn recent(
    files: &LocalFiles,
    environment: &Environment,
    directory: &str,
) -> io::Result<Recent> {
    recent_since(files, environment, directory, Instant::now())
}

pub(crate) fn recent_since(
    files: &LocalFiles,
    environment: &Environment,
    directory: &str,
    start: Instant,
) -> io::Result<Recent> {
    let end = start + SEARCH_TIME;
    if Instant::now() >= end {
        return Ok(Recent {
            images: vec![],
            incomplete: true,
        });
    }
    let since = millis(SystemTime::now()).saturating_sub(DAY);
    let mut result = Recent::default();
    match environment {
        Environment::Windows => {
            let root = files.normalize(directory)?;
            if !matches!(root.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
            {
                return Err(io::Error::other(Text::WindowsDrive.get()));
            }
            let (_, root) = files.checked_open(&root, false, true)?;
            result.walk(files, root, since, end)?;
        }
        Environment::Wsl(distro) => match files.realpath(distro, directory, end) {
            Ok(root) => result.find(distro, &root, since, end)?,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => result.incomplete = true,
            Err(e) => return Err(e),
        },
    }
    Ok(result)
}

#[cfg(test)]
mod test_data {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/strings.rs"
    ));
}

#[cfg(test)]
static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/unit-images.json"
)));

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command};
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    #[test]
    fn system_viewer_requires_a_live_preview_and_a_safe_extension() {
        let temp = tempfile::tempdir_in("target").unwrap();
        let base = std::env::current_dir().unwrap().join(temp.path());
        let files = LocalFiles {
            local_drive: |letter| letter == 'C',
            ..LocalFiles::new(vec![])
        };
        let images = Images::new(files.clone(), |_| {});
        for name in [STRINGS.get("image_name"), STRINGS.get("command_name")] {
            let path = base.join(name);
            image::DynamicImage::new_rgb8(1, 1)
                .save_with_format(&path, ImageFormat::Png)
                .unwrap();
            assert_eq!(
                external_path(&files, &path).is_ok(),
                name == STRINGS.get("image_name")
            );
            let image = images.open(&path).unwrap();
            assert_eq!(
                images.viewer_path(&image.id).is_ok(),
                name == STRINGS.get("image_name")
            );
            fs::write(&path, []).unwrap();
            assert!(external_path(&files, &path).is_err());
            assert!(images.viewer_path(&image.id).is_err());
            images.clear();
            assert!(images.viewer_path(&image.id).is_err());
            assert_eq!(images.response(&image.id).status(), 404);
        }
    }

    #[test]
    fn polls_the_resolved_file_and_refreshes_a_junction() {
        let temp = tempfile::tempdir_in("target").unwrap();
        let base = std::env::current_dir().unwrap().join(temp.path());
        let files = LocalFiles {
            local_drive: |letter| letter == 'C',
            ..LocalFiles::new(vec![])
        };
        let link = |dir: &str| {
            let output = Command::new("cmd.exe")
                .creation_flags(CREATE_NO_WINDOW.0)
                .args(["/d", "/c", "mklink", "/j", "latest"])
                .arg(base.join(dir))
                .current_dir(&base)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        // A junction change must be noticed even if both paths name the same file.
        fs::create_dir(base.join("first")).unwrap();
        fs::create_dir(base.join("second")).unwrap();
        fs::write(base.join("first/a.png"), b"image").unwrap();
        fs::hard_link(base.join("first/a.png"), base.join("second/a.png")).unwrap();
        link("first");
        let original = base.join("latest").join("a.png");
        let (_, resolved) = files.checked_open(&original, true, true).unwrap();
        let now = Instant::now();
        let mut path = WatchPath {
            original,
            resolved,
            refresh: now + LINK_REFRESH,
            missing: false,
        };
        fs::remove_dir(base.join("latest")).unwrap();
        link("second");
        let (before, changed) = path.poll(&files, now + Duration::from_secs(1)).unwrap();
        assert!(!changed);
        let now = now + LINK_REFRESH;
        let (after, changed) = path.poll(&files, now).unwrap();
        assert!(changed && before == after);
        assert_eq!(path.resolved, base.join("second/a.png"));

        fs::write(base.join("new"), b"replacement").unwrap();
        fs::rename(base.join("new"), &path.original).unwrap();
        let (replaced, changed) = path.poll(&files, now + Duration::from_secs(1)).unwrap();
        assert!(!changed && replaced != after);
    }

    #[test]
    fn failed_refresh_keeps_the_target_until_it_disappears() {
        let temp = tempfile::tempdir_in("target").unwrap();
        let base = std::env::current_dir().unwrap().join(temp.path());
        let files = LocalFiles {
            local_drive: |letter| letter == 'C',
            ..LocalFiles::new(vec![])
        };
        let now = Instant::now();
        let mut path = WatchPath {
            original: base.join("latest.png"),
            resolved: base.join("old.png"),
            refresh: now,
            missing: false,
        };
        fs::write(&path.resolved, b"old").unwrap();
        assert!(!path.poll(&files, now).unwrap().1);
        fs::write(&path.original, b"new").unwrap();
        assert!(!path.poll(&files, now + Duration::from_secs(1)).unwrap().1);
        fs::remove_file(&path.resolved).unwrap();
        assert!(path.poll(&files, now + Duration::from_secs(2)).unwrap().1);
        assert_eq!(path.resolved, path.original);
    }

    #[test]
    fn missing_target_refreshes_once_then_waits_for_the_interval() {
        let temp = tempfile::tempdir_in("target").unwrap();
        let base = std::env::current_dir().unwrap().join(temp.path());
        let files = LocalFiles {
            local_drive: |letter| letter == 'C',
            ..LocalFiles::new(vec![])
        };
        let now = Instant::now();
        let mut path = WatchPath {
            original: base.join("latest.png"),
            resolved: base.join("old.png"),
            refresh: now + LINK_REFRESH,
            missing: false,
        };
        let gone = now + Duration::from_secs(1);
        assert!(path.poll(&files, gone).is_err());
        assert_eq!(path.refresh, gone + LINK_REFRESH);
        fs::write(&path.original, b"new").unwrap();
        assert!(path.poll(&files, gone + Duration::from_secs(1)).is_err());
        assert!(path.poll(&files, now + LINK_REFRESH).is_err());
        assert!(path.poll(&files, gone + LINK_REFRESH).unwrap().1);
        assert_eq!(path.resolved, path.original);
    }

    #[test]
    fn failed_stamp_has_finite_backoff_and_changes_retry_immediately() {
        let mut retry = Retry::default();
        let stamp = Stamp {
            time: UNIX_EPOCH,
            size: 3,
            identity: None,
        };
        let mut now = Instant::now();
        for delay in [1, 2, 4, 8] {
            assert!(retry.due(stamp, now));
            retry.failed(stamp, now);
            now += Duration::from_secs(delay);
            assert!(!retry.due(stamp, now - Duration::from_millis(1)));
        }
        retry.failed(stamp, now);
        assert!(!retry.due(stamp, now + Duration::from_secs(3600)));
        let changed = Stamp { size: 4, ..stamp };
        assert!(retry.due(changed, now));
        retry.failed(changed, now);
        assert!(retry.due(changed, now + Duration::from_secs(1)));
    }
}
