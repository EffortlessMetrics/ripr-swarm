//! Golden migration for #23528: parts of the default screen that said a thing
//! twice.
//!
//! Runs on a `human.txt` golden that `human_compaction` already rewrote:
//!
//! - `Why capped:` says the adapter limits once in plain words and drops a
//!   reason that the `Why ...:` line under it gives.
//! - A `Limitation:` becomes the cause on one line and `What to do:` on the
//!   next, without the stage, the recovery kind and restated openings.
//! - The `Hidden:` count line gives the total when the compact rows and the
//!   `Not listed:` line below account for every finding by kind.
//! - `Missing check` for uncalled Python code no longer ends with the
//!   instruction the `Safe next action` line gives.
//!
//! A line with an unexpected shape is left as written and still reads as
//! drift. Check equivalence only. Sweep: delete with `human_compaction`.

const CHECK_TESTS_FIRST: &str = ". Check the existing tests before adding a pytest or unittest test that calls the changed owner";
const NOT_COMPARABLE: &str = ". Not comparable with a Rust score";

pub(super) fn compact(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let looks_at_tests_first = lines
        .iter()
        .any(|line| line.starts_with("  Safe next action: ") && line.contains("existing test"));
    let language = lines
        .iter()
        .find_map(|line| line.strip_prefix("  Language: "));
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut index = 0;
    while let Some(&line) = lines.get(index) {
        let rest = &lines[index..];
        index += 1;
        if looks_at_tests_first && let Some((check, used)) = missing_check(rest) {
            out.push(check);
            index += used - 1;
            continue;
        }
        out.push(
            why_capped(
                line,
                lines.get(index).copied().unwrap_or_default(),
                language,
            )
            .or_else(|| limitation(line))
            .or_else(|| hidden_count(rest, out.last()?))
            .unwrap_or_else(|| line.to_string()),
        );
    }
    out.join("\n")
}

/// `language` is the digest's `Language:` value; the old line names the language
/// itself only when it says that the change was not modeled.
fn why_capped(line: &str, next: &str, language: Option<&str>) -> Option<String> {
    const SYNTAX: &str = "syntax-first, no type or import resolution";
    let reasons = line
        .strip_prefix("  Why capped: ")?
        .strip_suffix(". Preview score, not on the same scale as Rust confidence.")?;
    let unmodeled = reasons
        .strip_prefix("preview adapter: infection/propagation not modeled (")
        .and_then(|rest| rest.split_once("); "));
    let (language, reasons, effects) = match unmodeled {
        Some((language, reasons)) => (language, reasons, ", or model what the change affects"),
        None => {
            let name = match language? {
                "python" => "Python",
                "typescript" => "TypeScript",
                "javascript" => "JavaScript",
                _ => return None,
            };
            (name, reasons, "")
        }
    };
    let others = reasons.strip_prefix(SYNTAX)?;
    let given = |reason: &str| {
        next.starts_with("  Why ")
            && match reason {
                "no related test reaches the changed owner" => {
                    next.ends_with("no related test was found that reaches this change")
                }
                "whether a test checks this behavior is not established" => {
                    next.ends_with("the analysis could not determine a static exposure state")
                }
                "static evidence cannot tell whether a related test input reaches the changed boundary" => {
                    next.ends_with(reason)
                }
                _ => false,
            }
    };
    let kept: String = others
        .split("; ")
        .filter(|reason| !reason.is_empty() && !given(reason))
        .map(|reason| format!("; {reason}"))
        .collect();
    let language = match language {
        "preview" => String::new(),
        name => format!("{name} "),
    };
    Some(format!(
        "  Why capped: ripr does not resolve {language}types or imports{effects}{kept}{NOT_COMPARABLE}"
    ))
}

