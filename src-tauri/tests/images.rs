#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!("fixtures/images.json"));

use image::{DynamicImage, ImageFormat};
use std::{
    fs::{self, File},
    io::Cursor,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};
use tavluk_lib::{
    images::{Change, Images, recent},
    paths::{Environment, LocalFiles},
};

fn files() -> LocalFiles {
    LocalFiles {
        local_drive: |letter| letter == 'C',
        ..LocalFiles::new(vec![])
    }
}

fn temp() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir_in("target").unwrap();
    let path = std::env::current_dir().unwrap().join(dir.path());
    (dir, path)
}

fn sample(format: ImageFormat, width: u32) -> Vec<u8> {
    let mut encoded = Cursor::new(vec![]);
    DynamicImage::new_rgb8(width, 3)
        .write_to(&mut encoded, format)
        .unwrap();
    encoded.into_inner()
}

#[test]
fn original_bytes_and_headers_by_content() {
    let (_dir, base) = temp();
    let path = base.join(STRINGS.get("unsupported_unicode_file"));
    let store = Images::new(files(), |_| {});
    for (format, mime) in [
        (ImageFormat::Png, "image/png"),
        (ImageFormat::Jpeg, "image/jpeg"),
        (ImageFormat::WebP, "image/webp"),
        (ImageFormat::Gif, "image/gif"),
    ] {
        let bytes = sample(format, 4);
        fs::write(&path, &bytes).unwrap();
        let info = store.open(&path).unwrap();
        assert_eq!(
            (info.width, info.height, info.size),
            (4, 3, bytes.len() as u64)
        );
        let response = store.response(&info.id);
        assert_eq!(response.body(), &bytes);
        assert_eq!(response.headers()["content-type"], mime);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        store.close(&info.id);
        assert_eq!(store.response(&info.id).status(), 404);
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(store.open(&path).is_err());
    }
}

#[test]
fn trailing_data_needs_a_settled_decodable_image() {
    let (_dir, base) = temp();
    let path = base.join("image");
    let store = Images::new(files(), |_| {});
    for format in [ImageFormat::Png, ImageFormat::Jpeg] {
        let mut bytes = sample(format, 4);
        bytes.extend_from_slice(b"extra");
        fs::write(&path, &bytes).unwrap();
        assert!(store.open(&path).is_err());
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3))
            .unwrap();
        let info = store.open(&path).unwrap();
        assert_eq!(store.response(&info.id).body(), &bytes);
        store.close(&info.id);
    }
}

#[test]
fn settled_jpeg_with_a_scan_marker_in_a_motion_photo_trailer() {
    let (_dir, base) = temp();
    let path = base.join("motion.jpg");
    let store = Images::new(files(), |_| {});
    let mut bytes = sample(ImageFormat::Jpeg, 4);
    bytes.resize(bytes.len() + 1024 * 1024, 0);
    bytes.extend_from_slice(b"\xff\xda\x00\x01");
    fs::write(&path, &bytes).unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3))
        .unwrap();
    let info = store.open(&path).unwrap();
    assert_eq!(store.response(&info.id).body(), &bytes);
    store.close(&info.id);
}

#[test]
fn settled_jpeg_needs_an_end_marker_after_the_main_scan() {
    let (_dir, base) = temp();
    let path = base.join("image.jpg");
    let store = Images::new(files(), |_| {});
    let pixels = image::RgbImage::from_fn(256, 256, |x, y| {
        image::Rgb([(x * y) as u8, x as u8, y as u8])
    });
    let mut encoded = Cursor::new(vec![]);
    pixels.write_to(&mut encoded, ImageFormat::Jpeg).unwrap();
    let mut jpeg = encoded.into_inner();
    let thumbnail = sample(ImageFormat::Jpeg, 4);
    let mut app = b"\xff\xe2".to_vec();
    app.extend_from_slice(&((thumbnail.len() + 2) as u16).to_be_bytes());
    app.extend_from_slice(&thumbnail);
    for segment in [vec![], app] {
        jpeg.splice(2..2, segment);
        let half = &jpeg[..jpeg.len() / 2];
        assert!(half.windows(2).any(|pair| pair == b"\xff\xda"));
        fs::write(&path, half).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3))
            .unwrap();
        assert!(store.open(&path).is_err());
    }
}

#[test]
fn watcher_retries_trailing_data_without_a_stamp_change() {
    let (_dir, base) = temp();
    let path = base.join("image.png");
    let (tx, rx) = mpsc::channel();
    let store = Images::new(files(), move |event| {
        let _ = tx.send(event);
    });
    fs::write(&path, sample(ImageFormat::Png, 2)).unwrap();
    let id = store.open(&path).unwrap().id;
    let mut bytes = sample(ImageFormat::Png, 4);
    bytes.push(0);
    fs::write(&path, &bytes).unwrap();
    let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(next(), Change::Waiting { .. }));
    assert!(matches!(next(), Change::Updated(info) if info.width == 4));
    assert_eq!(store.response(&id).body(), &bytes);
}

