//! Canonical static-output vocabulary policy, shared with xtask.
use std::collections::BTreeMap;
use std::path::Path;

use crate::{
    FixKind, PolicyReportSpec, collect_files, finish_policy_report, normalize_path, read_text_lossy,
};

pub fn check_static_language_impl() -> Result<(), String> {
    let report_spec = PolicyReportSpec {
        report_file: "static-language.md",
        check: "check-static-language",
        why_it_matters: "Static output must preserve the boundary between draft exposure evidence and real mutation results.",
        fix_kind: FixKind::ReviewerDecisionRequired,
        recommended_fixes: &[
            "Rewrite static product output to use the approved exposure vocabulary.",
            "For an innocent word in a comment, append `ripr-allow: static-language: <reason>` to that single line.",
            "If a whole file is explanatory documentation, add a reasoned `[[allow]]` entry to the static-language allowlist.",
        ],
        rerun_command: "cargo xtask check-static-language",
        exception_template: Some(
            ".ripr/static-language-allowlist.toml entry:\n[[allow]]\npath = \"path/to/file.md\"\nowner = \"team\"\nreason = \"why this file may quote prohibited vocabulary\"",
        ),
    };

    let allowed = match load_static_language_allowlist() {
        Ok(entries) => entries,
        Err(violations) => return finish_policy_report(report_spec, &violations),
    };
    let forbidden = forbidden_static_terms();
    let mut violations = Vec::new();

    for path in collect_files(Path::new("."))? {
        let normalized = normalize_path(&path);
        if !should_scan_static_language_path(&allowed, &normalized) {
            continue;
        }
        let text = read_text_lossy(&path)?;
        for (line_number, line) in text.lines().enumerate() {
            let lower = line.to_ascii_lowercase();
            // A reasoned inline allow suppresses this line's forbidden terms.
            // It is finer-grained than a whole-file allowlist entry (smaller
            // bypass surface, reviewable in the diff) and must carry a reason.
            if line_has_static_language_inline_allow(&lower) {
                continue;
            }
            for term in &forbidden {
                if contains_word(&lower, term) {
                    violations.push(static_language_violation_message(
                        &normalized,
                        line_number + 1,
                        term,
                        line,
                    ));
                }
            }
        }
    }

    finish_policy_report(report_spec, &violations)
}

fn is_static_language_candidate(path: &str) -> bool {
    // Skip fixture CHANGELOG files (#2338): these contain bless reasons that
    // may legitimately reference banned words (e.g. "reword 'proven'"). They
    // are bookkeeping, not product output or source prose.
    if path.contains("/expected/CHANGELOG.md") || path == "expected/CHANGELOG.md" {
        return false;
    }
    let extensions = [
        ".md", ".rs", ".txt", ".json", ".toml", ".yml", ".yaml", ".ts", ".tsx", ".js", ".jsx",
    ];
    extensions.iter().any(|extension| path.ends_with(extension))
}

pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let pattern_parts = pattern.split('/').collect::<Vec<_>>();
    let path_parts = path.split('/').collect::<Vec<_>>();
    glob_parts_match(&pattern_parts, &path_parts)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaticLanguageMatcher {
    Path(String),
    Glob(String),
}

