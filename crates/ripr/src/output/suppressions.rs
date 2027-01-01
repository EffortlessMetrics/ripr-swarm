//! Private suppressions loader for badge counting.
//!
//! `.ripr/suppressions.toml` declares accepted exceptions for static
//! findings the team has agreed to carry as known debt. Suppressed
//! findings remain visible in detailed reports — they only shift from
//! the unsuppressed badge bucket into the suppressed bucket. Every
//! entry requires `owner` and `reason`; `expires` is optional but
//! encouraged to prevent green-forever debt.
//!
//! This module is the policy substrate; it does not render anything
//! itself. The badge module consumes the parsed entries and threads
//! suppressed/expired counts into `BadgeSummary`.
//!
//! Expired entries do **not** apply (the underlying finding stays
//! unsuppressed) and surface as warnings on the badge so silently
//! "green forever" suppressions are impossible.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuppressionKind {
    /// Suppresses a static exposure-gap finding by `finding_id`.
    ExposureGap,
    /// Suppresses a test-efficiency entry by `(test, path)`.
    TestEfficiency,
}

impl SuppressionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SuppressionKind::ExposureGap => "exposure_gap",
            SuppressionKind::TestEfficiency => "test_efficiency",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "exposure_gap" => Some(Self::ExposureGap),
            "test_efficiency" => Some(Self::TestEfficiency),
            _ => None,
        }
    }

    pub fn supported() -> &'static [&'static str] {
        &["exposure_gap", "test_efficiency"]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuppressionEntry {
    pub kind: SuppressionKind,
    /// Required when `kind == ExposureGap`.
    pub finding_id: Option<String>,
    /// Required when `kind == TestEfficiency`.
    pub test: Option<String>,
    /// Optional path narrowing for `test_efficiency` selectors. For
    /// `exposure_gap` it is a root-relative path glob, or the exact
    /// root-relative file when `function` is set.
    pub path: Option<String>,
    /// Owner-scoped `exposure_gap` selector (#13895): the owning function's
    /// name exactly as the finding's owner symbol carries it after the file
    /// (`retry_allowed`, `impl Retry::allowed`, `inner_mod::helper`). Requires
    /// `path`. Survives expression edits because it ignores `finding_id`.
    pub function: Option<String>,
    pub reason: String,
    pub owner: String,
    /// ISO-8601 `YYYY-MM-DD` date string, validated at parse time.
    pub expires: Option<String>,
    /// Optional reviewed scope metadata for policy-health reports.
    pub scope: Option<String>,
    /// ISO-8601 `YYYY-MM-DD` date string, validated at parse time.
    pub created_at: Option<String>,
    /// ISO-8601 `YYYY-MM-DD` date string, validated at parse time.
    pub last_seen: Option<String>,
    /// ISO-8601 `YYYY-MM-DD` date string, validated at parse time.
    pub review_by: Option<String>,
    /// Expected suppression visibility, such as `suppressed_visible`.
    pub expected_visibility: Option<String>,
    /// Static evidence class covered by this durable exception.
    pub static_class: Option<String>,
    /// Optional language metadata for preview-adapter policy boundaries.
    pub language: Option<String>,
    /// Optional language status, such as `preview`.
    pub language_status: Option<String>,
    pub block_line: usize,
}

pub const SUPPRESSIONS_PATH: &str = ".ripr/suppressions.toml";

/// The seven conservative static exposure labels, mirrored from
/// `domain::ExposureClass::as_str`. A parity test
/// (`exposure_class_labels_match_domain_contract`) pins the mirror so the
/// two lists cannot drift.
const EXPOSURE_CLASS_LABELS: [&str; 7] = [
    "exposed",
    "weakly_exposed",
    "reachable_unrevealed",
    "no_static_path",
    "infection_unknown",
    "propagation_unknown",
    "static_unknown",
];

/// Pure parser. Returns the parsed entries plus a list of structural
/// violations. Mirrors the validation style of
/// `parse_test_intent_manifest` and `parse_static_language_allowlist` in
/// `xtask`: every required field is checked, blank values are rejected,
/// unknown fields fail loudly, and absolute / backslash paths are
/// rejected so the file stays portable across machines.
pub fn parse_suppressions_manifest(text: &str) -> (Vec<SuppressionEntry>, Vec<String>) {
    let mut entries: Vec<SuppressionEntry> = Vec::new();
    let mut violations = Vec::new();
    let mut schema_line = None;
    let mut current: Option<PendingSuppression> = None;
    let mut in_unknown_table = false;

    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            if let Some(pending) = current.take() {
                finalize_suppression(pending, &mut entries, &mut violations);
            }
            if is_suppressions_entry_header(trimmed) {
                in_unknown_table = false;
                current = Some(PendingSuppression::new(line_number));
            } else {
                // The header already fails the load. Its keys are not
                // top-level (TOML scopes them to that table), so reporting
                // each one as an unsupported top-level field would bury the
                // one real mistake under a cascade (#15252).
                in_unknown_table = true;
                violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line_number} unsupported table header `{trimmed}`; each entry starts with `[[suppressions]]`{}",
                    entry_header_hint(trimmed)
                ));
            }
            continue;
        }
        let Some((key, raw)) = trimmed.split_once('=') else {
            violations.push(format!(
                "{SUPPRESSIONS_PATH}:{line_number} expected `key = value`"
            ));
            continue;
        };
        if in_unknown_table {
            continue;
        }
        let key = key.trim();
        let raw = raw.trim();
        if let Some(pending) = current.as_mut() {
            if let Some(first_line) = pending.field_lines.get(key) {
                violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line_number} duplicate `[[suppressions]]` field `{key}` (first declared at line {first_line})"
                ));
                continue;
            }
            pending.field_lines.insert(key.to_string(), line_number);
            match key {
                "kind" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.kind = Some((parsed, line_number));
                }),
                "finding_id" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.finding_id = Some((parsed, line_number));
                }),
                "test" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.test = Some((parsed, line_number));
                }),
                "path" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.path = Some((parsed, line_number));
                }),
                "function" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.function = Some((parsed, line_number));
                }),
                "reason" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.reason = Some((parsed, line_number));
                }),
                "owner" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.owner = Some((parsed, line_number));
                }),
                "expires" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.expires = Some((parsed, line_number));
                }),
                "scope" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.scope = Some((parsed, line_number));
                }),
                "created_at" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.created_at = Some((parsed, line_number));
                }),
                "last_seen" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.last_seen = Some((parsed, line_number));
                }),
                "review_by" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.review_by = Some((parsed, line_number));
                }),
                "expected_visibility" => {
                    assign_field(raw, line_number, &mut violations, |parsed| {
                        pending.expected_visibility = Some((parsed, line_number));
                    });
                }
                "static_class" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.static_class = Some((parsed, line_number));
                }),
                "language" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.language = Some((parsed, line_number));
                }),
                "language_status" => assign_field(raw, line_number, &mut violations, |parsed| {
                    pending.language_status = Some((parsed, line_number));
                }),
                _ => violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line_number} unsupported `[[suppressions]]` field `{key}`{}",
                    spelling_hint(key, ENTRY_FIELDS)
                )),
            }
        } else if key == "schema_version" {
            if let Some(first_line) = schema_line {
                violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line_number} duplicate top-level field `schema_version` (first declared at line {first_line})"
                ));
                continue;
            }
            schema_line = Some(line_number);
            match raw.parse::<u32>() {
                Ok(1) => {}
                Ok(other) => violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line_number} schema_version = {other} is not supported (expected 1)"
                )),
                Err(_) => violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line_number} schema_version must be an integer literal"
                )),
            }
        } else {
            violations.push(format!(
                "{SUPPRESSIONS_PATH}:{line_number} unsupported top-level field `{key}`{}",
                top_level_field_hint(key)
            ));
        }
    }

    if let Some(pending) = current.take() {
        finalize_suppression(pending, &mut entries, &mut violations);
    }

    if schema_line.is_none() {
        violations.push(format!(
            "{SUPPRESSIONS_PATH} is missing required `schema_version = 1` header"
        ));
    }

    let mut seen_exposure: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut seen_te: std::collections::BTreeSet<(String, Option<String>)> =
        std::collections::BTreeSet::new();
    let mut seen_function: std::collections::BTreeSet<(String, String)> =
        std::collections::BTreeSet::new();
    for entry in &entries {
        match entry.kind {
            SuppressionKind::ExposureGap => {
                if let (Some(path), Some(function)) = (&entry.path, &entry.function)
                    && !seen_function.insert((path.clone(), function.clone()))
                {
                    violations.push(format!(
                        "{SUPPRESSIONS_PATH} duplicate selector function `{function}` at `{path}` (declared near line {})",
                        entry.block_line
                    ));
                }
                if let Some(id) = &entry.finding_id
                    && !seen_exposure.insert(id.clone())
                {
                    violations.push(format!(
                        "{SUPPRESSIONS_PATH} duplicate selector finding_id `{id}` (declared near line {})",
                        entry.block_line
                    ));
                }
            }
            SuppressionKind::TestEfficiency => {
                if let Some(test) = &entry.test {
                    let key = (test.clone(), entry.path.clone());
                    if !seen_te.insert(key) {
                        let location = match &entry.path {
                            Some(p) => format!("`{}` at `{}`", test, p),
                            None => format!("`{}`", test),
                        };
                        violations.push(format!(
                            "{SUPPRESSIONS_PATH} duplicate selector {location} (declared near line {})",
                            entry.block_line
                        ));
                    }
                }
            }
        }
    }

    (entries, violations)
}

