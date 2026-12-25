//! One file for the call ledger and the recall feedback events is refused
//! (#380), before anything is opened.

use std::path::{Component, Path, PathBuf};

use crate::types::LamboError;

/// The most symbolic links [`landing`] follows, as many as Linux does.
const MAX_LINKS: usize = 40;

/// Refuse a `--ledger` and a `--feedback` that name one file. The call ledger
/// holds query and memory text, and the feedback file promises to hold none.
///
/// The CLI runs it in `serve_preflight`, before `lambo.toml` is read and any
/// backend is built, and [`serve`](super::serve) runs it again for library
/// callers, before any lease. It opens and creates nothing.
///
/// The two paths are compared by where a write to each would land, so another
/// spelling of one file is found: a relative path, `.` and `..`, a symbolic
/// link in any place, a hard link. The file need not exist yet. Not found are
/// two names for a file that does not exist yet that only the file system
/// takes for one: they differ in case, or in Unicode form.
pub fn check_log_files(ledger: Option<&Path>, feedback: Option<&Path>) -> Result<(), LamboError> {
    let (Some(ledger), Some(feedback)) = (ledger, feedback) else {
        return Ok(());
    };
    if !same_file(ledger, feedback) {
        return Ok(());
    }
    Err(LamboError::Config(format!(
        "--ledger {} and --feedback {} name one file. The call ledger holds query and memory \
         text, and the recall feedback file must hold none, so each needs a file of its own. \
         Give one of them another path.",
        ledger.display(),
        feedback.display()
    )))
}

/// Whether a write to `a` and a write to `b` land in one file.
fn same_file(a: &Path, b: &Path) -> bool {
    let (a, b) = (landing(a), landing(b));
    if a == b {
        return true;
    }
    // A hard link, or a directory under two names (a mount, another case).
    match (identity(&a), identity(&b)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => {
            let dir = |p: &Path| p.parent().and_then(identity);
            a.file_name() == b.file_name() && dir(&a).is_some() && dir(&a) == dir(&b)
        }
        _ => false,
    }
}

/// `(device, inode)` of what exists at `path`.
#[cfg(unix)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

/// The one spelling the platform gives what exists at `path`.
#[cfg(not(unix))]
fn identity(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

/// Where a write to `path` lands: `path` made absolute, with `.`, `..` and
/// every symbolic link resolved, as the system resolves them when the writer
/// opens it. Unlike `canonicalize` it answers for a file that does not exist
/// yet, and for a link to one, which the open would create.
fn landing(path: &Path) -> PathBuf {
    fn walk(path: &Path, links: &mut usize) -> PathBuf {
        let mut at = PathBuf::new();
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    at.pop();
                }
                part => {
                    at.push(part);
                    if *links > 0
                        && let Ok(target) = std::fs::read_link(&at)
                    {
                        *links -= 1;
                        at.pop();
                        at = walk(&at.join(target), links);
                    }
                }
            }
        }
        at
    }
    // Only an empty path, or a process without a working directory, has no
    // absolute spelling; the writer cannot open either.
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    walk(&absolute, &mut { MAX_LINKS })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(ledger: &Path, feedback: &Path) -> bool {
        check_log_files(Some(ledger), Some(feedback)).is_err()
    }

    fn scratch(tag: &str) -> crate::test_util::ScratchDir {
        crate::test_util::ScratchDir::new(&format!("lambo-log-files-{tag}"))
    }

    /// The refusal says which flags, which paths and why, and is a
    /// configuration error like the ledger's own.
    #[test]
    fn one_path_for_both_files_is_refused_and_says_why() {
        let path = Path::new("/var/log/lambo/calls.jsonl");
        let err = check_log_files(Some(path), Some(path)).expect_err("one file");
        assert!(matches!(err, LamboError::Config(_)), "{err:?}");
        let msg = err.to_string();
        for needle in [
            "--ledger /var/log/lambo/calls.jsonl",
            "--feedback /var/log/lambo/calls.jsonl",
            "query and memory text",
            "another path",
        ] {
            assert!(msg.contains(needle), "{needle}: {msg}");
        }
        assert!(check_log_files(Some(path), None).is_ok());
        assert!(check_log_files(None, Some(path)).is_ok());
        assert!(check_log_files(None, None).is_ok());
    }

    /// Other spellings of a file that does not exist yet: `.`, `..`, a path
    /// relative to the working directory, and a directory that does not exist
    /// either. Another name in the same directory is another file.
    #[test]
    fn another_spelling_of_a_file_that_is_not_there_yet_is_refused() {
        let dir = scratch("spelling");
        std::fs::create_dir(dir.join("sub")).unwrap();
        let file = dir.join("calls.jsonl");
        assert!(refused(&file, &dir.join("./calls.jsonl")));
        assert!(refused(&file, &dir.join("sub/../calls.jsonl")));
        assert!(refused(&dir.join("sub/.././sub/x"), &dir.join("sub/x")));
        assert!(refused(
            &dir.join("later/calls.jsonl"),
            &dir.join("later/../later/calls.jsonl")
        ));

        let cwd = std::env::current_dir().unwrap();
        let name = "lambo-log-files-not-there.jsonl";
        assert!(refused(Path::new(name), &cwd.join(name)));
        assert!(refused(&cwd.join(name), &Path::new(".").join(name)));

        assert!(!refused(&file, &dir.join("feedback.jsonl")));
        assert!(!refused(&file, &dir.join("sub/calls.jsonl")));
        assert!(!file.exists(), "the check creates nothing");
    }

    /// A symbolic link to the file, there or not, a chain of them, one in the
    /// middle of the path, `..` behind one, and a hard link.
    #[cfg(unix)]
    #[test]
    fn a_link_to_the_file_is_refused() {
        use std::os::unix::fs::symlink;
        let dir = scratch("links");
        let file = dir.join("calls.jsonl");
        symlink("calls.jsonl", dir.join("relative")).unwrap();
        symlink(&file, dir.join("absolute")).unwrap();
        symlink("absolute", dir.join("chain")).unwrap();
        std::fs::create_dir_all(dir.join("deep/er")).unwrap();
        symlink("deep/er", dir.join("into")).unwrap();
        for exists in [false, true] {
            if exists {
                std::fs::write(&file, b"").unwrap();
                std::fs::hard_link(&file, dir.join("hard")).unwrap();
                assert!(refused(&file, &dir.join("hard")));
            }
            for link in ["relative", "absolute", "chain"] {
                assert!(refused(&file, &dir.join(link)), "{link}, exists: {exists}");
                assert!(refused(&dir.join(link), &file), "{link}, exists: {exists}");
            }
            assert!(refused(
                &dir.join("into/x.jsonl"),
                &dir.join("deep/er/x.jsonl")
            ));
            // `..` goes up from where the link leads, not from where it is.
            assert!(refused(
                &dir.join("into/../x.jsonl"),
                &dir.join("deep/x.jsonl")
            ));
            assert!(!refused(&dir.join("into/../x.jsonl"), &dir.join("x.jsonl")));
        }
    }

    /// Links that lead nowhere end the walk instead of hanging the start.
    #[cfg(unix)]
    #[test]
    fn a_loop_of_links_ends() {
        use std::os::unix::fs::symlink;
        let dir = scratch("loop");
        symlink("b/b", dir.join("a")).unwrap();
        symlink("a/a", dir.join("b")).unwrap();
        assert!(!refused(&dir.join("a"), &dir.join("calls.jsonl")));
        assert!(refused(&dir.join("a"), &dir.join("a")));
    }
}
