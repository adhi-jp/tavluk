use super::{CommitFile, CommitReport, MAX_FILES};
use base64::{Engine, engine::general_purpose::STANDARD};

const FILE_BYTES: usize = 512 * 1024;
const PATCH_BYTES: usize = 2 * 1024 * 1024;

fn record<'a>(bytes: &mut &'a [u8]) -> Result<&'a [u8], CommitReport> {
    let n = bytes
        .iter()
        .position(|&b| b == 0)
        .ok_or(CommitReport::Failed)?;
    let value = &bytes[..n];
    *bytes = &bytes[n + 1..];
    Ok(value)
}

struct Name<'a> {
    state: u8,
    path: &'a [u8],
    from: Option<&'a [u8]>,
}

fn name<'a>(raw: &mut &'a [u8]) -> Result<Name<'a>, CommitReport> {
    let state = record(raw)?
        .rsplit(|&b| b == b' ')
        .next()
        .and_then(|field| field.first())
        .copied()
        .ok_or(CommitReport::Failed)?;
    let from = match state {
        b'R' | b'C' => Some(record(raw)?),
        b'A' | b'D' | b'M' | b'T' => None,
        _ => return Err(CommitReport::Failed),
    };
    let path = record(raw)?;
    if path.is_empty() || from.is_some_and(<[u8]>::is_empty) {
        return Err(CommitReport::Failed);
    }
    Ok(Name { state, path, from })
}

// The -z numstat record starts with two counts (two dashes for binary).
// Renames put a NUL before the pair of names, even when both counts are zero.
fn binary(stats: &mut &[u8], name: &Name<'_>) -> Result<bool, CommitReport> {
    let mut fields = record(stats)?.splitn(3, |&b| b == b'\t');
    let binary = match (fields.next(), fields.next()) {
        (Some(b"-"), Some(b"-")) => true,
        (Some(a), Some(d)) if a.iter().chain(d).all(u8::is_ascii_digit) => false,
        _ => return Err(CommitReport::Failed),
    };
    let mut path = fields.next().ok_or(CommitReport::Failed)?;
    if let Some(from) = name.from {
        if !path.is_empty() || record(stats)? != from {
            return Err(CommitReport::Failed);
        }
        path = record(stats)?;
    }
    if path != name.path {
        return Err(CommitReport::Failed);
    }
    Ok(binary)
}

// In a unified patch every content line starts with a diff indicator. Git
// quotes embedded newlines in its own headers, even for non-UTF-8 names.
fn patches(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut offset = 0;
    let mut starts = bytes
        .split_inclusive(|&b| b == b'\n')
        .filter_map(move |line| {
            let start = offset;
            offset += line.len();
            line.starts_with(b"diff --git ").then_some(start)
        })
        .chain([bytes.len()])
        .peekable();
    std::iter::from_fn(move || {
        let start = starts.next()?;
        Some(&bytes[start..*starts.peek()?])
    })
}

// --raw -z --numstat -p emits three sections in the same order. Use only the
// NUL-delimited names for identity, never the quoted names of a patch header.
pub(super) fn parse(mut bytes: &[u8]) -> Result<(Vec<CommitFile>, bool), CommitReport> {
    if bytes.is_empty() {
        return Ok((vec![], false));
    }
    let mut names = Vec::new();
    let mut truncated = false;
    while bytes.first() == Some(&b':') {
        let entry = name(&mut bytes)?;
        if names.len() < MAX_FILES {
            if entry.path.len() > 32767 || entry.from.is_some_and(|p| p.len() > 32767) {
                return Err(CommitReport::TooLarge);
            }
            names.push(entry);
        } else {
            truncated = true;
        }
    }
    let end = bytes
        .windows(2)
        .position(|w| w == [0, 0])
        .ok_or(CommitReport::Failed)?;
    let mut stats = &bytes[..=end];
    let mut patches = patches(&bytes[end + 2..]);
    let mut remaining = PATCH_BYTES;
    let mut files = Vec::with_capacity(names.len());
    for name in names {
        let binary = binary(&mut stats, &name)?;
        let mut patch = Vec::new();
        let mut cut = false;
        // Git shows a file type change as two patches, deletion then addition.
        for _ in 0..if name.state == b'T' { 2 } else { 1 } {
            let part = patches.next().ok_or(CommitReport::Failed)?;
            let take = part.len().min(remaining).min(FILE_BYTES - patch.len());
            patch.extend_from_slice(&part[..take]);
            cut |= take < part.len();
            remaining -= take;
        }
        let display = |raw: &[u8]| String::from_utf8_lossy(raw).into_owned();
        files.push(CommitFile {
            key: STANDARD.encode(name.path),
            path: display(name.path),
            from: name.from.map(display),
            state: name.state.into(),
            binary,
            patch: display(&patch),
            truncated: cut,
        });
    }
    if !truncated && (!stats.is_empty() || patches.next().is_some()) {
        return Err(CommitReport::Failed);
    }
    Ok((files, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_bytes_survive_display_collisions_and_header_like_content() {
        let data = b":0 0 0 0 R100\0a\tb\n\0\xff\0:0 0 0 0 A\0\xfe\0\
                     0\t0\t\0a\tb\n\0\xff\0-\t-\t\xfe\0\0\
                     diff --git a/a b/b\n+diff --git a/b b/a\ndiff --git a/c b/c\n";
        let (files, cut) = parse(data).unwrap();
        assert!(!cut);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].from.as_deref(), Some("a\tb\n"));
        assert_eq!(files[0].path, files[1].path);
        assert_ne!(files[0].key, files[1].key);
        assert!(files[0].patch.contains("+diff --git"));
        assert!(!files[0].binary && files[1].binary);
        assert!(parse(&data[..data.len() - 20]).is_err());
    }

    #[test]
    fn bound_each_file_the_whole_preview_and_the_number_of_files() {
        let mut raw = String::new();
        let mut stats = String::new();
        let mut patches = String::new();
        for i in 0..=MAX_FILES {
            raw.push_str(&format!(":0 0 0 0 A\0{i}\0"));
            stats.push_str(&format!("1\t0\t{i}\0"));
            patches.push_str(&format!("diff --git a/{i} b/{i}\n+"));
            if i < 5 {
                patches.push_str(&"0".repeat(FILE_BYTES));
            }
            patches.push('\n');
        }
        let (files, cut) = parse(format!("{raw}{stats}\0{patches}").as_bytes()).unwrap();
        assert!(cut);
        assert_eq!(files.len(), MAX_FILES);
        assert_eq!(files[0].patch.len(), FILE_BYTES);
        assert!(files.iter().all(|f| f.truncated));
        assert_eq!(
            files.iter().map(|f| f.patch.len()).sum::<usize>(),
            PATCH_BYTES
        );
    }
}