struct PendingSuppression {
    block_line: usize,
    // Track assignments, including malformed ones, before parsing their values.
    // A later valid value must not erase an earlier duplicate or invalid value.
    field_lines: std::collections::BTreeMap<String, usize>,
    kind: Option<(String, usize)>,
    finding_id: Option<(String, usize)>,
    test: Option<(String, usize)>,
    path: Option<(String, usize)>,
    function: Option<(String, usize)>,
    reason: Option<(String, usize)>,
    owner: Option<(String, usize)>,
    expires: Option<(String, usize)>,
    scope: Option<(String, usize)>,
    created_at: Option<(String, usize)>,
    last_seen: Option<(String, usize)>,
    review_by: Option<(String, usize)>,
    expected_visibility: Option<(String, usize)>,
    static_class: Option<(String, usize)>,
    language: Option<(String, usize)>,
    language_status: Option<(String, usize)>,
}

impl PendingSuppression {
    fn new(block_line: usize) -> Self {
        Self {
            block_line,
            field_lines: std::collections::BTreeMap::new(),
            kind: None,
            finding_id: None,
            test: None,
            path: None,
            function: None,
            reason: None,
            owner: None,
            expires: None,
            scope: None,
            created_at: None,
            last_seen: None,
            review_by: None,
            expected_visibility: None,
            static_class: None,
            language: None,
            language_status: None,
        }
    }
}

/// Every field a `[[suppressions]]` entry accepts, for near-miss hints only.
/// The parser's match arms above are the authority; a test checks that each
/// name listed here is accepted (an omitted one only loses its hint).
const ENTRY_FIELDS: &[&str] = &[
    "kind",
    "finding_id",
    "test",
    "path",
    "function",
    "reason",
    "owner",
    "expires",
    "scope",
    "created_at",
    "last_seen",
    "review_by",
    "expected_visibility",
    "static_class",
    "language",
    "language_status",
];

/// `[[suppressions]]`, also with TOML's optional inner spaces
/// (`[[ suppressions ]]`) or a trailing comment.
fn is_suppressions_entry_header(trimmed: &str) -> bool {
    table_header_parts(trimmed)
        .is_some_and(|(array, name, rest)| array && name == "suppressions" && is_comment_tail(rest))
}

/// `(is_array_header, table_name, text_after_the_closing_brackets)`.
fn table_header_parts(trimmed: &str) -> Option<(bool, &str, &str)> {
    if let Some(inner) = trimmed.strip_prefix("[[") {
        let (name, rest) = inner.split_once("]]")?;
        return Some((true, name.trim(), rest.trim()));
    }
    let inner = trimmed.strip_prefix('[')?;
    let (name, rest) = inner.split_once(']')?;
    Some((false, name.trim(), rest.trim()))
}

fn is_comment_tail(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with('#')
}

/// Names the one valid header when the rejected one is a near miss of it:
/// a single-bracket `[suppressions]`, or a misspelled table name.
fn entry_header_hint(trimmed: &str) -> &'static str {
    let near = table_header_parts(trimmed)
        .is_some_and(|(_, name, _)| crate::config::did_you_mean(name, &["suppressions"]).is_some());
    if near {
        " (did you mean `[[suppressions]]`?)"
    } else {
        ""
    }
}

fn spelling_hint(value: &str, candidates: &[&str]) -> String {
    crate::config::did_you_mean(value, candidates)
        .map(|nearest| format!(" (did you mean `{nearest}`?)"))
        .unwrap_or_default()
}

/// An entry field written before any `[[suppressions]]` header is a missing
/// header, not a misspelling.
fn top_level_field_hint(key: &str) -> String {
    if ENTRY_FIELDS.contains(&key) {
        "; it belongs inside a `[[suppressions]]` entry".to_string()
    } else {
        spelling_hint(key, &["schema_version"])
    }
}

