//! One file for the call ledger and the recall feedback events is refused
//! (#380), before anything is opened.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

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
/// link in any place, a hard link.
///
/// The files need not exist yet. Then nothing tells whether the file system
/// takes `calls.jsonl` and `CALLS.jsonl` for one name, as macOS does by
/// default, so two paths that differ only in letter case or in Unicode form
/// are refused on every file system. Two files that both exist are compared by
/// what they are, and may have such names where the file system keeps them
/// apart.
pub fn check_log_files(ledger: Option<&Path>, feedback: Option<&Path>) -> Result<(), LamboError> {
    let (Some(ledger), Some(feedback)) = (ledger, feedback) else {
        return Ok(());
    };
    let clash = match overlap(ledger, feedback) {
        Overlap::None => return Ok(()),
        Overlap::OneFile => "name one file",
        Overlap::OneByCase => {
            "could be one file on this file system: neither exists yet, and the paths differ only \
             in letter case or Unicode form"
        }
    };
    Err(LamboError::Config(format!(
        "--ledger {} and --feedback {} {clash}. The call ledger holds query and memory text, and \
         the recall feedback file must hold none, so each needs a file of its own. Give one of \
         them another path.",
        ledger.display(),
        feedback.display()
    )))
}

/// Whether a write to one path and a write to another land in one file.
enum Overlap {
    None,
    OneFile,
    /// They do where the file system ignores letter case and Unicode form.
    OneByCase,
}

fn overlap(a: &Path, b: &Path) -> Overlap {
    let (a, b) = (landing(a), landing(b));
    if a == b {
        return Overlap::OneFile;
    }
    match (identity(&a), identity(&b)) {
        // A hard link, or one file under two names in any other way.
        (Some(a), Some(b)) if a == b => Overlap::OneFile,
        (None, None) => {
            let ((above_a, new_a), (above_b, new_b)) = (to_create(&a), to_create(&b));
            if above_a != above_b {
                Overlap::None
            } else if new_a == new_b {
                // One directory under two names: a mount, another case.
                Overlap::OneFile
            } else if new_a
                .iter()
                .map(|n| folded(n))
                .eq(new_b.iter().map(|n| folded(n)))
            {
                Overlap::OneByCase
            } else {
                Overlap::None
            }
        }
        _ => Overlap::None,
    }
}

/// The part of `path` that is not there yet, and what the last directory above
/// it is.
fn to_create(path: &Path) -> (Option<Identity>, &Path) {
    let above = path.ancestors().find_map(|dir| Some((dir, identity(dir)?)));
    match above {
        Some((dir, id)) => (Some(id), path.strip_prefix(dir).unwrap_or(path)),
        None => (None, path),
    }
}

/// `name` without the differences that a file system which ignores letter case
/// and Unicode form does not see. Down, up and down again, because a letter can
/// have two small forms or two capital ones (`ß`, `ẞ` and `SS`, or `σ` and
/// `ς`). A name that is not Unicode is itself.
fn folded(name: &OsStr) -> Result<String, &OsStr> {
    let name = name.to_str().ok_or(name)?;
    Ok(name
        .nfd()
        .flat_map(char::to_lowercase)
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .nfd()
        .collect())
}

/// What tells one existing file from another.
#[cfg(unix)]
type Identity = (u64, u64);
#[cfg(not(unix))]
type Identity = PathBuf;

/// `(device, inode)` of what exists at `path`.
#[cfg(unix)]
fn identity(path: &Path) -> Option<Identity> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

/// The one spelling the platform gives what exists at `path`.
#[cfg(not(unix))]
fn identity(path: &Path) -> Option<Identity> {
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

    /// Two names that a file system can take for one, for files that do not
    /// exist yet: letter case, a composed and a decomposed letter, and a
    /// directory that is not there either. The refusal does not claim more than
    /// that they could be one file.
    #[test]
    fn names_that_differ_only_in_case_or_unicode_form_are_refused() {
        let dir = scratch("case");
        for (ledger, feedback) in [
            ("calls.jsonl", "CALLS.jsonl"),
            ("calls.jsonl", "Calls.JSONL"),
            ("caf\u{e9}.jsonl", "cafe\u{301}.jsonl"),
            ("caf\u{e9}.jsonl", "CAFE\u{301}.jsonl"),
            ("stra\u{df}e", "STRASSE"),
            ("stra\u{1e9e}e", "stra\u{df}e"),
            ("\u{3c3}\u{3c2}", "\u{3a3}\u{3a3}"),
            ("later/calls.jsonl", "LATER/calls.jsonl"),
            ("later/calls.jsonl", "later/CALLS.jsonl"),
        ] {
            let (ledger, feedback) = (dir.join(ledger), dir.join(feedback));
            let err = check_log_files(Some(&ledger), Some(&feedback))
                .expect_err(&format!("{} {}", ledger.display(), feedback.display()))
                .to_string();
            assert!(
                err.contains("could be one file on this file system"),
                "{err}"
            );
            assert!(!err.contains("name one file"), "{err}");
        }
        for (ledger, feedback) in [
            ("calls.jsonl", "call.jsonl"),
            ("cafe.jsonl", "caf\u{e9}.jsonl"),
            ("a/calls.jsonl", "b/CALLS.jsonl"),
            ("calls.jsonl", "later/CALLS.jsonl"),
        ] {
            assert!(
                !refused(&dir.join(ledger), &dir.join(feedback)),
                "{ledger} {feedback}"
            );
        }
    }

    /// Once there is a file, what it is decides. On a file system that keeps
    /// the two names apart, two files that exist are allowed, and so is a new
    /// one beside one that exists. On one that does not, both names are that
    /// file.
    #[test]
    fn a_file_that_exists_is_compared_by_what_it_is() {
        let dir = scratch("case-exists");
        let (lower, upper) = (dir.join("calls.jsonl"), dir.join("CALLS.jsonl"));
        std::fs::write(&lower, b"").unwrap();
        let one = upper.exists();
        assert_eq!(refused(&lower, &upper), one);
        assert_eq!(refused(&upper, &lower), one);
        std::fs::write(&upper, b"").unwrap();
        assert_eq!(refused(&lower, &upper), one);
        if one {
            let err = check_log_files(Some(&lower), Some(&upper)).expect_err("one file");
            assert!(err.to_string().contains("name one file"), "{err}");
        }
    }

    /// Names that are not Unicode have no other case: only the same bytes are
    /// one name.
    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_unicode_is_compared_as_it_is() {
        use std::os::unix::ffi::OsStrExt;
        let dir = scratch("bytes");
        let name = |bytes: &[u8]| dir.join(OsStr::from_bytes(bytes));
        assert!(refused(&name(b"\xff"), &name(b"\xff")));
        assert!(!refused(&name(b"\xff"), &name(b"\xfe")));
        assert!(!refused(&name(b"\xff"), &name("\u{fffd}".as_bytes())));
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
