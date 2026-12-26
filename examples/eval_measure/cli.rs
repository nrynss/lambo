//! What `eval_measure` is asked to do, and what a run on the blind slice is
//! given before an embedder is built.
//!
//! The evaluation side of the blind slice can be read once, so whatever can
//! refuse a run refuses it here, and `tests/eval_blind_measure.rs` includes
//! this file: which flags go together, which side they choose, that the
//! slice is the frozen one, and that the report has a file to go to.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::blind::{self, BlindSet, Side};

pub const USAGE: &str = "usage: eval_measure [--dir fixtures/eval] [--out run.json] \
    [--cache vectors.jsonl] [--export-only] [--detail items.json] [--allow-fixture]\n\
    \x20      eval_measure --set blind [--dir fixtures/eval/blind] [--out run.json] \
    [--detail items.json]\n\
    \x20      eval_measure --set blind --evaluation --bars calibration.json --out run.json \
    [--dir fixtures/eval/blind]";

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    /// `--set blind`: the blind slice, not v0.
    pub blind: bool,
    /// `--evaluation`: the evaluation side of the blind slice.
    pub evaluation: bool,
    /// `--bars`: the report of a calibration run, for `--evaluation`.
    pub bars: Option<PathBuf>,
    pub dir: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub export_only: bool,
    pub detail: Option<PathBuf>,
    pub allow_fixture: bool,
}

impl Args {
    /// The side of the blind slice that is measured: the calibration side
    /// unless `--evaluation` asks for the other.
    pub fn side(&self) -> Side {
        if self.evaluation {
            Side::Evaluation
        } else {
            Side::Calibration
        }
    }
}

/// The arguments after the program's name. `None` when they ask for help.
pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut a = Args::default();
    let mut it = args.into_iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| USAGE.to_string());
        match flag.as_str() {
            "--set" => match value()?.as_str() {
                "v0" => a.blind = false,
                "blind" => a.blind = true,
                other => return Err(format!("unknown set {other:?}: v0 or blind\n{USAGE}")),
            },
            "--evaluation" => a.evaluation = true,
            "--bars" => a.bars = Some(value()?.into()),
            "--dir" => a.dir = Some(value()?.into()),
            "--out" => a.out = Some(value()?.into()),
            "--cache" => a.cache = Some(value()?.into()),
            "--export-only" => a.export_only = true,
            "--detail" => a.detail = Some(value()?.into()),
            "--allow-fixture" => a.allow_fixture = true,
            "-h" | "--help" => return Ok(None),
            other => return Err(format!("unknown argument {other:?}\n{USAGE}")),
        }
    }
    let refuse = |why: &str| Err(format!("{why}\n{USAGE}"));
    if a.export_only && a.detail.is_some() {
        return refuse("--detail lists pairs and queries, which --export-only skips");
    }
    if !a.blind {
        if a.evaluation || a.bars.is_some() {
            return refuse("--evaluation and --bars belong to --set blind");
        }
        return Ok(Some(a));
    }
    if a.export_only || a.cache.is_some() {
        return refuse("--set blind has no export, and keeps no vector of the slice in a file");
    }
    if a.allow_fixture {
        return refuse(
            "--set blind takes no fixture embedder: recall's keyword scores do not depend on \
             the embedder, so such a run would be a real result of the slice",
        );
    }
    if a.evaluation != a.bars.is_some() {
        return refuse(
            "--evaluation is judged by the bars of a calibration run, and only it is: give \
             --evaluation and --bars together",
        );
    }
    if a.evaluation && a.detail.is_some() {
        return refuse(
            "--detail lists a score for each question, which the evaluation side does not give",
        );
    }
    if a.evaluation && a.out.is_none() {
        return refuse(
            "--evaluation needs --out: the side can be read once, and its result must not \
             depend on what the terminal kept",
        );
    }
    Ok(Some(a))
}

/// A file that a run writes at its end, and that is not there yet.
#[derive(Debug, PartialEq)]
pub struct NewFile(PathBuf);

impl NewFile {
    /// Makes the folder, and shows that the file can be made in it by making
    /// it once and removing it again. A file that is already there is
    /// refused, so no result ever replaces another.
    pub fn at(path: &Path) -> Result<NewFile, String> {
        if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        let file = NewFile(path.to_path_buf());
        file.create()?;
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(file)
    }

    fn create(&self) -> Result<std::fs::File, String> {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.0)
            .map_err(|e| {
                let hint = match e.kind() {
                    std::io::ErrorKind::AlreadyExists => " (a run replaces no file)",
                    _ => "",
                };
                format!("{}: {e}{hint}", self.0.display())
            })
    }

    pub fn write(&self, text: &str) -> Result<(), String> {
        let mut file = self.create()?;
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("{}: {e}", self.0.display()))
    }
}

/// What a run on the blind slice is given.
pub struct BlindRun {
    pub set: BlindSet,
    /// The SHA-256 of `manifest.json` as read.
    pub manifest_sha256: String,
    pub side: Side,
    /// The report named by `--bars`.
    pub calibration: Option<Value>,
    pub out: Option<NewFile>,
    pub detail: Option<NewFile>,
}

/// Everything a run on the blind slice can be refused for before an embedder
/// is built. `slice` is where the slice is unless `--dir` says otherwise.
pub fn prepare_blind(args: &Args, slice: &Path) -> Result<BlindRun, String> {
    let (set, manifest_sha256) = blind::load_frozen(args.dir.as_deref().unwrap_or(slice))?;
    let calibration = match &args.bars {
        None => None,
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let report =
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            Some(report)
        }
    };
    let new_file = |path: &Option<PathBuf>| path.as_deref().map(NewFile::at).transpose();
    Ok(BlindRun {
        set,
        manifest_sha256,
        side: args.side(),
        calibration,
        out: new_file(&args.out)?,
        detail: new_file(&args.detail)?,
    })
}

/// Hands over a finished report: first to its file, then to `stdout`. A
/// file that cannot be written does not keep the report from being printed,
/// and is an error all the same.
pub fn deliver(report: &str, out: Option<&NewFile>, stdout: &mut dyn Write) -> Result<(), String> {
    let written = out.map_or(Ok(()), |file| file.write(&format!("{report}\n")));
    let printed = writeln!(stdout, "{report}").and_then(|()| stdout.flush());
    written.map_err(|e| format!("the report was printed and could not be written: {e}"))?;
    printed.map_err(|e| format!("the report could not be printed: {e}"))
}