fn assign_field<F>(raw: &str, line_number: usize, violations: &mut Vec<String>, mut assign: F)
where
    F: FnMut(String),
{
    match parse_quoted_value(raw) {
        Ok(parsed) => assign(parsed),
        Err(message) => violations.push(format!("{SUPPRESSIONS_PATH}:{line_number} {message}")),
    }
}

fn parse_quoted_value(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('"') || !trimmed.ends_with('"') {
        return Err(format!(
            "expected quoted string, got `{trimmed}`; edit the file to fix it, then rerun"
        ));
    }
    Ok(trimmed[1..trimmed.len() - 1].to_string())
}

fn finalize_suppression(
    pending: PendingSuppression,
    entries: &mut Vec<SuppressionEntry>,
    violations: &mut Vec<String>,
) {
    let block_line = pending.block_line;

    let kind = match pending.kind {
        Some((value, line)) => match SuppressionKind::from_str(&value) {
            Some(kind) => Some(kind),
            None => {
                violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line} unsupported kind `{value}`; supported: {}{}",
                    SuppressionKind::supported().join(", "),
                    spelling_hint(&value, SuppressionKind::supported())
                ));
                None
            }
        },
        None => {
            violations.push(format!(
                "{SUPPRESSIONS_PATH}:{block_line} `[[suppressions]]` entry is missing required `kind`"
            ));
            None
        }
    };

    let owner = match pending.owner {
        Some((value, line)) => {
            if value.trim().is_empty() {
                violations.push(format!("{SUPPRESSIONS_PATH}:{line} `owner` is blank"));
                None
            } else {
                Some(value)
            }
        }
        None => {
            violations.push(format!(
                "{SUPPRESSIONS_PATH}:{block_line} `[[suppressions]]` entry is missing required `owner`"
            ));
            None
        }
    };

    let reason = match pending.reason {
        Some((value, line)) => {
            if value.trim().is_empty() {
                violations.push(format!("{SUPPRESSIONS_PATH}:{line} `reason` is blank"));
                None
            } else {
                Some(value)
            }
        }
        None => {
            violations.push(format!(
                "{SUPPRESSIONS_PATH}:{block_line} `[[suppressions]]` entry is missing required `reason`"
            ));
            None
        }
    };

    // path validation (when present): repo-relative, no backslash. Glob
    // metacharacters (`*`, `**`, `?`) are allowed: `exposure_gap` entries may
    // select findings by path glob (#1441).
    let path = match pending.path {
        Some((value, line)) => {
            if value.trim().is_empty() {
                violations.push(format!("{SUPPRESSIONS_PATH}:{line} `path` is empty"));
                None
            } else if value.contains('\\') {
                violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line} `path` `{value}` uses backslashes; use `/` separators"
                ));
                None
            } else if is_absolute_path(&value) {
                violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line} `path` `{value}` is absolute; entries must be repository-relative"
                ));
                None
            } else {
                Some(value)
            }
        }
        None => None,
    };

    // date validation (when present): YYYY-MM-DD literal.
    let expires = validate_optional_date("expires", pending.expires, violations);
    let created_at = validate_optional_date("created_at", pending.created_at, violations);
    let last_seen = validate_optional_date("last_seen", pending.last_seen, violations);
    let review_by = validate_optional_date("review_by", pending.review_by, violations);

    let finding_id = non_blank_selector("finding_id", pending.finding_id, violations);
    let test = non_blank_selector("test", pending.test, violations);
    let function = non_blank_selector("function", pending.function, violations);
    let static_class = pending.static_class;

    if let Some(kind) = kind {
        match kind {
            SuppressionKind::ExposureGap => {
                if finding_id.is_none() && path.is_none() {
                    violations.push(format!(
                        "{SUPPRESSIONS_PATH}:{block_line} `kind = \"exposure_gap\"` requires `finding_id`, a `path` glob, or `path` + `function`"
                    ));
                    return;
                }
                if let Some(function) = &function {
                    let Some(path) = &path else {
                        violations.push(format!(
                            "{SUPPRESSIONS_PATH}:{block_line} `function` requires `path` (the exact root-relative file that declares it)"
                        ));
                        return;
                    };
                    if finding_id.is_some() {
                        violations.push(format!(
                            "{SUPPRESSIONS_PATH}:{block_line} `function` cannot be combined with `finding_id`; use `finding_id` alone, or `path` + `function`"
                        ));
                        return;
                    }
                    if path.contains(['*', '?', '[']) {
                        violations.push(format!(
                            "{SUPPRESSIONS_PATH}:{block_line} `function` selects by exact file, so `path` `{path}` must not be a glob"
                        ));
                        return;
                    }
                    // The owner match is an exact compare against the
                    // normalized root-relative path, so a `./` or `..`
                    // segment would silently match nothing.
                    if path.starts_with("./")
                        || path
                            .split('/')
                            .any(|segment| segment == "." || segment == "..")
                    {
                        violations.push(format!(
                            "{SUPPRESSIONS_PATH}:{block_line} `function` selects by exact file, so `path` `{path}` must be a plain root-relative path without `.` or `..` segments, for example `src/retry.rs`. See the finding's `canonical_gap.file` in `ripr check --format json` and use the literal repository-relative filename if escaped. A filename containing a literal backslash cannot use `path` + `function`, even on Unix. To suppress the finding, use its current `finding_id`."
                        ));
                        return;
                    }
                    if is_ambiguous_owner_function(function) {
                        violations.push(format!(
                            "{SUPPRESSIONS_PATH}:{block_line} `function` `{function}` names a line-disambiguated duplicate owner; rename or merge the duplicate functions so the owner is unambiguous"
                        ));
                        return;
                    }
                }
                if test.is_some() {
                    violations.push(format!(
                        "{SUPPRESSIONS_PATH}:{block_line} `kind = \"exposure_gap\"` does not accept `test`"
                    ));
                    return;
                }
                // Path-glob selectors (#1441) may narrow by `static_class`;
                // the narrowing value must be a real exposure class so a typo
                // cannot silently suppress nothing.
                if finding_id.is_none()
                    && let Some((value, line)) = &static_class
                    && !EXPOSURE_CLASS_LABELS.contains(&value.as_str())
                {
                    violations.push(format!(
                        "{SUPPRESSIONS_PATH}:{line} `static_class` `{value}` is not a known exposure class; expected one of: {}",
                        EXPOSURE_CLASS_LABELS.join(", ")
                    ));
                    return;
                }
            }
            SuppressionKind::TestEfficiency => {
                if test.is_none() {
                    violations.push(format!(
                        "{SUPPRESSIONS_PATH}:{block_line} `kind = \"test_efficiency\"` requires `test`"
                    ));
                    return;
                }
                if function.is_some() {
                    violations.push(format!(
                        "{SUPPRESSIONS_PATH}:{block_line} `kind = \"test_efficiency\"` does not accept `function`"
                    ));
                    return;
                }
                if finding_id.is_some() {
                    violations.push(format!(
                        "{SUPPRESSIONS_PATH}:{block_line} `kind = \"test_efficiency\"` does not accept `finding_id`"
                    ));
                    return;
                }
            }
        }
        if let (Some(owner), Some(reason)) = (owner, reason) {
            entries.push(SuppressionEntry {
                kind,
                finding_id,
                test,
                path,
                function,
                reason,
                owner,
                expires,
                scope: pending.scope.map(|(value, _)| value),
                created_at,
                last_seen,
                review_by,
                expected_visibility: pending.expected_visibility.map(|(value, _)| value),
                static_class: static_class.map(|(value, _)| value),
                language: pending.language.map(|(value, _)| value),
                language_status: pending.language_status.map(|(value, _)| value),
                block_line,
            });
        }
    }
}

