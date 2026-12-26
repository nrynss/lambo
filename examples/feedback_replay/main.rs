//! Replay the event files of recall feedback (#380) and print what they hold.
//!
//! ```text
//! cargo run --example feedback_replay -- <events.jsonl>...
//! ```
//!
//! **An example for an experiment, not part of Lambo.** Nothing in the
//! library or the binary depends on it, so nothing it computes can reach a
//! ranking. It reads the files that `lambo serve --feedback <PATH>` writes,
//! in the order given and each in file order, in one pass, and prints a
//! report to standard output. It writes nothing, opens no store and uses no
//! network. Do not point it at a `--ledger` file: that one holds query and
//! memory text, and none of its lines is an event (all are skipped).
//!
//! The report gives: the lines read and skipped; the recalls and how many
//! were answered, by intent, by work tag and by whether a hit was shown; the
//! refusals by reason; the effects by intent, by position and by how the
//! picked hit was shown; how well a prediction taken at each recall would
//! have done against the later feedback; the estimate per intent and work
//! context; the picks per memory; and the ids reported as misleading. What
//! counted nothing is not listed.
//!
//! What agents report is not the truth, and the report says so at its end.
//! The rules of the estimate are in `replay.rs`, and the file's format is in
//! `docs/reference/mcp.mdx`, "The event file".
//!
//! Give several files oldest first: a prediction must not see later feedback,
//! and the report says when it may have. The same file twice, or files that
//! overlap, are safe: a line read before is counted once and not used again.

pub mod replay;

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind, Write};
use std::process::ExitCode;

const USAGE: &str = "usage: cargo run --example feedback_replay -- <events.jsonl>...

Reads the event files of `lambo serve --feedback <PATH>` in the order given
and prints a report. It writes nothing. Give several files oldest first.";

fn read(path: &OsString, replay: &mut replay::Replay) -> io::Result<()> {
    for line in BufReader::new(File::open(path)?).split(b'\n') {
        replay.line(&line?);
    }
    Ok(())
}

/// The whole program but its streams. Returns the exit status.
pub fn run(args: &[OsString], out: &mut impl Write, err: &mut impl Write) -> u8 {
    let mut fail = |status: u8, why: String| {
        let _ = writeln!(err, "{why}");
        status
    };
    if args.is_empty() {
        return fail(2, USAGE.to_string());
    }
    let written = if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        writeln!(out, "{USAGE}")
    } else {
        let mut replay = replay::Replay::default();
        for path in args {
            if let Err(why) = read(path, &mut replay) {
                return fail(1, format!("feedback_replay: cannot read {path:?}: {why}"));
            }
        }
        write!(out, "files read: {}\n{replay}", args.len())
    };
    match written {
        // A closed pipe is a reader that has seen enough, such as `head`.
        Err(why) if why.kind() != ErrorKind::BrokenPipe => fail(
            1,
            format!("feedback_replay: cannot write the report: {why}"),
        ),
        _ => 0,
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    ExitCode::from(run(&args, &mut io::stdout(), &mut io::stderr()))
}