impl StaticLanguageMatcher {
    fn as_str(&self) -> &str {
        match self {
            StaticLanguageMatcher::Path(value) | StaticLanguageMatcher::Glob(value) => value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticLanguageAllowEntry {
    pub matcher: StaticLanguageMatcher,
    pub owner: String,
    pub reason: String,
}

impl StaticLanguageAllowEntry {
    pub fn new_path(
        path: impl Into<String>,
        owner: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            matcher: StaticLanguageMatcher::Path(path.into()),
            owner: owner.into(),
            reason: reason.into(),
        }
    }

    pub fn new_glob(
        glob: impl Into<String>,
        owner: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            matcher: StaticLanguageMatcher::Glob(glob.into()),
            owner: owner.into(),
            reason: reason.into(),
        }
    }
}

/// Canonical path used by static-language policy and change-review summaries.
pub const STATIC_LANGUAGE_ALLOWLIST_PATH: &str = ".ripr/static-language-allowlist.toml";
/// Retired path still identified when reviewing removal of a legacy allowlist.
pub const STATIC_LANGUAGE_ALLOWLIST_LEGACY_PATH: &str = ".ripr/static-language-allowlist.txt";
const STATIC_LANGUAGE_ALLOWED_GLOBS: &[&str] = &["docs/*.md", "docs/**/*.md"];

pub fn parse_static_language_allowlist(text: &str) -> (Vec<StaticLanguageAllowEntry>, Vec<String>) {
    let mut entries: Vec<StaticLanguageAllowEntry> = Vec::new();
    let mut violations = Vec::new();
    let mut schema_seen = false;
    let mut current: Option<PendingAllowEntry> = None;

    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed == "[[allow]]" {
            if let Some(pending) = current.take() {
                finalize_static_language_entry(pending, &mut entries, &mut violations);
            }
            current = Some(PendingAllowEntry::new(line_number));
            continue;
        }
        let Some((key, raw_value)) = trimmed.split_once('=') else {
            violations.push(format!(
                "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} expected `key = value`"
            ));
            continue;
        };
        let key = key.trim();
        let raw_value = raw_value.trim();
        if let Some(pending) = current.as_mut() {
            match key {
                "path" => assign_static_language_field(
                    raw_value,
                    line_number,
                    &mut violations,
                    |parsed| pending.path = Some((parsed, line_number)),
                ),
                "glob" => assign_static_language_field(
                    raw_value,
                    line_number,
                    &mut violations,
                    |parsed| pending.glob = Some((parsed, line_number)),
                ),
                "owner" => assign_static_language_field(
                    raw_value,
                    line_number,
                    &mut violations,
                    |parsed| pending.owner = Some((parsed, line_number)),
                ),
                "reason" => assign_static_language_field(
                    raw_value,
                    line_number,
                    &mut violations,
                    |parsed| pending.reason = Some((parsed, line_number)),
                ),
                _ => violations.push(format!(
                    "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} unsupported `[[allow]]` field `{key}`"
                )),
            }
        } else if key == "schema_version" {
            schema_seen = true;
            match raw_value.parse::<u32>() {
                Ok(1) => {}
                Ok(other) => violations.push(format!(
                    "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} schema_version = {other} is not supported (expected 1)"
                )),
                Err(_) => violations.push(format!(
                    "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} schema_version must be an integer literal"
                )),
            }
        } else {
            violations.push(format!(
                "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} unsupported top-level field `{key}`"
            ));
        }
    }

    if let Some(pending) = current.take() {
        finalize_static_language_entry(pending, &mut entries, &mut violations);
    }

    if !schema_seen {
        violations.push(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH} is missing required `schema_version = 1` header"
        ));
    }

    let mut seen_matchers: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &entries {
        let matcher = entry.matcher.as_str();
        if let Some(&first) = seen_matchers.get(matcher) {
            violations.push(format!(
                "{STATIC_LANGUAGE_ALLOWLIST_PATH} matcher `{matcher}` is duplicated (first declared near line {first})"
            ));
        } else {
            seen_matchers.insert(matcher, 0);
        }
    }

    (entries, violations)
}

struct PendingAllowEntry {
    block_line: usize,
    path: Option<(String, usize)>,
    glob: Option<(String, usize)>,
    owner: Option<(String, usize)>,
    reason: Option<(String, usize)>,
}

impl PendingAllowEntry {
    fn new(block_line: usize) -> Self {
        Self {
            block_line,
            path: None,
            glob: None,
            owner: None,
            reason: None,
        }
    }
}

fn assign_static_language_field<F>(
    raw_value: &str,
    line_number: usize,
    violations: &mut Vec<String>,
    mut assign: F,
) where
    F: FnMut(String),
{
    match parse_quoted_value(raw_value) {
        Ok(parsed) => assign(parsed),
        Err(message) => violations.push(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} {message}"
        )),
    }
}

fn finalize_static_language_entry(
    pending: PendingAllowEntry,
    entries: &mut Vec<StaticLanguageAllowEntry>,
    violations: &mut Vec<String>,
) {
    let block_line = pending.block_line;
    let path_value = pending.path;
    let glob_value = pending.glob;
    let owner_value = pending.owner;
    let reason_value = pending.reason;

    let matcher = match (path_value, glob_value) {
        (Some((path, line)), None) => match validate_static_language_path(&path, line) {
            Ok(()) => Some(StaticLanguageMatcher::Path(path)),
            Err(message) => {
                violations.push(message);
                None
            }
        },
        (None, Some((glob, line))) => match validate_static_language_glob(&glob, line) {
            Ok(()) => Some(StaticLanguageMatcher::Glob(glob)),
            Err(message) => {
                violations.push(message);
                None
            }
        },
        (Some(_), Some(_)) => {
            violations.push(format!(
                "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{block_line} `[[allow]]` entry has both `path` and `glob`; declare exactly one"
            ));
            None
        }
        (None, None) => {
            violations.push(format!(
                "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{block_line} `[[allow]]` entry must declare either `path` or `glob`"
            ));
            None
        }
    };

    let owner = match owner_value {
        Some((value, line)) => {
            if value.trim().is_empty() {
                violations.push(format!(
                    "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line} `owner` is blank; name a responsible team or maintainer"
                ));
                None
            } else {
                Some(value)
            }
        }
        None => {
            violations.push(format!(
                "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{block_line} `[[allow]]` entry is missing required `owner`"
            ));
            None
        }
    };

    let reason = match reason_value {
        Some((value, line)) => {
            if value.trim().is_empty() {
                violations.push(format!(
                    "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line} `reason` is blank; explain why this matcher is exempt"
                ));
                None
            } else {
                Some(value)
            }
        }
        None => {
            violations.push(format!(
                "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{block_line} `[[allow]]` entry is missing required `reason`"
            ));
            None
        }
    };

    if let (Some(matcher), Some(owner), Some(reason)) = (matcher, owner, reason) {
        entries.push(StaticLanguageAllowEntry {
            matcher,
            owner,
            reason,
        });
    }
}