fn validate_optional_date(
    field: &str,
    raw: Option<(String, usize)>,
    violations: &mut Vec<String>,
) -> Option<String> {
    match raw {
        Some((value, line)) => {
            if !is_iso_date(&value) {
                violations.push(format!(
                    "{SUPPRESSIONS_PATH}:{line} `{field}` `{value}` {}",
                    iso_date_problem(&value)
                ));
                None
            } else {
                Some(value)
            }
        }
        None => None,
    }
}

fn non_blank_selector(
    field: &str,
    raw: Option<(String, usize)>,
    violations: &mut Vec<String>,
) -> Option<String> {
    match raw {
        Some((value, line)) => {
            if value.trim().is_empty() {
                violations.push(format!("{SUPPRESSIONS_PATH}:{line} `{field}` is blank"));
                None
            } else {
                Some(value)
            }
        }
        None => None,
    }
}

fn is_absolute_path(value: &str) -> bool {
    if value.starts_with('/') {
        return true;
    }
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()
}

/// The year, month and day of a value shaped exactly `YYYY-MM-DD`, with no
/// range check.
fn iso_date_parts(value: &str) -> Option<(u32, u32, u32)> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let number = |digits: &[u8]| -> Option<u32> {
        digits.iter().try_fold(0u32, |acc, byte| {
            byte.is_ascii_digit()
                .then(|| acc * 10 + u32::from(byte - b'0'))
        })
    };
    Some((
        number(&bytes[..4])?,
        number(&bytes[5..7])?,
        number(&bytes[8..10])?,
    ))
}

/// Days in `month` (1 to 12) of `year` in the Gregorian calendar.
fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 31,
    }
}

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// True iff `value` is exactly `YYYY-MM-DD` and names a day the calendar has
/// (#20604): `2027-02-30` is refused, where a day of 1 to 31 used to pass in
/// any month.
pub fn is_iso_date(value: &str) -> bool {
    iso_date_parts(value).is_some_and(|(year, month, day)| {
        (1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day)
    })
}

/// Why [`is_iso_date`] refuses `value`, as the tail of a message that has
/// already named the field and the value: the wrong shape, or the right
/// shape for a day its month does not have. The text is built from numbers
/// and fixed month names only.
pub(crate) fn iso_date_problem(value: &str) -> String {
    match iso_date_parts(value) {
        Some((year, month, day))
            if (1..=12).contains(&month) && day <= 31 && day > days_in_month(year, month) =>
        {
            format!(
                "is not a calendar date: {} {year:04} has {} days",
                MONTH_NAMES[(month - 1) as usize],
                days_in_month(year, month)
            )
        }
        _ => "is not in YYYY-MM-DD format".to_string(),
    }
}

/// Read a root-relative suppressions manifest that the checkout itself
/// controls, shared by every loader of it (`check`, `config validate`,
/// `policy suppression-health`). `Ok(None)` when nothing is there.
///
/// A link inside the checkout can point anywhere, and the parser echoes the
/// keys of whatever it reads, so the manifest goes through the root-contained
/// reader: a manifest that resolves outside the root (through the file or any
/// parent directory) is refused before reading, naming only the configured
/// path, and a FIFO cannot block the run (#15546).
pub(crate) fn read_root_manifest(
    root: &Path,
    relative_path: &Path,
) -> Result<Option<String>, String> {
    crate::bounded_input::read_root_metadata_toml(root, relative_path, "suppressions manifest")
}

/// Loads suppressions relative to the analyzed workspace root. Returns
/// an empty list when the file does not exist (the normal case for
/// projects with no accepted debt). Parse violations are returned via
/// `Err` so the orchestrator can surface them through the existing
/// badge-rendering error path.
///
/// Production reads the repository-controlled policy through the confined
/// wrapper in `suppressions_confined.rs`; this unconfined form is kept for
/// the unix audit control that pins `read_root_manifest`'s refusal messages.
#[cfg(all(test, unix))]
pub fn load_suppressions_for_root_at(
    root: &Path,
    relative_path: &Path,
) -> Result<Vec<SuppressionEntry>, Vec<String>> {
    let Some(text) = read_root_manifest(root, relative_path).map_err(|err| vec![err])? else {
        return Ok(Vec::new());
    };
    let (entries, violations) = parse_suppressions_manifest(&text);
    if violations.is_empty() {
        Ok(entries)
    } else {
        // Config may select another root-relative file. Rename only the
        // parser's location prefix, preserving values and declaration lines.
        let display = crate::output::path::human_path(relative_path);
        Err(violations
            .into_iter()
            .map(|violation| violation.replacen(SUPPRESSIONS_PATH, &display, 1))
            .collect())
    }
}

/// Today's UTC date in `YYYY-MM-DD` form. Pure-time helper used at the
/// boundary; tests pass synthetic values directly through
/// [`apply_exposure_suppressions`] / [`apply_test_efficiency_suppressions`].
pub fn current_iso_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days_since_epoch = (secs / 86_400) as i64;
    let (y, m, d) = days_to_civil_date(days_since_epoch);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Converts days since 1970-01-01 to a civil `(year, month, day)`.
/// Standard algorithm (Howard Hinnant); good for any `i64` day input.
fn days_to_civil_date(days_since_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i32 + (era * 400) as i32;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    #[expect(
        clippy::cast_sign_loss,
        reason = "Howard Hinnant civil-date algorithm guarantees 1..=31 for d and 1..=12 for m_raw."
    )]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m_raw = if mp < 10 { mp + 3 } else { mp - 9 };
    #[expect(
        clippy::cast_sign_loss,
        reason = "m_raw is in 1..=12 by construction (mp in 0..=11)."
    )]
    let m = m_raw as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// True if `expires` is set and lexicographically before `today` (strict).
