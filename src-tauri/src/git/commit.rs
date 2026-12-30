use super::{Environment, Service, object_store::Reader, patch};
use serde::Serialize;
use std::time::Instant;

const MAX_MESSAGE: usize = 64 * 1024;

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CommitReport {
    Commit(Box<Commit>),
    Invalid,
    NoRepository,
    Untrusted,
    Unknown,
    Ambiguous,
    NotCommit,
    Unavailable,
    Unsupported,
    Timeout,
    TooLarge,
    Failed,
}

#[derive(Debug, Serialize)]
pub struct Commit {
    pub root: String,
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub message: String,
    pub files: Vec<CommitFile>,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct CommitFile {
    /// Lossless identity within this preview only. No file operations use it.
    pub key: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub state: char,
    pub binary: bool,
    pub patch: String,
    pub truncated: bool,
}

pub(crate) fn valid_token(token: &str) -> bool {
    (4..=64).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_hexdigit())
}

fn full_id(id: &str, width: usize) -> bool {
    id.len() == width && id.bytes().all(|b| b.is_ascii_hexdigit())
}

// --disambiguate searches all object types, including blobs and tags. Neither
// the terminal's token nor the name of a ref ever serves as a revision.
fn resolve<'a>(out: &'a [u8], token: &str, width: usize) -> Result<&'a str, CommitReport> {
    let mut lines = std::str::from_utf8(out)
        .map_err(|_| CommitReport::Failed)?
        .lines();
    match (lines.next(), width) {
        (Some("sha1"), 40) | (Some("sha256"), 64) => {}
        _ => return Err(CommitReport::Unsupported),
    }
    let id = lines.next().ok_or(CommitReport::Unknown)?;
    if !full_id(id, width) || !id.starts_with(token) {
        return Err(CommitReport::Failed);
    }
    if lines.next().is_some() {
        return Err(CommitReport::Ambiguous);
    }
    Ok(id)
}

fn metadata(root: &str, id: &str, data: &[u8]) -> Result<Commit, CommitReport> {
    let mut fields = data.splitn(5, |&b| b == 0);
    let mut next = || fields.next().ok_or(CommitReport::Failed);
    if next()? != id.as_bytes() {
        return Err(CommitReport::Failed);
    }
    let parents: Vec<_> = std::str::from_utf8(next()?)
        .map_err(|_| CommitReport::Failed)?
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect();
    if parents.iter().any(|p| !full_id(p, id.len())) {
        return Err(CommitReport::Failed);
    }
    let author = String::from_utf8_lossy(next()?).into_owned();
    let date = String::from_utf8_lossy(next()?).into_owned();
    let message = next()?;
    if author.len() > MAX_MESSAGE || date.len() > 64 || parents.len() > 1024 {
        return Err(CommitReport::TooLarge);
    }
    Ok(Commit {
        root: root.into(),
        id: id.into(),
        parents,
        author,
        date,
        message: String::from_utf8_lossy(&message[..message.len().min(MAX_MESSAGE)]).into_owned(),
        files: Vec::new(),
        truncated: message.len() > MAX_MESSAGE,
    })
}

fn resolve_id(reader: &mut Reader<'_>, token: &str) -> Result<String, CommitReport> {
    let width = reader.configure()?;
    if token.len() > width {
        return Err(CommitReport::Invalid);
    }
    let token = token.to_ascii_lowercase();
    let names = reader.git(&[
        "rev-parse",
        "--show-object-format",
        &format!("--disambiguate={token}"),
    ])?;
    let id = resolve(&names, &token, width)?;
    match reader.git(&["cat-file", "-t", id])?.as_slice() {
        b"commit\n" => (),
        b"blob\n" | b"tree\n" | b"tag\n" => return Err(CommitReport::NotCommit),
        _ => return Err(CommitReport::Failed),
    }
    reader.trusted()?;
    Ok(id.to_owned())
}

fn inspect(mut reader: Reader<'_>, token: &str) -> Result<Commit, CommitReport> {
    let id = resolve_id(&mut reader, token)?;
    let id = id.as_str();
    let bytes = reader.git(&[
        "show",
        "--no-patch",
        "--no-show-signature",
        "--no-notes",
        "--no-color",
        "--format=format:%H%x00%P%x00%an <%ae>%x00%aI%x00%B",
        id,
        "--",
    ])?;
    let mut commit = metadata(&reader.root, id, &bytes)?;
    // Two explicit endpoints also work for a merge. A one-commit diff is
    // reserved for a real root, never a shallow boundary with a missing parent.
    let mut args = vec![
        "diff-tree",
        "--root",
        "-r",
        "--no-commit-id",
        "--no-abbrev",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=dirty",
        "--submodule=short",
        "--no-color",
        "-M",
        "-l500",
        "--raw",
        "-z",
        "--numstat",
        "-p",
    ];
    if let Some(first) = commit.parents.first() {
        args.push(first);
    }
    args.extend([id, "--"]);
    let diff = reader.git(&args)?;
    let (files, truncated) = patch::parse(&diff)?;
    commit.files = files;
    commit.truncated |= truncated;
    reader.trusted()?;
    Ok(commit)
}

impl Service {
    /// An external viewer needs only the verified ID, even if a parent or
    /// blob needed to build a full preview isn't available locally.
    pub fn commit_id(
        &self,
        env: &Environment,
        directory: &str,
        hostname: Option<&str>,
        known_root: Option<&str>,
        token: &str,
        deadline: Instant,
    ) -> Result<String, CommitReport> {
        if !valid_token(token) {
            return Err(CommitReport::Invalid);
        }
        let mut reader = Reader::open(self, env, directory, hostname, known_root, deadline)?;
        resolve_id(&mut reader, token)
    }

    /// Inspect a commit only in the worktree that encloses this reported directory.
    /// A cached root may veto the lookup but cannot redirect it.
    pub fn commit(
        &self,
        env: &Environment,
        directory: &str,
        hostname: Option<&str>,
        known_root: Option<&str>,
        token: &str,
        deadline: Instant,
    ) -> CommitReport {
        if !valid_token(token) {
            return CommitReport::Invalid;
        }
        match Reader::open(self, env, directory, hostname, known_root, deadline)
            .and_then(|reader| inspect(reader, token))
        {
            Ok(commit) => CommitReport::Commit(Box::new(commit)),
            Err(report) => report,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_the_entire_token_and_check_the_reported_object_format() {
        for token in ["ace", "aeca ", "-abc", "dead^", "abcd\n", "\0ffff", "feedg"] {
            assert!(!valid_token(token));
        }
        for n in [4, 40, 41, 64] {
            assert!(valid_token(&"a".repeat(n)));
        }
        assert!(!valid_token(&"a".repeat(65)));
        for (format, width) in [("sha1", 40), ("sha256", 64)] {
            let id = "a".repeat(width);
            let one = format!("{format}\n{id}\n");
            assert_eq!(resolve(one.as_bytes(), "aaaa", width).unwrap(), id);
            assert_eq!(resolve(one.as_bytes(), &id, width).unwrap(), id);
            assert!(resolve(one.as_bytes(), "bbbb", width).is_err());
            assert!(resolve(one.as_bytes(), "aaaa", 104 - width).is_err());
            let more = format!("{one}{}b\n", &id[..width - 1]);
            assert!(matches!(
                resolve(more.as_bytes(), "aaaa", width),
                Err(CommitReport::Ambiguous)
            ));
        }
    }
}