fn limitation(line: &str) -> Option<String> {
    const STAGES: [&str; 6] = [
        "reading the diff",
        "parsing the diff",
        "language analysis",
        "change point detection",
        "finding classification",
        "the analysis pipeline",
    ];
    const COVERED_LABELS: [&str; 4] = [
        "some files were not fully analyzed",
        "every changed source file in scope is test code (test, bench or example files, inline test code, or files outside a source layout)",
        "a test or credited assertion sits under a condition static analysis cannot evaluate",
        "part of the analysis failed",
    ];
    const RESTATED: [&str; 2] = [
        "; the JSON limitation detail names samples. ",
        ", so ripr had no production behavior to check; it reads these files as test evidence. ",
    ];
    let (cause, recovery) = line
        .strip_prefix("  Limitation: ")?
        .split_once("; recovery: ")?;
    let (_, step) = recovery.strip_suffix('.')?.split_once(" — ")?;
    let (label, rest) = STAGES
        .iter()
        .find_map(|stage| cause.split_once(&format!(" during {stage}")))?;
    let (file, rest) = match rest.strip_prefix("; file: ") {
        Some(rest) => {
            let (file, rest) = rest.split_once("; affected items: ")?;
            (Some(file), rest)
        }
        None => (None, rest.strip_prefix("; affected items: ")?),
    };
    let (count, detail) = match rest.split_once("; ") {
        Some((count, detail)) => (count, Some(detail)),
        None => (rest, None),
    };
    let several = count.parse::<u64>().ok()? > 1;
    let counted = detail.is_some_and(|detail| detail.starts_with(&format!("{count} ")));
    let mut parts: Vec<String> = Vec::new();
    if !(counted && file.is_none() && COVERED_LABELS.contains(&label)) {
        parts.push(label.to_string());
    }
    parts.extend(file.map(|file| format!("file: {file}")));
    parts.extend(detail.map(str::to_string));
    let affected = if several && !counted {
        format!(" ({count} affected)")
    } else {
        String::new()
    };
    let step = match RESTATED.iter().find_map(|end| step.split_once(end)) {
        Some((_, step)) if counted => step.to_string(),
        Some((opening, step)) if detail.is_some() => format!("{opening}. {step}"),
        _ => step.to_string(),
    };
    Some(format!(
        "  Limitation: {}{affected}\n  What to do: {step}.",
        parts.join("; ")
    ))
}

/// The count line at the start of `rest`, directly under `Hidden:`, when no
/// row below keeps a kind or reason of its own.
fn hidden_count(rest: &[&str], above: &str) -> Option<String> {
    let line = rest.first()?.strip_prefix("  ")?;
    if above != "Hidden:" {
        return None;
    }
    let (total, detail) = line.split_once(' ')?;
    let count: usize = total.parse().ok()?;
    let suffix =
        match detail.strip_prefix("lower-priority finding(s) omitted from default human output") {
            Some(suffix) => suffix,
            None => {
                detail
                    .strip_prefix("finding(s) omitted: ")?
                    .split_once("not candidate edit targets)")?
                    .1
            }
        }
        .strip_suffix('.')?;
    let mut below = rest
        .iter()
        .skip(1)
        .take_while(|line| !line.starts_with("  More:"))
        .peekable();
    below.peek()?;
    if below.any(|line| {
        line.starts_with("    - ")
            && (line.contains("); ") || line.contains(" more omitted finding(s)"))
    }) {
        return None;
    }
    let plural = if count == 1 { "" } else { "s" };
    Some(format!("  {count} more finding{plural}{suffix}:"))
}

fn missing_check(lines: &[&str]) -> Option<(String, usize)> {
    let first = lines.first()?;
    if !first.starts_with("  Missing check") {
        return None;
    }
    let (label, _) = first.split_once(": ")?;
    let used = 1 + lines[1..]
        .iter()
        .take_while(|line| line.starts_with("    ") && !line.starts_with("    - "))
        .count();
    let joined = lines[..used]
        .iter()
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join(" ");
    let prefix = format!("{label}: ");
    let fact = joined
        .strip_prefix(prefix.trim_start())?
        .strip_suffix(CHECK_TESTS_FIRST)?;
    Some((super::human_compaction::wrapped(&prefix, fact), used))
}

#[cfg(test)]
mod tests;