/// Returns `false` for `None` (no expiry → always valid).
pub fn is_expired(expires: Option<&str>, today: &str) -> bool {
    match expires {
        Some(e) => today > e,
        None => false,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SuppressionApplication {
    /// finding_id strings whose entries are actively suppressed.
    pub suppressed_findings: std::collections::BTreeSet<String>,
    /// `(test_name, path)` pairs whose entries are actively suppressed
    /// for the test-efficiency badge surface.
    pub suppressed_tests: std::collections::BTreeSet<(String, Option<String>)>,
    /// Warnings — currently expired suppressions and unmatched selectors.
    pub warnings: Vec<String>,
}

/// Root-relative `/`-separated finding path for suppression matching.
/// Finding locations may be emitted root-joined (for example, `./src/lib.rs`
/// for `--root .`); policy globs are written root-relative (`src/**`).
/// Only the platform's own separator becomes `/` (#16271): on Unix a `\` is
/// an ordinary filename character, so a file named `a\b.rs` must not match a
/// `src/a/**` glob, matching the distinct URI SARIF publishes for it.
pub(crate) fn root_relative_finding_path(root: &Path, file: &Path) -> String {
    let relative = file.strip_prefix(root).unwrap_or(file);
    native_separators_to_slash(&relative.display().to_string(), std::path::MAIN_SEPARATOR)
}

/// `display` with `separator` rewritten to `/` (a no-op where the separator
/// already is `/`), then any leading `./` dropped, so a Windows `.\src\x.rs`
/// and a Unix `./src/x.rs` both become `src/x.rs`. Split out so both
/// platforms' rules are testable anywhere.
fn native_separators_to_slash(display: &str, separator: char) -> String {
    let slashed = if separator == '/' {
        display.to_string()
    } else {
        display.replace(separator, "/")
    };
    slashed.trim_start_matches("./").to_string()
}

/// Applies exact-ID exposure-gap suppressions against a slice of finding ids
/// that the caller already considered "candidate exposure gaps" (i.e. the
/// classes counted by `ripr_badge_summary`). Path/static-class selectors use
/// [`apply_check_suppressions`] so the badge and explicit check policy share
/// one matcher. Unmatched selectors and expired entries surface as warnings;
/// expired entries are not applied so they cannot silently keep the badge
/// green.
#[cfg(test)]
pub fn apply_exposure_suppressions(
    candidate_finding_ids: &[String],
    suppressions: &[SuppressionEntry],
    today: &str,
) -> SuppressionApplication {
    let mut app = SuppressionApplication::default();
    let candidate_set: std::collections::BTreeSet<&str> =
        candidate_finding_ids.iter().map(String::as_str).collect();

    for entry in suppressions
        .iter()
        .filter(|e| e.kind == SuppressionKind::ExposureGap)
    {
        let Some(id) = &entry.finding_id else {
            continue;
        };
        if is_expired(entry.expires.as_deref(), today) {
            app.warnings.push(format!(
                "expired {} suppression for `{id}` (expired on {})",
                entry.kind.as_str(),
                entry.expires.as_deref().unwrap_or("unknown")
            ));
            continue;
        }
        if !candidate_set.contains(id.as_str()) {
            app.warnings.push(format!(
                "{} suppression for `{id}` did not match any current exposure-gap finding",
                entry.kind.as_str()
            ));
            continue;
        }
        app.suppressed_findings.insert(id.clone());
    }
    app
}

/// Applies test-efficiency suppressions against a slice of `(name, path)`
/// pairs from the test-efficiency report. Unmatched selectors and expired
/// entries surface as warnings; expired entries are not applied.
pub fn apply_test_efficiency_suppressions(
    candidate_entries: &[(String, String)],
    suppressions: &[SuppressionEntry],
    today: &str,
) -> SuppressionApplication {
    let mut app = SuppressionApplication::default();
    for entry in suppressions
        .iter()
        .filter(|e| e.kind == SuppressionKind::TestEfficiency)
    {
        let Some(test_name) = &entry.test else {
            continue;
        };
        let key_label = match &entry.path {
            Some(p) => format!("`{}` at `{}`", test_name, p),
            None => format!("`{}`", test_name),
        };
        if is_expired(entry.expires.as_deref(), today) {
            app.warnings.push(format!(
                "expired {} suppression for {key_label} (expired on {})",
                entry.kind.as_str(),
                entry.expires.as_deref().unwrap_or("unknown")
            ));
            continue;
        }
        let matches: Vec<&(String, String)> = candidate_entries
            .iter()
            .filter(|(name, path)| {
                name == test_name && entry.path.as_ref().map(|p| p == path).unwrap_or(true)
            })
            .collect();
        if matches.is_empty() {
            app.warnings.push(format!(
                "{} suppression for {key_label} did not match any test-efficiency entry",
                entry.kind.as_str()
            ));
            continue;
        }
        for (name, path) in matches {
            // Always store the actual entry path so name-only suppressions
            // matching multiple files dedupe per-(name, path) — i.e., the
            // count reflects distinct tests suppressed, not distinct
            // selectors.
            app.suppressed_tests
                .insert((name.clone(), Some(path.clone())));
        }
    }
    app
}

/// One finding offered to [`apply_check_suppressions`] for policy matching.
/// `path` must already be root-relative with `/` separators (the caller
/// strips the analyzed root prefix); `class` is the finding's exposure label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckSuppressionCandidate {
    pub finding_id: String,
    pub path: String,
    pub class: String,
    /// The owning function as the owner symbol carries it after the file
    /// path (`retry_allowed`, `impl Retry::allowed`), for `function`
    /// selectors (#13895). `None` when the owner is missing, does not start
    /// with this finding's own file, or is a line-disambiguated duplicate:
    /// an unknown or ambiguous owner never matches.
    pub owner_function: Option<String>,
    /// Other `finding_id` spellings that name this same candidate. Empty for
    /// check findings; review-comments seams carry the policy ids that
    /// uniquely name them (see [`CheckSuppressionCandidate::for_seams`]).
    pub finding_aliases: Vec<String>,
    /// The id ripr 0.10 gave this finding, when it differs (#4736). Only
    /// names the replacement in a stale-selector warning; never matched.
    pub legacy_finding_id: Option<String>,
}

impl CheckSuppressionCandidate {
    /// Builds the matcher candidates for `findings`. The 0.10 id (#4736) is
    /// only derived when an exposure-gap `finding_id` selector matches no
    /// current finding, the only case its warning uses, and each source file
    /// is then read once.
    pub(crate) fn for_findings<'a>(
        root: &Path,
        findings: impl IntoIterator<Item = &'a crate::domain::Finding>,
        entries: &[SuppressionEntry],
    ) -> Vec<Self> {
        let findings: Vec<&crate::domain::Finding> = findings.into_iter().collect();
        let current: std::collections::HashSet<&str> =
            findings.iter().map(|finding| finding.id.as_str()).collect();
        let wants_legacy = entries.iter().any(|entry| {
            entry.kind == SuppressionKind::ExposureGap
                && entry
                    .finding_id
                    .as_deref()
                    .is_some_and(|id| !current.contains(id))
        });
        let mut sources: std::collections::HashMap<&Path, Option<String>> =
            std::collections::HashMap::new();
        findings
            .iter()
            .map(|finding| {
                let file = finding.probe.location.file.as_path();
                let legacy_finding_id = if wants_legacy && finding.id == finding.probe.id.0 {
                    sources
                        .entry(file)
                        .or_insert_with(|| {
                            crate::bounded_input::read_repository_artifact(file).ok()
                        })
                        .as_deref()
                        .and_then(|source| {
                            crate::analysis::legacy_whole_line_diff_probe_id(
                                root,
                                &finding.probe,
                                source,
                            )
                        })
                } else {
                    None
                };
                Self {
                    finding_id: finding.id.clone(),
                    path: root_relative_finding_path(root, file),
                    class: finding.class.as_str().to_string(),
                    owner_function: owner_function_of(
                        &root_relative_finding_path(root, file),
                        file,
                        finding.probe.owner.as_ref().map(|owner| owner.0.as_str()),
                    ),
                    legacy_finding_id,
                    finding_aliases: Vec::new(),
                }
            })
            .collect()
    }

    /// One finding's candidate for matching alone: no 0.10 id, which only
    /// names a replacement in an unmatched-selector warning. SARIF uses it
    /// to mark a result (#15377).
    pub(crate) fn for_finding(root: &Path, finding: &crate::domain::Finding) -> Self {
        let file = finding.probe.location.file.as_path();
        let path = root_relative_finding_path(root, file);
        Self {
            finding_id: finding.id.clone(),
            owner_function: owner_function_of(
                &path,
                file,
                finding.probe.owner.as_ref().map(|owner| owner.0.as_str()),
            ),
            path,
            class: finding.class.as_str().to_string(),
            legacy_finding_id: None,
            finding_aliases: Vec::new(),
        }
    }

    /// Builds matcher candidates for diff-scoped review-comments seams
    /// (#13895), so `review-comments --suppression-policy` shares this
    /// matcher with `ripr check`.
    ///
    /// A seam's `finding_id` is its own seam id. A `finding_id` selector
    /// names a seam through the producer-id joins the repair paths use
    /// (`producer_gap_id_names_seam`, and the bare `probe:` id re-mint); it applies only when it names exactly
    /// one seam in `seams` and no other seam of the whole diff-scoped
    /// inventory (`shared_ids`, `None` when that inventory is unavailable),
    /// otherwise it is reported and not applied (fail
    /// closed). `path` and `function` selectors match the seam's file and
    /// owner symbol. `static_class` narrowing never matches a seam: seam grip
    /// classes are a different vocabulary than the exposure class it names.
    pub(crate) fn for_seams(
        root: &Path,
        seams: &[&crate::analysis::ClassifiedSeam],
        entries: &[SuppressionEntry],
        shared_ids: Option<&std::collections::BTreeSet<String>>,
    ) -> (Vec<Self>, Vec<String>) {
        let mut aliases: Vec<Vec<String>> = vec![Vec::new(); seams.len()];
        let mut warnings = Vec::new();
        let ids: std::collections::BTreeSet<&str> = entries
            .iter()
            .filter(|entry| entry.kind == SuppressionKind::ExposureGap)
            .filter_map(|entry| entry.finding_id.as_deref())
            .collect();
        for id in ids {
            if crate::analysis::canonical_gap::probe_id_carries_ordinal(id) {
                warnings.push(format!(
                    "exposure_gap suppression for `{id}` carries a collision ordinal, which cannot be bound to one review seam, so it was not applied; select the owner with `path` + `function` instead"
                ));
                continue;
            }
            let named: Vec<usize> = seams
                .iter()
                .enumerate()
                .filter(|(_, seam)| {
                    crate::analysis::canonical_gap::producer_gap_id_names_seam(id, seam)
                        || crate::analysis::canonical_gap::bare_probe_id_names_seam(id, seam)
                })
                .map(|(index, _)| index)
                .collect();
            match named.as_slice() {
                [] => {}
                [_] if shared_ids.is_none() => warnings.push(format!(
                    "exposure_gap suppression for `{id}` was not applied: the full diff-scoped seam inventory is unavailable, so the id cannot be shown to name exactly one seam; select the owner with `path` + `function` instead"
                )),
                [_] if shared_ids.is_some_and(|shared| shared.contains(id)) => {
                    warnings.push(format!(
                        "exposure_gap suppression for `{id}` was not applied: another seam in the diff-scoped inventory carries the same id (an ambiguous finding id fails closed); select the owner with `path` + `function` instead"
                    ))
                }
                [only] => aliases[*only].push(id.to_string()),
                many => warnings.push(format!(
                    "exposure_gap suppression for `{id}` names {} review seams, so it was not applied (an ambiguous finding id fails closed); select the owner with `path` + `function` instead",
                    many.len()
                )),
            }
        }
        let candidates = seams
            .iter()
            .zip(aliases)
            .map(|(entry, finding_aliases)| Self {
                finding_id: entry.seam.id().as_str().to_string(),
                path: root_relative_finding_path(root, entry.seam.file()),
                class: String::new(),
                owner_function: owner_function_of(
                    &root_relative_finding_path(root, entry.seam.file()),
                    entry.seam.file(),
                    Some(entry.seam.owner()),
                ),
                finding_aliases,
                legacy_finding_id: None,
            })
            .collect();
        (candidates, warnings)
    }
}

