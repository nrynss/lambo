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
//! memory text, and none of its lines is an event (they are counted as an
//! unknown kind).
//!
//! The report gives: the lines read and skipped; the recalls and how many
//! were answered, by intent, by work tag and by whether a hit was shown; the
//! refusals by reason; the effects by intent, by position and by how the
//! picked hit was shown; how well a prediction taken at each recall would
//! have done against the later feedback; the estimate per intent and work
//! context; the picks per memory; and the ids reported as misleading.
//!
//! What agents report is not the truth, and the report says so at its end.
//! The rules of the estimate are in `replay.rs`, and the file's format is in
//! `docs/reference/mcp.mdx`, "The event file".
//!
//! Give several files oldest first. The same file twice, or files that
//! overlap, are safe: a recall id met a second time is counted and not used.

mod replay;

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::process::ExitCode;

const USAGE: &str = "usage: cargo run --example feedback_replay -- <events.jsonl>...

Reads the event files of `lambo serve --feedback <PATH>` in the order given
and prints a report. It writes nothing. Give several files oldest first.";

fn read(path: &str, replay: &mut replay::Replay) -> std::io::Result<()> {
    let mut file = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        if file.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        replay.line(&line);
    }
}

fn main() -> ExitCode {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if paths.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut replay = replay::Replay::new();
    for path in &paths {
        if let Err(err) = read(path, &mut replay) {
            eprintln!("feedback_replay: cannot read {path}: {err}");
            return ExitCode::FAILURE;
        }
    }
    println!("files read: {}", paths.len());
    print!("{replay}");
    ExitCode::SUCCESS
}
