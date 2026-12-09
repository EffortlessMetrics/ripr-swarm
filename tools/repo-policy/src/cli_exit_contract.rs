//! Grep guard for the closed ripr product exit vocabulary (#12505).

use std::collections::BTreeMap;
use std::path::Path;

use crate::{FixKind, PolicyReportSpec, finish_policy_report, read_text_lossy, tracked_files};

pub const ALLOWLIST_PATH: &str = "policy/cli_exit_literal_allowlist.toml";
// A scanned file's owner-local directory (`git/`, `atomic_file/`) is scanned
// too, so its out-of-line test modules (#15193) keep their pinned exits.
const SCAN_PATH_PREFIXES: &[&str] = &[
    "crates/ripr/src/main.rs",
    "crates/ripr/src/git.rs",
    "crates/ripr/src/git/",
    "crates/ripr/src/atomic_file.rs",
    "crates/ripr/src/atomic_file/",
    "crates/ripr/src/cli/",
];

/// Pinned count of one numeric `process::exit` literal in one file. Counts, not
/// line numbers: an unrelated edit above a pinned site must not turn the guard
/// red, while a new, removed or changed literal still does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AllowEntry {
    pub path: String,
    pub literal: i32,
    pub count: usize,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExitLiteralFinding {
    pub path: String,
    pub line: usize,
    pub literal: i32,
    pub line_text: String,
}

/// Run by `check-process-policy` (the enforced precommit and hosted gate) and
/// directly as `cargo xtask check-cli-exit-contract`.
pub fn check_cli_exit_contract_impl() -> Result<(), String> {
    let allowlist = read_allowlist(Path::new(ALLOWLIST_PATH))?;
    let findings = collect_exit_literal_findings()?;
    let violations = exit_literal_violations(&findings, &allowlist);

    finish_policy_report(
        PolicyReportSpec {
            report_file: "cli-exit-contract.md",
            check: "check-cli-exit-contract",
            why_it_matters: "ripr's CLI contract exposes only documented exit codes; undocumented numeric process exits reintroduce silent harness failures.",
            fix_kind: FixKind::AuthorDecisionRequired,
            recommended_fixes: &[
                "Route failures through CommandError instead of process::exit.",
                "If the literal is fixture analyzed source, add a pinned allowlist entry with reason.",
                "Keep main.rs panic-boundary codes on the closed {0,2,3,130} set.",
            ],
            rerun_command: "cargo xtask check-cli-exit-contract",
            exception_template: Some(
                "policy/cli_exit_literal_allowlist.toml [[allow]] path|literal|count|reason",
            ),
        },
        &violations,
    )
}

/// Compare the observed literal exits with the pinned counts. A missing pin,
/// an over-count, a stale (under-counted) pin and an orphaned pin each fail.
pub fn exit_literal_violations(
    findings: &[ExitLiteralFinding],
    allowlist: &[AllowEntry],
) -> Vec<String> {
    let mut pinned = BTreeMap::<(&str, i32), usize>::new();
    for entry in allowlist {
        *pinned
            .entry((entry.path.as_str(), entry.literal))
            .or_default() += entry.count;
    }
    let mut observed = BTreeMap::<(&str, i32), Vec<&ExitLiteralFinding>>::new();
    for finding in findings {
        observed
            .entry((finding.path.as_str(), finding.literal))
            .or_default()
            .push(finding);
    }

    let mut violations = Vec::new();
    for ((path, literal), sites) in &observed {
        let allowed = pinned.get(&(*path, *literal)).copied().unwrap_or(0);
        if sites.len() > allowed {
            let lines = sites
                .iter()
                .map(|site| format!("{}: {}", site.line, site.line_text.trim()))
                .collect::<Vec<_>>()
                .join("\n  ");
            violations.push(format!(
                "Path: {path}\nLiteral exit: {literal}\nWhy: {} numeric process::exit literal site(s), {allowed} pinned in {ALLOWLIST_PATH}; route through CommandError or pin count = {} with a reason\nSites:\n  {lines}",
                sites.len(),
                sites.len()
            ));
        } else if sites.len() < allowed {
            violations.push(format!(
                "Path: {path}\nLiteral exit: {literal}\nWhy: stale allowlist entry: pinned count {allowed} but {} site(s) found; tighten the pin",
                sites.len()
            ));
        }
    }
    for entry in allowlist {
        if !observed.contains_key(&(entry.path.as_str(), entry.literal)) && entry.count > 0 {
            violations.push(format!(
                "Path: {}\nLiteral exit: {}\nWhy: stale allowlist entry (no matching process::exit literal in this file); remove it\nReason recorded: {}",
                entry.path, entry.literal, entry.reason
            ));
        }
    }
    violations
}