/// The `[[suppressions]] function` identity of an owner symbol (#13895).
///
/// Rust owner symbols are `<file>::<module>::<impl ...>::<fn>`, where `<file>`
/// is the root-relative file the index parsed (`src/retry.rs`; the finding's
/// own location may be root-joined as `./src/retry.rs`). The preview adapters
/// put their language in front (`python:pricing.py::shipping`, #21855). The
/// function identity is what follows `<file>::`, whichever of the root-relative path or the
/// location's own path text the owner starts with. Fails closed: a missing owner, an owner that does
/// not start with its own file, an empty remainder, or a `#<n>` suffix
/// (the producer's marker for two same-named owners) yields `None`, which
/// matches no `function` selector.
pub(crate) fn owner_function_of(
    relative_path: &str,
    file: &Path,
    owner: Option<&str>,
) -> Option<String> {
    let owner = owner?.replace('\\', "/");
    let located = crate::analysis::stable_path_text(file);
    // Owner symbols carry the stable (percent-escaped) spelling of the
    // indexed relative file, so `src/rate%limit.rs` appears as
    // `src/rate%25limit.rs::` in the owner.
    let stable_relative = crate::analysis::stable_path_text(Path::new(relative_path));
    let function = [relative_path, stable_relative.as_str(), located.as_str()]
        .iter()
        .find_map(|path| owner_in_file(&owner, path))?;
    if function.trim().is_empty() || is_ambiguous_owner_function(function) {
        return None;
    }
    Some(function.to_string())
}