fn validate_static_language_path(path: &str, line_number: usize) -> Result<(), String> {
    if path.is_empty() {
        return Err(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} `path` is empty"
        ));
    }
    if path.contains('\\') {
        return Err(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} `path` `{path}` uses backslashes; use `/` separators"
        ));
    }
    if is_absolute_path_like(path) {
        return Err(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} `path` `{path}` is absolute; entries must be repository-relative"
        ));
    }
    if path.contains('*') || path.contains('?') {
        return Err(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} `path` `{path}` contains glob characters; use `glob = ...` instead"
        ));
    }
    Ok(())
}

fn validate_static_language_glob(glob: &str, line_number: usize) -> Result<(), String> {
    if glob.is_empty() {
        return Err(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} `glob` is empty"
        ));
    }
    if glob.contains('\\') {
        return Err(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} `glob` `{glob}` uses backslashes; use `/` separators"
        ));
    }
    if is_absolute_path_like(glob) {
        return Err(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} `glob` `{glob}` is absolute; entries must be repository-relative"
        ));
    }
    if !STATIC_LANGUAGE_ALLOWED_GLOBS.contains(&glob) {
        return Err(format!(
            "{STATIC_LANGUAGE_ALLOWLIST_PATH}:{line_number} `glob` `{glob}` is not in the scoped set; current allowed globs: {}",
            STATIC_LANGUAGE_ALLOWED_GLOBS.join(", ")
        ));
    }
    Ok(())
}

pub fn is_absolute_path_like(value: &str) -> bool {
    if value.starts_with('/') {
        return true;
    }
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()
}

fn load_static_language_allowlist() -> Result<Vec<StaticLanguageAllowEntry>, Vec<String>> {
    if Path::new(STATIC_LANGUAGE_ALLOWLIST_LEGACY_PATH).exists() {
        return Err(vec![format!(
            "{STATIC_LANGUAGE_ALLOWLIST_LEGACY_PATH} still exists; the static-language allowlist moved to {STATIC_LANGUAGE_ALLOWLIST_PATH}. Delete the legacy `.txt` file to avoid split-brain policy."
        )]);
    }
    let path = Path::new(STATIC_LANGUAGE_ALLOWLIST_PATH);
    let text = read_text_lossy(path).map_err(|err| vec![err])?;
    let (entries, mut violations) = parse_static_language_allowlist(&text);
    for entry in &entries {
        if let StaticLanguageMatcher::Path(value) = &entry.matcher
            && !Path::new(value).exists()
        {
            violations.push(format!(
                "{STATIC_LANGUAGE_ALLOWLIST_PATH} matcher `{value}` does not exist on disk"
            ));
        }
    }
    if violations.is_empty() {
        Ok(entries)
    } else {
        Err(violations)
    }
}

pub fn static_language_allowlist_covers(
    allowlist: &[StaticLanguageAllowEntry],
    path: &str,
) -> bool {
    allowlist.iter().any(|entry| match &entry.matcher {
        StaticLanguageMatcher::Path(value) => value == path,
        StaticLanguageMatcher::Glob(value) => glob_matches(value, path),
    })
}

pub fn should_scan_static_language_path(
    allowlist: &[StaticLanguageAllowEntry],
    path: &str,
) -> bool {
    is_static_language_candidate(path) && !static_language_allowlist_covers(allowlist, path)
}

fn glob_parts_match(pattern: &[&str], path: &[&str]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }
    if pattern[0] == "**" {
        return glob_parts_match(&pattern[1..], path)
            || (!path.is_empty() && glob_parts_match(pattern, &path[1..]));
    }
    if path.is_empty() {
        return false;
    }
    segment_matches(pattern[0], path[0]) && glob_parts_match(&pattern[1..], &path[1..])
}