fn collect_exit_literal_findings() -> Result<Vec<ExitLiteralFinding>, String> {
    let mut findings = Vec::new();
    for path in tracked_files()? {
        if !path.ends_with(".rs") || !should_scan_path(&path) {
            continue;
        }
        let text = read_text_lossy(Path::new(&path))?;
        let lines = text.lines().collect::<Vec<_>>();
        for (line, literal) in exit_literals_in_text(&text) {
            findings.push(ExitLiteralFinding {
                path: path.clone(),
                line,
                literal,
                line_text: lines.get(line - 1).copied().unwrap_or_default().to_string(),
            });
        }
    }
    findings.sort_by(|left, right| {
        (&left.path, left.line, left.literal).cmp(&(&right.path, right.line, right.literal))
    });
    Ok(findings)
}

fn should_scan_path(path: &str) -> bool {
    SCAN_PATH_PREFIXES
        .iter()
        .any(|prefix| path == *prefix || path.starts_with(prefix))
}

/// `(line, literal)` for every `process::exit(<integer literal>)` call in
/// executable code. Comments, string and char literals are masked first, so an
/// example in a comment or message never counts, and whitespace or newlines
/// inside the call do not hide it. A non-literal argument (`code`, `1 + x`)
/// is not a literal exit.
pub fn exit_literals_in_text(text: &str) -> Vec<(usize, i32)> {
    let masked = mask_comments_and_literals(text);
    let bytes = masked.as_bytes();
    let mut calls = exit_call_ends(&masked, "process::exit");
    if imports_bare_exit(&masked) {
        calls.extend(bare_exit_call_ends(&masked));
    }
    calls.sort_unstable();
    calls.dedup();
    let skip_space = |at: &mut usize| {
        while bytes
            .get(*at)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            *at += 1;
        }
    };
    let mut found = Vec::new();
    for (start, end) in calls {
        let mut at = end;
        skip_space(&mut at);
        if bytes.get(at) != Some(&b'(') {
            continue;
        }
        at += 1;
        skip_space(&mut at);
        let negative = bytes.get(at) == Some(&b'-');
        if negative {
            at += 1;
            skip_space(&mut at);
        }
        let token_start = at;
        while bytes
            .get(at)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            at += 1;
        }
        // A token that does not start with a digit is a name or expression.
        if at == token_start || !bytes[token_start].is_ascii_digit() {
            continue;
        }
        let token = &masked[token_start..at];
        skip_space(&mut at);
        if bytes.get(at) == Some(&b',') {
            at += 1;
            skip_space(&mut at);
        }
        if bytes.get(at) != Some(&b')') {
            continue;
        }
        if let Some(magnitude) = parse_int_literal(token) {
            let literal = if negative { -magnitude } else { magnitude };
            let line = masked[..start].matches('\n').count() + 1;
            found.push((line, literal));
        }
    }
    found
}

/// `(start, end)` of every occurrence of `needle`.
fn exit_call_ends(masked: &str, needle: &str) -> Vec<(usize, usize)> {
    masked
        .match_indices(needle)
        .map(|(start, matched)| (start, start + matched.len()))
        .collect()
}

/// A file that imports `std::process::exit` (alone or in a brace group) can
/// call it as a bare `exit(..)`.
fn imports_bare_exit(masked: &str) -> bool {
    masked.contains("process::exit;")
        || masked
            .lines()
            .any(|line| line.contains("process::{") && line.contains("exit"))
}

/// Word-bounded bare `exit` names that are not part of a path or method.
fn bare_exit_call_ends(masked: &str) -> Vec<(usize, usize)> {
    let bytes = masked.as_bytes();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    masked
        .match_indices("exit")
        .filter(|(start, matched)| {
            let before = start.checked_sub(1).map(|index| bytes[index]);
            let after = bytes.get(start + matched.len()).copied();
            !before.is_some_and(|byte| word(byte) || byte == b':' || byte == b'.')
                && !after.is_some_and(word)
        })
        .map(|(start, matched)| (start, start + matched.len()))
        .collect()
}

/// Integer literal with optional `_` separators, radix prefix and type suffix.
fn parse_int_literal(token: &str) -> Option<i32> {
    let token = token.replace('_', "");
    let (radix, body) = match token.get(..2) {
        Some("0x") => (16, &token[2..]),
        Some("0o") => (8, &token[2..]),
        Some("0b") => (2, &token[2..]),
        _ => (10, token.as_str()),
    };
    let digits_end = body
        .find(|ch: char| !ch.is_digit(radix))
        .unwrap_or(body.len());
    let (digits, suffix) = body.split_at(digits_end);
    let known_suffix = suffix.is_empty()
        || [
            "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "isize", "usize",
        ]
        .contains(&suffix);
    if digits.is_empty() || !known_suffix {
        return None;
    }
    i32::from_str_radix(digits, radix).ok()
}