/// What follows `<path>::` or `<language>:<path>::` in an owner symbol.
fn owner_in_file<'a>(owner: &'a str, path: &str) -> Option<&'a str> {
    let after = |owner: &'a str| owner.strip_prefix(path)?.strip_prefix("::");
    after(owner).or_else(|| {
        let (language, symbol) = owner.split_once(':')?;
        crate::domain::LanguageId::from_wire(language)?;
        after(symbol)
    })
}

/// True when `function` ends in the `#<ordinal>` suffix the syntax producer
/// appends to disambiguate duplicate owner symbols (or the `#L<line>` suffix
/// artifacts from before #18075 carry).
fn is_ambiguous_owner_function(function: &str) -> bool {
    crate::output::outcome::duplicate_owner_base(function).is_some()
}

/// The repo seams a manifest's live `exposure_gap` entries accept (#20382),
/// with a warning for each entry that could not be applied.
#[derive(Clone, Debug, Default)]
pub(crate) struct RepoSuppressedSeams {
    /// Seam ids.
    pub(crate) seams: std::collections::BTreeSet<String>,
    pub(crate) warnings: Vec<String>,
}

/// One check finding suppressed by an explicit `--suppression-policy` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuppressedCheckFinding {
    pub finding_id: String,
    /// The selector that matched: the entry's `finding_id`, or its `path`
    /// glob for path-selector entries.
    pub selector: String,
}

/// Application outcome for `ripr check --suppression-policy PATH` (#1441).
/// Carried on `CheckOutput.suppression` so every findings-based renderer
/// projects the same decision. Suppressed findings stay visible in the JSON
/// `findings[]` array with `suppressed: true`; per-class summary buckets
/// count unsuppressed findings only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckSuppressionOutcome {
    /// The policy path exactly as the caller supplied it.
    pub policy_path: String,
    /// Suppressed findings in `findings[]` order.
    pub suppressed: Vec<SuppressedCheckFinding>,
    /// Expired-entry, unmatched-selector, and inapplicable-kind warnings,
    /// kept visible so a stale or mixed-kind policy cannot silently keep
    /// output clean.
    pub warnings: Vec<String>,
}

/// Exposure-gap rows from a mixed suppression manifest.
///
/// Finding-exposure badges match only these entries so `test_efficiency` rows
/// stay with [`apply_test_efficiency_suppressions`] and do not inherit the
/// explicit check-policy inapplicable-kind warning (#7760).
pub(crate) fn exposure_gap_suppression_entries(
    entries: &[SuppressionEntry],
) -> Vec<SuppressionEntry> {
    entries
        .iter()
        .filter(|entry| entry.kind == SuppressionKind::ExposureGap)
        .cloned()
        .collect()
}

/// Applies exposure-gap suppression entries to check findings (#1441).
///
/// Matching rules, in entry order (the first matching entry names the
/// selector for a finding):
/// - an entry with `finding_id` matches exactly that finding id;
/// - an entry with `path` + `function` matches every candidate in exactly that
///   root-relative file whose owner function equals `function` (#13895),
///   whatever its `finding_id`; an unknown or ambiguous owner never matches;
/// - an entry with only a `path` glob matches every candidate whose
///   root-relative path matches the glob, narrowed by `static_class` when
///   the entry declares one.
///
/// Expired entries are not applied and surface as warnings, mirroring
/// [`apply_exposure_suppressions`]. Entries that match nothing surface as
/// warnings too. `test_efficiency` entries are not applied — they select
/// test-efficiency report rows, not check findings — and each one surfaces
/// as a warning so a mixed **explicit** `--suppression-policy` cannot silently
/// look empty (#7760).
///
/// Finding-exposure badges share this matcher for `exposure_gap` rows only.
/// Pass [`exposure_gap_suppression_entries`] so implicit badge policy does not
/// inherit the inapplicable-kind warning; `test_efficiency` rows stay with
/// [`apply_test_efficiency_suppressions`].
pub fn apply_check_suppressions(
    candidates: &[CheckSuppressionCandidate],
    entries: &[SuppressionEntry],
    today: &str,
) -> (std::collections::BTreeMap<String, String>, Vec<String>) {
    let mut matched: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut warnings = Vec::new();
    for entry in entries {
        match entry.kind {
            SuppressionKind::TestEfficiency => {
                let test_name = entry.test.as_deref().unwrap_or("unknown");
                let key_label = match &entry.path {
                    Some(path) => format!("`{test_name}` at `{path}`"),
                    None => format!("`{test_name}`"),
                };
                warnings.push(format!(
                    "test_efficiency suppression for {key_label} does not apply to check findings (test-efficiency rows only)"
                ));
                continue;
            }
            SuppressionKind::ExposureGap => {}
        }
        let selector = match (&entry.finding_id, &entry.path, &entry.function) {
            (Some(id), _, _) => id.clone(),
            (None, Some(path), Some(function)) => function_selector_label(path, function),
            (None, Some(path), None) => path.clone(),
            (None, None, _) => continue,
        };
        if is_expired(entry.expires.as_deref(), today) {
            warnings.push(format!(
                "expired {} suppression for `{selector}` (expired on {})",
                entry.kind.as_str(),
                entry.expires.as_deref().unwrap_or("unknown")
            ));
            continue;
        }
        let mut hit = false;
        for candidate in candidates {
            let entry_matches = exposure_entry_matches(entry, candidate);
            if entry_matches {
                hit = true;
                matched
                    .entry(candidate.finding_id.clone())
                    .or_insert_with(|| selector.clone());
            }
        }
        if !hit {
            let replacement = entry.finding_id.as_ref().and_then(|id| {
                candidates
                    .iter()
                    .find(|candidate| candidate.legacy_finding_id.as_ref() == Some(id))
            });
            match replacement {
                // #4736: a 0.10 id stays unapplied (fail closed), but the
                // warning names the id that now selects the same finding.
                Some(candidate) => warnings.push(format!(
                    "{} suppression for `{selector}` did not match any current finding; `{selector}` is the ripr 0.10 id of `{}` (0.11 ids hash the parsed expression, not the whole changed line), so set finding_id = \"{}\" to keep suppressing it",
                    entry.kind.as_str(),
                    candidate.finding_id,
                    candidate.finding_id
                )),
                // #14129: an id-keyed entry lapses on any edit to the
                // suppressed expression, so the warning names the selector
                // that does not.
                None if entry.finding_id.is_some() => warnings.push(format!(
                    "{} suppression for `{selector}` did not match any current finding; {STALE_FINDING_ID_HINT}",
                    entry.kind.as_str()
                )),
                None => warnings.push(format!(
                    "{} suppression for `{selector}` did not match any current finding",
                    entry.kind.as_str()
                )),
            }
        }
    }
    (matched, warnings)
}