#[test]
fn many_frames_on_a_large_canvas_have_a_time_limit() {
    let (_dir, base) = temp();
    let path = base.join("frames.gif");
    let mut bytes = vec![];
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for _ in 0..4096 {
            encoder
                .encode_frame(image::Frame::new(image::RgbaImage::new(1, 1)))
                .unwrap();
        }
    }
    bytes[6..10].copy_from_slice(&[0, 8, 0, 8]);
    fs::write(&path, bytes).unwrap();
    let store = Images::new(files(), |_| {});
    let start = Instant::now();
    assert_eq!(store.open(&path).unwrap().width, 2048);
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn an_incomplete_second_frame_is_not_a_valid_preview() {
    let (_dir, base) = temp();
    let path = base.join("frames.gif");
    let store = Images::new(files(), |_| {});
    let mut bytes = vec![];
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for color in [0, 255] {
            encoder
                .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                    8,
                    8,
                    image::Rgba([color, 0, 0, 255]),
                )))
                .unwrap();
        }
    }
    fs::write(&path, &bytes).unwrap();
    let id = store.open(&path).unwrap().id;
    assert_eq!(store.response(&id).body(), &bytes);
    store.close(&id);
    bytes.truncate(bytes.len() - 6);
    bytes.push(b';');
    fs::write(&path, bytes).unwrap();
    assert!(store.open(&path).is_err());
}

#[test]
fn a_replacement_with_the_same_size_and_modification_time_is_reloaded() {
    let (_dir, base) = temp();
    let path = base.join("picture.png");
    let replacement = base.join("new.png");
    let (tx, rx) = mpsc::channel();
    let store = Images::new(files(), move |event| {
        let _ = tx.send(event);
    });
    let mut first = sample(ImageFormat::Png, 2);
    let mut second = sample(ImageFormat::Png, 8);
    let size = first.len().max(second.len());
    first.resize(size, 0);
    second.resize(size, 0);
    fs::write(&path, first).unwrap();
    let modified = SystemTime::now() - Duration::from_secs(60);
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let id = store.open(&path).unwrap().id;
    fs::write(&replacement, &second).unwrap();
    File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    fs::rename(replacement, path).unwrap();
    let change = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(change, Change::Updated(info) if info.width == 8));
    assert_eq!(store.response(&id).body(), &second);
    store.close(&id);
}

#[test]
fn changed_partial_gone_and_recreated() {
    let (_dir, base) = temp();
    let path = base.join(STRINGS.get("unicode_png_name"));
    let (tx, rx) = mpsc::channel();
    let store = Images::new(files(), move |event| {
        let _ = tx.send(event);
    });
    let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let first = sample(ImageFormat::Png, 2);
    fs::write(&path, &first).unwrap();
    let id = store.open(&path).unwrap().id;
    let second = sample(ImageFormat::Png, 8);
    fs::write(&path, &second[..second.len() / 2]).unwrap();
    assert!(matches!(next(), Change::Waiting { .. }));
    assert_eq!(store.response(&id).body(), &first);
    fs::write(&path, &second).unwrap();
    assert!(matches!(next(),Change::Updated(info) if info.width == 8 && info.id == id));
    assert_eq!(store.response(&id).body(), &second);
    fs::remove_file(&path).unwrap();
    assert!(matches!(next(), Change::Gone { .. }));
    assert_eq!(store.response(&id).body(), &second);
    fs::write(&path, &first).unwrap();
    assert!(matches!(next(),Change::Updated(info) if info.width == 2));
    store.close(&id);
    assert_eq!(store.response(&id).status(), 404);
}

#[test]
fn wrong_format_corruption_and_resource_limits() {
    let (_dir, base) = temp();
    let path = base.join("test.png");
    let store = Images::new(files(), |_| {});
    fs::write(&path, STRINGS.get("invalid_image_contents").as_bytes()).unwrap();
    assert!(store.open(&path).is_err());
    let mut damaged = sample(ImageFormat::Png, 4);
    let data = damaged.windows(4).position(|w| w == b"IDAT").unwrap();
    damaged[data + 4] ^= 0xff;
    fs::write(&path, damaged).unwrap();
    assert!(store.open(&path).is_err());
    let mut gif = sample(ImageFormat::Gif, 4);
    gif[6..10].fill(255);
    fs::write(&path, gif).unwrap();
    assert!(
        store
            .open(&path)
            .unwrap_err()
            .to_string()
            .contains(STRINGS.get("pixel_limit_fragment"))
    );
    File::create(&path)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    assert!(
        store
            .open(&path)
            .unwrap_err()
            .to_string()
            .contains("64 MiB")
    );
}

#[test]
fn recent_files_are_limited_sorted_and_pruned() {
    let (_dir, base) = temp();
    let now = SystemTime::now();
    for name in [".git", "node_modules", "target", ".venv"] {
        fs::create_dir(base.join(name)).unwrap();
        fs::write(base.join(name).join("skip.webp"), []).unwrap();
    }
    let sub = base.join(STRINGS.get("unicode_image_directory"));
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("skip.txt"), []).unwrap();
    let old = File::create(sub.join("old.png")).unwrap();
    old.set_modified(now - Duration::from_secs(90_000)).unwrap();
    assert!(
        recent(&files(), &Environment::Windows, base.to_str().unwrap())
            .unwrap()
            .images
            .is_empty()
    );
    for n in 1..=35 {
        let file = File::create(sub.join(format!(
            include_str!("fixtures/images/result_image_name.txt"),
            n = n
        )))
        .unwrap();
        file.set_modified(now - Duration::from_secs(n)).unwrap();
    }
    let result = recent(&files(), &Environment::Windows, base.to_str().unwrap()).unwrap();
    assert!(!result.incomplete);
    assert_eq!(result.images.len(), 30);
    assert_eq!(
        result.images[0].path,
        sub.join(STRINGS.get("first_result_image_name"))
    );
    assert_eq!(
        result.images[29].path,
        sub.join(STRINGS.get("last_result_image_name"))
    );
}
