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
//!   becomes the short pointer, and the refusal that names two readings loses
//!   the sentence that said them again.
//! - A `Hidden:` row no longer says `, lower-priority candidate`.
//! - The heading `Write a test for it:` says `If no existing test covers it,
//!   start one:` when the screen's own `State:` line says ripr cannot tell or
//!   could not confirm that a test reaches the code (#21212).
//! - A `Next step` no longer ends with `no actionable repair packet is
//!   emitted`, alone or `until verify, receipt, and edit-boundary fields are
//!   available`; the line is wrapped again without those words.
//! - A `Related test` line whose assertion ripr could not tie to the change is
//!   followed by the step that settles it (#21212).
//! - The action line of a preview finding that no command repairs gives its
//!   instruction first, then the reason and the commands that refuse.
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
/// The openings of the Python refusal that carries no reason of its own: the
/// current one and the one from before #17605.
const PYTHON_REFUSALS: [&str; 2] = [
    "ripr has no startable repair packet for this Python finding yet",
    "the spot list behind `ripr repair` and `ripr agent repair --phase before` covers Rust files only, so this Python finding in ",
];
const CONFLICT_RESTATED: &str = "(exposed), so it has no gap to start from. The two read different evidence (your changed lines versus the surrounding code as a whole) and ripr does not start a repair on conflicting evidence; follow the Next step above";
const CONFLICT_ONCE: &str = "(exposed), so it has no gap to start from; follow the Next step above";
/// The states whose text says to look at the existing tests first.
const LOOK_FIRST: [&str; 2] = [
    "  State: ripr cannot tell from reading the code whether tests would notice this",
    "  State: a possible test gap (test reach not confirmed)",
];
const TEST_HEADING: &str = "Write a test for it:";
const LOOK_FIRST_HEADING: &str = "If no existing test covers it, start one:";
const UNCONFIRMED: &str = " could not confirm that this assertion observes the changed behavior)";
const SETTLE_STEP: &str = "  To settle it: run that test, undo only this change and run it again; if only the second run fails its assertion, the test already covers the change";
/// How the gate writes the line of a test-file citation.
const MASKED_LINE: &str = ":<line>";
const LOWER_PRIORITY: &str = ", lower-priority candidate)";

/// `expected` in the compact wording. A golden that already has it comes back
/// unchanged.
pub(super) fn compact(expected: &str) -> String {
    let lines: Vec<&str> = expected.split('\n').collect();
    let action = lines
        .iter()
        .copied()
        .find(|line| line.starts_with("  Safe next action: "));
    let look_first = LOOK_FIRST.iter().any(|state| lines.contains(state));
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
        if look_first && line == TEST_HEADING {
            out.push(LOOK_FIRST_HEADING.to_string());
            index += 1;
            continue;
        }
        if let Some((step, used)) = compact_next_step(&lines[index..]) {
            out.push(step);
            index += used;
            continue;
        }
        index += 1;
        out.push(
            compact_summary(line)
                .or_else(|| instruction_first(line))
                .or_else(|| compact_counts(line))
                .or_else(|| compact_refusal(line, action))
                .or_else(|| compact_hidden_row(line))
                .unwrap_or_else(|| line.to_string()),
        );
        if line.starts_with("  Related test")
            && line.ends_with(UNCONFIRMED)
            && lines.get(index) != Some(&SETTLE_STEP)
        {
            out.push(SETTLE_STEP.to_string());
        }
    }
    let text = out.join("\n");
    super::repeated_parts::compact(&super::hidden_block::compact(&text).unwrap_or(text))
}

/// The `Next step` at the start of `lines` without its closing refusal, wrapped
/// as the renderer wraps it, and the number of old lines it replaces.
fn compact_next_step(lines: &[&str]) -> Option<(String, usize)> {
    const REFUSAL: &str = " no actionable repair packet is emitted";
    const NO_CAUSE: &str = " until verify, receipt, and edit-boundary fields are available";
    const LINE_BUDGET: usize = 180;
    let prefix = ["  Next step: ", "  Next step — "]
        .into_iter()
        .find(|prefix| lines.first().is_some_and(|line| line.starts_with(prefix)))?;
    let used = 1 + lines[1..]
        .iter()
        .take_while(|line| line.starts_with("    "))
        .count();
    let joined = lines[..used]
        .iter()
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join(" ");
    let text = joined.strip_prefix(prefix.trim_start())?;
    let head = text
        .strip_suffix(NO_CAUSE)
        .unwrap_or(text)
        .strip_suffix(REFUSAL)?;
    let head = head
        .strip_suffix(';')
        .or_else(|| head.strip_suffix(" and"))?;
    let width = |text: &str| text.chars().count();
    if width(prefix) + width(head) <= LINE_BUDGET {
        return Some((format!("{prefix}{head}"), used));
    }
    // The gate masks a cited test line (`:<line>`) before this runs, so the
    // printed width is unknown here. The renderer wraps from the left, so the
    // golden's own breaks before the cut are the ones it still makes.
    if head.contains(MASKED_LINE) {
        let mut words = head.split(' ');
        let kept: Vec<String> = lines[..used]
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let text = if index == 0 {
                    line.strip_prefix(prefix).unwrap_or(line)
                } else {
                    line.trim_start()
                };
                let count = text.split(' ').count();
                words.by_ref().take(count).collect::<Vec<_>>().join(" ")
            })
            .filter(|line| !line.is_empty())
            .collect();
        return Some((format!("{prefix}{}", kept.join("\n    ")), used));
    }
    Some((wrapped(prefix, head), used))
}