/// Whether one `exposure_gap` entry's selector names `candidate`: the one
/// matching rule every surface shares (#15377). A `finding_id` matches the id
/// or an alias; `path` + `function` matches the exact file and owner function
/// (#13895), ignoring the id so an expression edit keeps the suppression;
/// a bare `path` is a glob. `static_class` narrows the last two. Kind and
/// expiry are the caller's to check.
fn exposure_entry_matches(entry: &SuppressionEntry, candidate: &CheckSuppressionCandidate) -> bool {
    let class_matches = || {
        entry
            .static_class
            .as_deref()
            .is_none_or(|class| class == candidate.class)
    };
    match (&entry.finding_id, &entry.function) {
        (Some(id), _) => id == &candidate.finding_id || candidate.finding_aliases.contains(id),
        // Unknown owners never match.
        (None, Some(function)) => {
            entry.path.as_deref() == Some(candidate.path.as_str())
                && candidate.owner_function.as_deref() == Some(function.as_str())
                && class_matches()
        }
        (None, None) => {
            entry
                .path
                .as_deref()
                .is_some_and(|glob| path_glob_matches(glob, &candidate.path))
                && class_matches()
        }
    }
}

/// The first live `exposure_gap` entry, in manifest order, that names
/// `candidate` under [`apply_check_suppressions`]'s rule. SARIF marks a
/// result with this entry's justification, so code scanning suppresses
/// exactly what the findings formats and badges suppress (#15377).
pub(crate) fn matching_exposure_entry<'a>(
    candidate: &CheckSuppressionCandidate,
    entries: &'a [SuppressionEntry],
    today: &str,
) -> Option<&'a SuppressionEntry> {
    entries.iter().find(|entry| {
        entry.kind == SuppressionKind::ExposureGap
            && (entry.finding_id.is_some() || entry.path.is_some())
            && !is_expired(entry.expires.as_deref(), today)
            && exposure_entry_matches(entry, candidate)
    })
}

/// Appended to the unmatched-`finding_id` warning (#14129): the owner
/// selector is the edit-stable alternative to an id that hashes the expression.
const STALE_FINDING_ID_HINT: &str = "finding ids hash the parsed expression, so an edit to the suppressed expression changes the id; to keep suppressing a finding's owning function across edits, select it with `path` + `function` instead of `finding_id`. In `ripr check --format json` on the same diff, locate the intended Rust finding in `findings[]`. If it has a canonical gap with an unambiguous function owner, copy `canonical_gap.file` into `path` (use the literal repository-relative filename if escaped) and `canonical_gap.owner` into `function`. A filename containing a literal backslash cannot use `path` + `function`, even on Unix. To suppress the finding, use its current `finding_id`. Omit `static_class` to select every finding in the function. Keep a valid `static_class` to match only findings of that class. An unknown value ignored on the id entry is rejected here. A changed `const` or `static` has no owning function, so it needs a fresh `finding_id`";

/// The selector label reported for a `path` + `function` entry: the exact
/// root-relative file and the owner function, joined as the owner symbol is.
pub fn function_selector_label(path: &str, function: &str) -> String {
    format!("{path}::{function}")
}

/// Loads an explicit `--suppression-policy` file for `ripr check` (#1441).
///
/// Unlike the implicit `.ripr/suppressions.toml` (missing file → no
/// suppressions), an explicitly requested policy fails closed: a missing or
/// malformed file is an `Err`, so the caller can never publish unfiltered
/// counts believing a policy was applied.
pub fn load_check_suppression_policy(path: &Path) -> Result<Vec<SuppressionEntry>, String> {
    load_check_suppression_policy_on(path, cfg!(windows))
}

/// [`load_check_suppression_policy`] with the display host explicit, so the
/// Windows rendering is testable anywhere (#16357). Every message names the
/// policy through the house human-path rule: on Windows a `--root .` join
/// such as `.\.ripr/suppressions.toml` renders as `./.ripr/suppressions.toml`
/// in the header and on each problem line, never with mixed separators.
fn load_check_suppression_policy_on(
    path: &Path,
    windows: bool,
) -> Result<Vec<SuppressionEntry>, String> {
    let display = crate::output::path::human_path_text(&path.to_string_lossy(), windows);
    let text = crate::bounded_input::read_regular_input(path)
        .map_err(|err| format!("failed to read suppression policy `{display}`: {}; pass an existing TOML file as `--suppression-policy`", crate::bounded_input::read_failure_detail(&err)))?;
    let (entries, violations) = parse_suppressions_manifest(&text);
    if violations.is_empty() {
        return Ok(entries);
    }
    // parse_suppressions_manifest prefixes messages with the default
    // `.ripr/suppressions.toml` location; rename them to the file that was
    // actually parsed.
    let renamed: Vec<String> = violations
        .iter()
        .map(|violation| violation.replacen(SUPPRESSIONS_PATH, &display, 1))
        .collect();
    Err(format!(
        "suppression policy `{display}` is invalid; fix each problem listed below, then rerun:\n{}",
        renamed.join("\n")
    ))
}

/// Path-glob matcher for `path`-selector suppressions (#1441).
///
/// Supports `**` (zero or more `/`-separated segments), `*` (any run of
/// characters within one segment), and `?` (exactly one character within a
/// segment). Matching is case-sensitive over `/`-separated relative paths;
/// leading `./` segments are ignored on both sides. Delegates to the shared
/// polynomial-time owner in `analysis::path_glob`.
pub fn path_glob_matches(pattern: &str, path: &str) -> bool {
    crate::analysis::path_glob::path_glob_matches(pattern, path)
}

#[cfg(test)]
#[path = "suppressions_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "suppressions_audit_controls_tests.rs"]
mod audit_controls;

#[cfg(test)]
#[path = "suppressions/typo_hint_tests.rs"]
mod typo_hint_tests;