/// Replace comments and the contents of string, raw-string and char literals
/// with spaces, keeping newlines so line numbers stay exact.
fn mask_comments_and_literals(text: &str) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    let mut out = String::with_capacity(text.len());
    let blank = |ch: char| if ch == '\n' { '\n' } else { ' ' };
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        if ch == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if ch == '/' && next == Some('*') {
            let mut depth = 0_usize;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
        } else if ch == 'r'
            && matches!(next, Some('"') | Some('#'))
            && raw_string_hashes(&chars, i).is_some()
        {
            let hashes = raw_string_hashes(&chars, i).unwrap_or(0);
            let open = i + 2 + hashes;
            out.extend(std::iter::repeat_n(' ', open - i));
            i = open;
            while i < chars.len() {
                if chars[i] == '"' && (0..hashes).all(|n| chars.get(i + 1 + n) == Some(&'#')) {
                    out.extend(std::iter::repeat_n(' ', 1 + hashes));
                    i += 1 + hashes;
                    break;
                }
                out.push(blank(chars[i]));
                i += 1;
            }
        } else if ch == '"' {
            out.push(' ');
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    out.push(' ');
                    if let Some(escaped) = chars.get(i + 1) {
                        out.push(blank(*escaped));
                    }
                    i += 2;
                } else if chars[i] == '"' {
                    out.push(' ');
                    i += 1;
                    break;
                } else {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
        } else if ch == '\'' && is_char_literal(&chars, i) {
            out.push(' ');
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                if chars[i] == '\\' {
                    out.push(' ');
                    i += 1;
                }
                if i < chars.len() {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
            out.push(' ');
            i += 1;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    out
}

/// Number of `#` after `r` when `chars[at..]` opens a raw string (`r"`,
/// `r#"`), so an identifier ending in `r` is not mistaken for one.
fn raw_string_hashes(chars: &[char], at: usize) -> Option<usize> {
    // Include the optional byte/C prefix in the token-boundary check.
    let start = if at > 0 && matches!(chars[at - 1], 'b' | 'c') {
        at - 1
    } else {
        at
    };
    if start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
        return None;
    }
    let mut hashes = 0;
    while chars.get(at + 1 + hashes) == Some(&'#') {
        hashes += 1;
    }
    (chars.get(at + 1 + hashes) == Some(&'"')).then_some(hashes)
}

/// A `'` opens a char literal (`'x'`, `'\n'`), not a lifetime (`'a`).
fn is_char_literal(chars: &[char], at: usize) -> bool {
    matches!(
        (chars.get(at + 1), chars.get(at + 2)),
        (Some('\\'), _) | (Some(_), Some('\''))
    )
}

/// A missing allowlist pins nothing, so every literal exit is reported; it
/// never silently loosens the guard.
fn read_allowlist(path: &Path) -> Result<Vec<AllowEntry>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    parse_allowlist(&read_text_lossy(path)?)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AllowlistFile {
    schema_version: String,
    #[serde(default)]
    allow: Vec<RawAllow>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAllow {
    path: String,
    literal: i32,
    count: usize,
    reason: String,
}

/// Strict TOML: unknown keys, a missing `reason`, a wrong `schema_version`
/// and malformed headers are errors, never silently merged or defaulted.
pub fn parse_allowlist(text: &str) -> Result<Vec<AllowEntry>, String> {
    let file: AllowlistFile =
        toml::from_str(text).map_err(|err| format!("{ALLOWLIST_PATH}: {err}"))?;
    if file.schema_version != "1" {
        return Err(format!(
            "{ALLOWLIST_PATH}: unsupported schema_version `{}`",
            file.schema_version
        ));
    }
    file.allow
        .into_iter()
        .map(|raw| {
            if raw.reason.trim().is_empty() {
                return Err(format!(
                    "{ALLOWLIST_PATH}: entry for {} literal {} needs a non-empty reason",
                    raw.path, raw.literal
                ));
            }
            Ok(AllowEntry {
                path: raw.path,
                literal: raw.literal,
                count: raw.count,
                reason: raw.reason,
            })
        })
        .collect()
}

#[cfg(test)]
mod regression_tests {
    use super::exit_literals_in_text;

    #[test]
    fn counts_literal_exit_with_one_trailing_comma() {
        assert_eq!(
            exit_literals_in_text("process::exit(7, ); process::exit(7 + offset,);"),
            [(1, 7)]
        );
    }

    #[test]
    fn skips_raw_byte_and_c_literal_examples_before_real_exit() {
        for prefix in ["br", "cr"] {
            let source = format!(
                "{prefix}##\"example \" process::exit(7) \"# still raw\"##;\nprocess::exit(9)"
            );
            assert_eq!(exit_literals_in_text(&source), [(2, 9)], "{prefix}");
        }
    }
}
