//! Golden migration for #20589: the default human screen says each thing once.
//!
//! One change shortened several lines that nearly every `human.txt` golden
//! carries, so re-blessing them would touch about two thousand fixtures and
//! eject the fixture PRs already queued (#19492). This module rewrites an old
//! golden the way the renderer now prints it, and nothing else:
//!
//! - `Summary:`: class buckets with a zero count are dropped, and so is
//!   `N found, 0 suppressed by your settings` when N is the behavior count.
//! - `  Counts:`: the behavior and finding counts the Summary carries are
//!   dropped, with `(s)` plurals; the candidate line count stays when no
//!   behavior was checked or it exceeds the behavior count.
//! - `  Full evidence:` + `  Machine data:` become one `More:` line.
//! - A refusal line whose reason the `Safe next action` line already gives
//!   becomes the short pointer.
//! - A `Hidden:` row no longer says `, lower-priority candidate`.
//!
//! Every rewritten number is checked against the numbers on the same line, so
//! a line with an unexpected shape is left as written and still reads as
//! drift. Check equivalence only, on `human.txt` only.
//!
//! Sweep: once the queue has turned over, re-bless the goldens that still
//! carry the old lines and delete this module.

const FULL_EVIDENCE: &str = "  Full evidence: rerun with --format human-full";
const MACHINE_DATA: &str = "  Machine data: rerun with --format json";
const MORE_VIEWS: &str =
    "More: rerun with --format human-full (full evidence) or --format json (machine data)";
const SHORT_REFUSAL: &str =
    "  no repair start offered: see the Safe next action above for why and what to do";
const LOWER_PRIORITY: &str = ", lower-priority candidate)";

/// `expected` in the compact wording. A golden that already has it comes back
/// unchanged.
pub(super) fn compact(expected: &str) -> String {
    let lines: Vec<&str> = expected.split('\n').collect();
    let action = lines
        .iter()
        .copied()
        .find(|line| line.starts_with("  Safe next action: "));
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line == FULL_EVIDENCE && lines.get(index + 1) == Some(&MACHINE_DATA) {
            if out.last().is_some_and(|last| last == "More:") {
                out.pop();
                out.push(MORE_VIEWS.to_string());
            } else {
                out.push(format!("  {MORE_VIEWS}"));
            }
            index += 2;
            continue;
        }
        index += 1;
        out.push(
            compact_summary(line)
                .or_else(|| compact_counts(line))
                .or_else(|| compact_refusal(line, action))
                .or_else(|| compact_hidden_row(line))
                .unwrap_or_else(|| line.to_string()),
        );
    }
    out.join("\n")
}

fn compact_summary(line: &str) -> Option<String> {
    let rest = line.strip_prefix("Summary: ")?;
    let (behaviors, _) = rest.split_once(" changed behavior")?;
    let mut text = line.to_string();
    for bucket in [
        "0 appear noticed by tests",
        "0 partly noticed",
        "0 reached but not noticed",
        "0 no test path",
    ] {
        for (old, new) in [
            (format!(": {bucket}, "), ": "),
            (format!(", {bucket}"), ""),
            (format!(": {bucket}. "), ". "),
        ] {
            if text.contains(&old) {
                text = text.replacen(&old, new, 1);
                break;
            }
        }
    }
    for (old, new) in [
        (
            format!(". {behaviors} found, 0 suppressed by your settings"),
            "",
        ),
        (
            format!(". No test gap: {behaviors} listed, 0 suppressed by your settings"),
            ". No test gap",
        ),
    ] {
        text = text.replacen(&old, new, 1);
    }
    Some(text)
}

fn compact_counts(line: &str) -> Option<String> {
    let rest = line.strip_prefix("  Counts: ")?;
    let fields: Vec<&str> = rest.split(", ").collect();
    let [files, changed, candidates, behaviors, findings] = fields.as_slice() else {
        return None;
    };
    let number =
        |field: &str, noun: &str| -> Option<u64> { field.strip_suffix(noun)?.parse().ok() };
    let files = number(files, " changed file(s)")?;
    let changed = number(changed, " changed line(s)")?;
    let candidates = number(candidates, " candidate line(s)")?;
    let behaviors = number(behaviors, " changed behavior(s) checked")?;
    number(findings, " finding(s)")?;
    let plural = |count: u64| if count == 1 { "" } else { "s" };
    let mut text = format!(
        "  Counts: {files} changed file{}, {changed} changed line{}",
        plural(files),
        plural(changed)
    );
    if behaviors == 0 || candidates > behaviors {
        text.push_str(&format!(
            ", {candidates} candidate line{}",
            plural(candidates)
        ));
    }
    Some(text)
}

fn compact_refusal(line: &str, action: Option<&str>) -> Option<String> {
    let action = action.filter(|text| text.contains("`ripr first-pr` will not route it"))?;
    let refusal = line.strip_prefix("  no repair start offered: ")?;
    let explained =
        if refusal.starts_with("ripr has no startable repair packet for this Python finding yet") {
            true
        } else {
            let (_, rest) = refusal
                .strip_prefix("ripr has no complete repair packet for this ")?
                .split_once(" finding (")?;
            let (reason, _) = rest.rsplit_once("); ")?;
            match reason.strip_prefix("analysis limit: ") {
                Some(limit) => action.contains(&format!("an analysis limit ({limit})")),
                None => action.contains(reason),
            }
        };
    explained.then(|| SHORT_REFUSAL.to_string())
}

fn compact_hidden_row(line: &str) -> Option<String> {
    (line.starts_with("    - ") && line.contains(LOWER_PRIORITY))
        .then(|| line.replacen(LOWER_PRIORITY, ")", 1))
}

#[cfg(test)]
mod tests;
