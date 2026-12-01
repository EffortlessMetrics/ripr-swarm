//! Canonical counted process policy and its shared network-policy machinery.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::{
    FixKind, PolicyReportSpec, finish_policy_report, insert_unique_count_allowlist_row,
    normalize_path, read_text_lossy, tracked_files,
};

pub fn check_process_policy_impl() -> Result<(), String> {
    check_count_policy(
        "process policy",
        "policy/process_allowlist.txt",
        &process_policy_patterns(),
        is_process_policy_candidate,
    )
}

pub fn check_count_policy(
    label: &str,
    allowlist_path: &str,
    patterns: &[String],
    is_candidate: fn(&str) -> bool,
) -> Result<(), String> {
    let allowlist = read_count_policy_allowlist(allowlist_path)?;
    let fragment_dir = normalize_path(&Path::new(allowlist_path).with_extension("d"));
    let mut counts = BTreeMap::<(String, String), usize>::new();

    for normalized in tracked_files()? {
        if !is_candidate(&normalized) {
            continue;
        }
        let text = read_text_lossy(Path::new(&normalized))?;
        for pattern in patterns {
            let count = text.matches(pattern).count();
            if count > 0 {
                counts.insert((normalized.clone(), pattern.clone()), count);
            }
        }
    }

    let mut violations = Vec::new();
    for ((path, pattern), count) in &counts {
        let allowed = allowlist
            .get(&(path.clone(), pattern.clone()))
            .copied()
            .unwrap_or(0);
        if *count > allowed {
            violations.push(format!(
                "{path} contains `{pattern}` {count} time(s), allowed {allowed}\n  to allowlist, add a file under {fragment_dir}/ (named for this PR, e.g. <issue>-<slug>.txt) holding:\n  {path}|{pattern}|{count}|owner|reason"
            ));
        } else if *count < allowed {
            // Stale bound: the allowlist grants more budget than the code
            // uses. This is the reverse-direction check that prevents the
            // bound from silently rotting (#2413). A stale bound lets new
            // occurrences slip through without an allowlist update, so flag
            // it so the bound is tightened to the actual count.
            violations.push(format!(
                "{path} allowlist entry for `{pattern}` is stale: max_count={allowed} but actual={count}; tighten to {count}"
            ));
        }
    }

    // Also flag allowlist entries for paths that no longer contain the pattern
    // at all (count dropped to zero, or the file was removed). These are fully
    // orphaned entries whose bound provides invisible slack.
    for ((path, pattern), allowed) in &allowlist {
        if !counts.contains_key(&(path.clone(), pattern.clone())) && *allowed > 0 {
            violations.push(format!(
                "{path} allowlist entry for `{pattern}` is orphaned: max_count={allowed} but pattern not found in any tracked file; remove the entry"
            ));
        }
    }

    let report_file = format!("{}.md", label.replace(' ', "-"));
    let why = format!(
        "{label} entries are explicit because hidden side effects make automation and analyzer behavior harder to review."
    );
    let template = format!("{allowlist_path} entry:\npath|pattern|max_count|owner|reason");
    let check = format!("check-{}", label.replace(' ', "-"));
    let rerun_command = format!("cargo xtask {check}");
    finish_policy_report(
        PolicyReportSpec {
            report_file: &report_file,
            check: &check,
            why_it_matters: &why,
            fix_kind: FixKind::PolicyExceptionRequired,
            recommended_fixes: &[
                "Move the behavior to the approved adapter or automation surface.",
                "Reduce the process or network usage when it is not required.",
                "Add an allowlist entry only when the behavior is intentional and owned.",
            ],
            rerun_command: &rerun_command,
            exception_template: Some(&template),
        },
        &violations,
    )
}

pub fn read_count_policy_allowlist(
    path: &str,
) -> Result<BTreeMap<(String, String), usize>, String> {
    let text = read_text_lossy(Path::new(path))?;
    let mut allowed = parse_count_policy_allowlist(path, &text)?;
    let mut declared_in = allowed
        .keys()
        .map(|key| (key.clone(), path.to_string()))
        .collect::<BTreeMap<_, _>>();
    for (fragment_path, fragment_text) in count_policy_fragments(path)? {
        for (key, max_count) in parse_count_policy_allowlist(&fragment_path, &fragment_text)? {
            if let Some(first) = declared_in.get(&key) {
                return Err(format!(
                    "{fragment_path}: path|pattern `{}|{}` is already declared in {first}",
                    key.0, key.1
                ));
            }
            declared_in.insert(key.clone(), fragment_path.clone());
            allowed.insert(key, max_count);
        }
    }
    Ok(allowed)
}

/// Per-PR rows beside a count-policy allowlist (`<allowlist stem>.d/*.txt`),
/// so a PR that adds a spawn or network site adds a file instead of appending
/// to the list tail every such PR edits (#9859). Only an absent directory is
/// optional; a non-`.txt` entry or a read error fails, and fragments are read
/// in file-name order.
pub fn count_policy_fragments(allowlist_path: &str) -> Result<Vec<(String, String)>, String> {
    let dir = Path::new(allowlist_path).with_extension("d");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: cannot read: {error}", normalize_path(&dir))),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|error| format!("{}: cannot list: {error}", normalize_path(&dir)))?
            .path();
        if path.extension().is_none_or(|extension| extension != "txt") {
            return Err(format!(
                "{} is not a .txt allowlist fragment",
                normalize_path(&path)
            ));
        }
        paths.push(path);
    }
    paths.sort();
    paths
        .into_iter()
        .map(|path| Ok((normalize_path(&path), read_text_lossy(&path)?)))
        .collect()
}

pub fn parse_count_policy_allowlist(
    path: &str,
    text: &str,
) -> Result<BTreeMap<(String, String), usize>, String> {
    let mut allowed = BTreeMap::new();
    let mut first_line = BTreeMap::new();
    for (line_number, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts = trimmed.split('|').collect::<Vec<_>>();
        if parts.len() != 5 {
            return Err(format!(
                "{path}:{} expected path|pattern|max_count|owner|reason",
                line_number + 1
            ));
        }
        if parts[0].trim().is_empty()
            || parts[1].trim().is_empty()
            || parts[3].trim().is_empty()
            || parts[4].trim().is_empty()
        {
            return Err(format!(
                "{path}:{} allowlist entries require path, pattern, owner, and reason",
                line_number + 1
            ));
        }
        let max_count = parts[2]
            .parse::<usize>()
            .map_err(|err| format!("{path}:{} invalid max_count: {err}", line_number + 1))?;
        insert_unique_count_allowlist_row(
            &mut allowed,
            &mut first_line,
            path,
            line_number + 1,
            parts[0],
            parts[1],
            max_count,
        )?;
    }
    Ok(allowed)
}

pub fn is_process_policy_candidate(path: &str) -> bool {
    path.ends_with(".rs")
        || path.ends_with(".ts")
        || (path.starts_with("tools/python/") && path.ends_with(".py"))
        || matches!(
            path,
            "tools/provision-dev.cjs" | "tools/provision-dev.test.cjs"
        )
}

pub fn process_policy_patterns() -> Vec<String> {
    [
        concat!("use std::process::", "Command"),
        concat!("Command", "::new"),
        concat!("child", "_process"),
        concat!("cp.", "spawn"),
        concat!("cp.", "exec("),
        concat!("cp.", "execFile"),
        concat!("subprocess.", "Popen"),
        concat!("subprocess.", "run"),
        concat!("os.", "system"),
    ]
    .iter()
    .map(|value| value.to_string())
    .collect()
}