/// `{prefix}{text}` on one line, or wrapped as the renderer wraps its prose.
pub(super) fn wrapped(prefix: &str, text: &str) -> String {
    const LINE_BUDGET: usize = 180;
    const WRAP_COLUMN: usize = 100;
    let width = |text: &str| text.chars().count();
    if width(prefix) + width(text) <= LINE_BUDGET {
        return format!("{prefix}{text}");
    }
    let mut wrapped = prefix.to_string();
    let (mut column, mut start) = (width(prefix), true);
    for word in text.split(' ') {
        if !start && column + 1 + width(word) > WRAP_COLUMN {
            wrapped.push_str("\n    ");
            (column, start) = (4, true);
        }
        if !start {
            wrapped.push(' ');
            column += 1;
        }
        wrapped.push_str(word);
        column += width(word);
        start = false;
    }
    wrapped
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
    let refusal = line.strip_prefix("  no repair start offered: ")?;
    // The refusal that names two readings no longer says the first one again.
    if refusal.contains(CONFLICT_RESTATED) {
        return Some(line.replacen(CONFLICT_RESTATED, CONFLICT_ONCE, 1));
    }
    let action = action.filter(|text| text.contains("`ripr first-pr` will not route it"))?;
    let explained = if PYTHON_REFUSALS
        .iter()
        .any(|opening| refusal.starts_with(opening))
    {
        true
    } else {
        let (_, rest) = refusal
            .strip_prefix("ripr has no complete repair packet for this ")?
            .split_once(" finding (")?;
        let (reason, _) = rest.rsplit_once("); ")?;
        match reason.strip_prefix("analysis limit: ") {
            Some(limit) => action.contains(&format!("an analysis limit ({limit})")),
            None => action_gives_reason(action, reason),
        }
    };
    explained.then(|| SHORT_REFUSAL.to_string())
}

/// Whether the action line gives `reason`. The goldens gate masks the test
/// location in the refusal line only (`<location>`), so the words on both
/// sides of the mask have to stand in the action line, around one code span.
fn action_gives_reason(action: &str, reason: &str) -> bool {
    let Some((before, after)) = reason.split_once("<location>") else {
        return action.contains(reason);
    };
    action
        .split_once(before)
        .and_then(|(_, rest)| rest.split_once('`'))
        .is_some_and(|(_, rest)| {
            after
                .strip_prefix('`')
                .is_some_and(|tail| rest.starts_with(tail))
        })
}

/// `{opening}{reason}{closing}{routes}; {instruction}` as the renderer prints
/// it now. A line with another opening or ending is left as written.
fn instruction_first(line: &str) -> Option<String> {
    const ROUTES: &str = "`ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it";
    const RERUN: &str = ", then rerun `ripr check`";
    let action = line.strip_prefix("  Safe next action: ")?;
    let (why, step) = action.split_once(&format!("{ROUTES}; "))?;
    let step = step.strip_suffix(RERUN)?;
    let packet = ["TypeScript", "JavaScript"].iter().find_map(|language| {
        why.strip_prefix(&format!(
            "this {language} preview finding's repair packet is not ready ("
        ))
    });
    let reason = if let Some(reason) = packet {
        format!(" ({}):", reason.strip_suffix("); ")?)
    } else if let Some(reason) =
        why.strip_prefix("this Python preview finding has no repair card (")
    {
        format!(" ({}):", reason.strip_suffix("), so ")?)
    } else if let Some(limit) = why.strip_prefix("an analysis limit (") {
        let limit =
            limit.strip_suffix(") keeps this Python preview finding from a repair card, so ")?;
        format!(", because of an analysis limit ({limit}):")
    } else {
        let limitation = why.strip_prefix("preview-language evidence is advisory; no repair packet is emitted because of the named static limitation: ")?;
        format!(
            ", because of the named static limitation: {}",
            limitation.strip_suffix(' ')?
        )
    };
    Some(format!(
        "  Safe next action: {step}{RERUN}. No repair is started for this finding{reason} {ROUTES}"
    ))
}

fn compact_hidden_row(line: &str) -> Option<String> {
    (line.starts_with("    - ") && line.contains(LOWER_PRIORITY))
        .then(|| line.replacen(LOWER_PRIORITY, ")", 1))
}

#[cfg(test)]
mod tests;
