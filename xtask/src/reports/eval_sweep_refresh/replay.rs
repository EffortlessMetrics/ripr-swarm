//! Prepare the source side consumed by Python's source/diff identity check.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use super::{AcceptedSubject, clone_into};
use crate::python_judged_panel::{DiffLineKind, ParsedDiff, parse_unified_diff};

const DIFF_BYTES: usize = 1024 * 1024;
const SUBJECT_BYTES: usize = 8 * 1024 * 1024;

fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    if !std::fs::metadata(path)
        .map_err(|e| format!("cannot inspect {}: {e}", path.display()))?
        .is_file()
    {
        return Err(format!("not a regular file: {}", path.display()));
    }
    let file =
        std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() > limit {
        return Err(format!(
            "{} exceeds the remaining replay byte budget ({limit})",
            path.display()
        ));
    }
    Ok(bytes)
}

pub(super) fn read_diff(path: &Path) -> Result<Vec<u8>, String> {
    read_bounded(path, DIFF_BYTES)
}

/// All hunks must describe the same side of the pin. Git's patch search can
/// relocate a hunk to a similar block; compare the declared coordinates and
/// every context/deletion/addition byte (including the final newline) here.
fn matching_sides(root: &Path, parsed: &ParsedDiff) -> Result<(bool, bool), String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut old = true;
    let mut new = true;
    let mut budget = SUBJECT_BYTES;
    let mut seen = std::collections::BTreeSet::new();
    if parsed.sections.is_empty() {
        return Err("synthetic diff has no file sections".into());
    }
    for section in &parsed.sections {
        let relative = section
            .new_path
            .as_deref()
            .ok_or("synthetic diff has no post-image path")?;
        let path = Path::new(relative);
        if section.old_path.as_deref() != Some(relative)
            || relative.contains(['\\', ':'])
            || !path
                .components()
                .all(|c| matches!(c, Component::Normal(v) if !v.eq_ignore_ascii_case(".git")))
            || section.hunks.is_empty()
            || !seen.insert(relative)
        {
            return Err(format!("expected one regular in-place edit for {relative}"));
        }
        let path = root.join(path);
        if path
            .canonicalize()
            .map_err(|e| format!("cannot resolve {relative}: {e}"))?
            != path
        {
            return Err(format!("replay path traverses a symbolic link: {relative}"));
        }
        let bytes = read_bounded(&path, budget)?;
        budget -= bytes.len();
        let mut old_lines = bytes.split_inclusive(|&c| c == b'\n');
        let mut new_lines = old_lines.clone();
        let (mut old_end, mut new_end) = (0, 0);
        for hunk in &section.hunks {
            // Empty ranges name the line *before* the insertion/deletion.
            let offset = |start: u64, end: u64| {
                if start == end {
                    Some(start)
                } else {
                    start.checked_sub(1)
                }
            };
            let old_at = offset(hunk.old_start, hunk.next_old).ok_or("invalid old line number")?;
            let new_at = offset(hunk.new_start, hunk.next_new).ok_or("invalid new line number")?;
            let gap = old_at
                .checked_sub(old_end)
                .ok_or("overlapping old hunk coordinates")?;
            if new_at.checked_sub(new_end) != Some(gap) {
                return Err("inconsistent old/new hunk coordinates".into());
            }
            if gap > 0 {
                // The bounded file contains at most bytes.len() lines.
                let skip = usize::try_from(gap - 1)
                    .map_err(|error| format!("hunk outside source: {error}"))?;
                old &= old_lines.nth(skip).is_some();
                new &= new_lines.nth(skip).is_some();
            }
            old_end = old_at;
            new_end = new_at;
            for line in &hunk.lines {
                let matches = |actual: Option<&[u8]>| {
                    actual.is_some_and(|actual| {
                        if line.no_newline {
                            actual == line.text.as_bytes()
                        } else {
                            actual.strip_suffix(b"\n") == Some(line.text.as_bytes())
                        }
                    })
                };
                if !matches!(line.kind, DiffLineKind::Added) {
                    old &= matches(old_lines.next());
                    old_end += 1;
                }
                if !matches!(line.kind, DiffLineKind::Deleted) {
                    new &= matches(new_lines.next());
                    new_end += 1;
                }
            }
        }
    }
    Ok((old, new))
}

pub(super) fn prepare(
    pin: &Path,
    bytes: &[u8],
    scratch: &Path,
    subject: &AcceptedSubject,
    timeout: Duration,
) -> Result<(PathBuf, PathBuf), String> {
    // Both git and both analyzer passes consume the same snapshotted bytes
    // whose digest identifies the receipt, even if the manifest input changes.
    let inputs = scratch.join("inputs");
    std::fs::create_dir_all(&inputs).map_err(|e| format!("cannot create replay inputs: {e}"))?;
    let diff = inputs.join(format!("{}.diff", subject.id));
    std::fs::write(&diff, bytes).map_err(|e| format!("cannot snapshot replay input: {e}"))?;
    let parsed = parse_unified_diff(std::str::from_utf8(bytes).map_err(|e| e.to_string())?)?;
    match matching_sides(pin, &parsed)? {
        (false, true) => return Ok((pin.to_path_buf(), diff)),
        (true, true) => {
            return Err("both sides match the pin; synthetic replay is ambiguous".into());
        }
        (false, false) => {
            return Err(
                "pinned source matches neither side of the synthetic diff at its declared lines"
                    .into(),
            );
        }
        (true, false) => {}
    }
    let work = scratch.join("subjects").join(&subject.id);
    clone_into(pin, &work, timeout, subject)?;
    let applied = super::capture_output_with_timeout(
        "git",
        &[
            "-C".into(),
            work.to_string_lossy().into_owned(),
            "apply".into(),
            "--index".into(),
            "--unidiff-zero".into(),
            "--whitespace=nowarn".into(),
            "--".into(),
            diff.to_string_lossy().into_owned(),
        ],
        &[("GIT_TERMINAL_PROMPT", "0")],
        timeout,
        "eval-sweep refresh apply synthetic diff",
    )?;
    if applied.timed_out || !applied.status.is_some_and(|s| s.success()) {
        return Err(format!(
            "cannot apply synthetic diff for {}: {}",
            subject.id,
            super::first_line(&applied.stderr)
        ));
    }
    if !matching_sides(&work, &parsed)?.1 {
        return Err("replay source does not match the declared post-image".into());
    }
    Ok((work, diff))
}