fn segment_matches(pattern: &str, value: &str) -> bool {
    let pattern_chars = pattern.chars().collect::<Vec<_>>();
    let value_chars = value.chars().collect::<Vec<_>>();
    segment_parts_match(&pattern_chars, &value_chars)
}

fn segment_parts_match(pattern: &[char], value: &[char]) -> bool {
    if pattern.is_empty() {
        return value.is_empty();
    }
    if pattern[0] == '*' {
        return segment_parts_match(&pattern[1..], value)
            || (!value.is_empty() && segment_parts_match(pattern, &value[1..]));
    }
    !value.is_empty() && pattern[0] == value[0] && segment_parts_match(&pattern[1..], &value[1..])
}

pub fn forbidden_static_terms() -> Vec<String> {
    ["killed", "survived", "untested", "proven", "adequate"]
        .iter()
        .map(|value| value.to_string())
        .collect()
}

/// Inline marker that suppresses static-language violations for a single line —
/// finer-grained than a whole-file allowlist entry. It MUST be followed by a
/// reason so the suppression is reviewable and not a silent drive-by:
///   `<comment-prefix> ripr-allow: static-language: <reason>`
const STATIC_LANGUAGE_INLINE_ALLOW_MARKER: &str = "ripr-allow: static-language:";

/// True when the (already-lowercased) line carries the inline-allow marker
/// followed by a non-empty reason. A bare marker with no reason does NOT
/// suppress, so an intentional allow always records why.
pub fn line_has_static_language_inline_allow(lower_line: &str) -> bool {
    match lower_line.find(STATIC_LANGUAGE_INLINE_ALLOW_MARKER) {
        Some(index) => {
            let after = &lower_line[index + STATIC_LANGUAGE_INLINE_ALLOW_MARKER.len()..];
            !after.trim().is_empty()
        }
        None => false,
    }
}

/// A plain-English synonym hint for a prohibited static-language term, used to
/// speed fixes when the term appears in prose/comments rather than analyzer
/// output. The gate scans all tracked prose, not only output strings, so a hit
/// is often an innocent English word that just needs a neutral synonym.
fn static_language_synonym_hint(term: &str) -> &'static str {
    match term {
        "killed" => "removed/terminated",
        "survived" => "persisted/remained",
        "untested" => "unexercised/uncovered",
        "proven" => "demonstrated/established",
        "adequate" => "sufficient/enough",
        _ => "a neutral synonym",
    }
}

/// Build an actionable static-language violation: `path:line`, the offending
/// snippet, and a fix hint. The hint names the common confusion — the gate
/// scans all tracked prose, not just analyzer output — so a hit in a comment or
/// doc is fixed with a plain synonym, while a hit in real output must use the
/// approved exposure vocabulary.
pub fn static_language_violation_message(
    path: &str,
    line_number: usize,
    term: &str,
    line: &str,
) -> String {
    let trimmed = line.trim();
    let snippet = if trimmed.chars().count() > 80 {
        let mut shortened: String = trimmed.chars().take(77).collect();
        shortened.push_str("...");
        shortened
    } else {
        trimmed.to_string()
    };
    let hint = static_language_synonym_hint(term);
    format!(
        "{path}:{line_number} prohibited static-language term `{term}` in `{snippet}` \
— this gate scans all tracked prose, not just analyzer output. In output, use the \
approved exposure vocabulary (exposed/weakly_exposed/reachable_unrevealed/no_static_path/\
infection_unknown/propagation_unknown/static_unknown). In comments or docs, use a plain \
synonym (e.g. {hint}). To intentionally allow this line, append \
`{STATIC_LANGUAGE_INLINE_ALLOW_MARKER} <reason>`."
    )
}

fn parse_quoted_value(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('"') || !trimmed.ends_with('"') {
        return Err(format!("expected quoted string, got `{trimmed}`"));
    }
    Ok(trimmed[1..trimmed.len() - 1].to_string())
}

pub(crate) fn contains_word(text: &str, word: &str) -> bool {
    let mut start = 0usize;
    while let Some(offset) = text[start..].find(word) {
        let idx = start + offset;
        let before = text[..idx].chars().next_back();
        let after = text[idx + word.len()..].chars().next();
        if !is_word_char(before) && !is_word_char(after) {
            return true;
        }
        start = idx + word.len();
    }
    false
}

fn is_word_char(value: Option<char>) -> bool {
    value
        .map(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        .unwrap_or(false)
}
