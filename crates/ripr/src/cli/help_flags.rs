//! Per-command flag inventory for the machine catalog (`ripr help --json`,
//! #11599).
//!
//! The flags a command accepts are documented once, in the help body it
//! prints. This module projects that body into typed rows instead of keeping
//! a second list that could drift from the text: an agent no longer has to
//! scrape `ripr check --help --all` to learn that `--path` repeats or that
//! `--format` takes a closed set. Enumerated `values` come from the typed
//! owners (`OutputFormat`, the pilot format set), never from prose, and an
//! empty `values` means "not a closed set the catalog can state".
//!
//! Subcommand groups that document several subcommands in one shared body
//! (`policy`, `reports`, `baseline`, ...) are projected through
//! `help_leaf::leaf_help`, so each leaf row lists only its own usage line and
//! options section and is marked `flags_scope: "leaf_section"` (#14314). A
//! shared-body path with no section mapping would still be marked
//! `shared_help_body` and list the union.

use serde::Serialize;

/// One flag of one command.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub(crate) struct FlagJson {
    /// The long spelling, `--name`.
    pub(crate) name: String,
    /// Whether the flag consumes a value (`--root PATH`).
    pub(crate) takes_value: bool,
    /// The closed set of accepted values when a typed owner states one;
    /// empty otherwise.
    pub(crate) values: Vec<String>,
    /// Whether the usage line shows the flag outside square brackets.
    pub(crate) required: bool,
    /// Whether the help says the flag may be given more than once.
    pub(crate) repeatable: bool,
    /// The environment variable that is the documented twin of the flag.
    pub(crate) env: Option<&'static str>,
}

/// Documented flag-to-environment twins: `(command path or "*", flag, env)`.
const FLAG_ENVS: &[(&str, &str, &str)] = &[
    ("*", "--quiet", "RIPR_QUIET"),
    ("check", "--timeout", "RIPR_CHECK_TIMEOUT"),
    ("check", "--git-timeout", "RIPR_GIT_TIMEOUT"),
    ("check", "--color", "RIPR_COLOR"),
];

/// Closed value sets, `(command path, flag)`. Typed owners only.
fn closed_values(path: &str, flag: &str) -> Vec<String> {
    match (path, flag) {
        ("check", "--format") => crate::OutputFormat::accepted_cli_names()
            .into_iter()
            .map(str::to_string)
            .collect(),
        ("check", "--color") => ["auto", "always", "never"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        // Mirrors `Mode` and the `analysis.mode` config diagnostic.
        ("check", "--mode") => ["instant", "draft", "fast", "deep", "ready"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        ("outcome", "--format") => super::commands::OUTCOME_FORMAT_NAMES
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
        // Mirrors `parse_pilot_format`.
        ("pilot", "--format") => vec!["human".to_string(), "json".to_string()],
        // Mirrors `parse_init_ci`.
        ("init", "--ci") => vec!["github".to_string(), "gitlab".to_string()],
        // Mirrors `parse_agents`.
        ("init", "--agents") => ["claude", "codex", "cursor", "all"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// `true` for the value placeholder of an option line: an all-uppercase
/// word (`PATH`, `FILE:LINE`, `PATH[::TEST_NODE]`) or an angle-bracket name.
fn is_metavar(token: &str) -> bool {
    if token.starts_with('<') && token.ends_with('>') {
        return true;
    }
    // A closed lowercase choice list (`before|after|verify`) is a value too.
    if token.contains('|')
        && token.split('|').all(|choice| {
            !choice.is_empty()
                && choice
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return true;
    }
    let mut saw_upper = false;
    for ch in token.chars() {
        match ch {
            'A'..='Z' => saw_upper = true,
            '0'..='9' | '_' | '-' | ':' | '[' | ']' | '|' | '.' | '/' | '=' => {}
            _ => return false,
        }
    }
    saw_upper
}

/// `true` when an option line opens with two or more comma-joined long flags
/// (`--root, --label, ...`). `--help, -h` is one flag with a short form.
fn is_flag_reference_list(rest: &str) -> bool {
    let mut tokens = rest.split_whitespace();
    let first = tokens.next().unwrap_or_default();
    first.starts_with("--")
        && first.ends_with(',')
        && tokens.next().is_some_and(|next| next.starts_with("--"))
}

/// `true` for a value position that spells its closed set instead of a
/// placeholder: two or more lowercase words joined by `|`.
fn is_literal_alternatives(token: &str) -> bool {
    let mut words = 0usize;
    for word in token.split('|') {
        if word.is_empty()
            || !word
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || !word.as_bytes()[0].is_ascii_lowercase()
        {
            return false;
        }
        words += 1;
    }
    words >= 2
}

struct ParsedOption {
    name: String,
    takes_value: bool,
    literal_value: Option<String>,
    description: String,
}

/// The option lines of a help body: two-space indent, then `--name`
/// (optionally with a `-x,` short form first), then an optional value
/// placeholder, then prose and indented continuation lines.
fn parse_options(body: &str) -> Vec<ParsedOption> {
    let mut options: Vec<ParsedOption> = Vec::new();
    for line in body.lines() {
        let Some(rest) = line.strip_prefix("  ") else {
            continue;
        };
        let continuation = rest.starts_with(' ');
        if continuation {
            if let Some(last) = options.last_mut() {
                last.description.push(' ');
                last.description.push_str(rest.trim());
            }
            continue;
        }
        let short_first = rest.len() > 2
            && rest.as_bytes()[0] == b'-'
            && rest.as_bytes()[1].is_ascii_alphabetic()
            && rest[2..].starts_with(',');
        if !(rest.starts_with("--") || short_first) {
            // A non-option line ends the continuation of the previous one.
            if !rest.trim().is_empty() {
                options.push(ParsedOption {
                    name: String::new(),
                    takes_value: false,
                    literal_value: None,
                    description: String::new(),
                });
            }
            continue;
        }
        // `--root, --label, --out` followed by "As for <sibling>" refers to
        // flags defined on their own lines elsewhere in the body. Reading the
        // list as a definition would report its first member as a valueless
        // switch and shadow the real row (#14086).
        if is_flag_reference_list(rest) {
            options.push(ParsedOption {
                name: String::new(),
                takes_value: false,
                literal_value: None,
                description: String::new(),
            });
            continue;
        }
        let mut tokens = rest.split_whitespace().peekable();
        let mut name = String::new();
        // `--name=VALUE` spells a value-taking flag without a separate token;
        // no shipped help body does, but fail closed rather than report a
        // boolean switch.
        let mut inline_value = false;
        while let Some(token) = tokens.peek().copied() {
            let flag = token.trim_end_matches(',');
            if !flag.starts_with('-') {
                break;
            }
            if flag.starts_with("--") && name.is_empty() {
                inline_value = flag.contains('=');
                name = flag.split('=').next().unwrap_or(flag).to_string();
            }
            tokens.next();
        }
        if name.is_empty() {
            continue;
        }
        let mut takes_value = inline_value;
        let mut literal_value = None;
        if let Some(token) = tokens.peek().copied() {
            if is_literal_alternatives(token) {
                // `--phase before|after|verify`: the closed set, spelled out
                // where a placeholder would be. Checked before `is_metavar`,
                // which accepts the same token but keeps no values.
                takes_value = true;
                literal_value = Some(token.to_string());
                tokens.next();
            } else if is_metavar(token) {
                takes_value = true;
                tokens.next();
            } else if name == "--format"
                && token.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                && rest.contains(&format!("{token}  "))
            {
                // `--format json  Explicit JSON output.`: a literal value.
                takes_value = true;
                literal_value = Some(token.to_string());
                tokens.next();
            }
        }
        options.push(ParsedOption {
            name,
            takes_value,
            literal_value,
            description: tokens.collect::<Vec<_>>().join(" "),
        });
    }
    options.retain(|option| !option.name.is_empty());
    options
}

/// Flags every usage form requires: shown outside square brackets and outside
/// a parenthesised `(A|B)` choice in each `ripr ...` form. A flag that only one
/// form names, or that is one branch of a choice, is not required on its own.
/// Where a shared body shows forms for several commands (`gate evaluate` and
/// `gate check`), only the forms spelled for `path` count.
fn required_in_usage(path: &str, body: &str, name: &str) -> bool {
    let forms = usage_forms(body);
    let prefix = format!("ripr {path}");
    let own: Vec<&String> = forms
        .iter()
        .filter(|form| {
            form.strip_prefix(&prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        })
        .collect();
    let scoped: Vec<&String> = if own.is_empty() {
        forms.iter().collect()
    } else {
        own
    };
    !scoped.is_empty() && scoped.iter().all(|form| form_requires(form, name))
}

/// The usage block split into its alternative `ripr ...` forms; an indented
/// continuation line belongs to the form above it.
fn usage_forms(body: &str) -> Vec<String> {
    let mut forms: Vec<String> = Vec::new();
    let mut in_usage = false;
    for line in body.lines() {
        let rest = if let Some(rest) = line.strip_prefix("Usage:") {
            in_usage = true;
            rest
        } else if in_usage && !line.trim().is_empty() {
            line
        } else if in_usage {
            break;
        } else {
            continue;
        };
        let trimmed = rest.trim();
        if trimmed.is_empty() {
            continue;
        }
        match forms.last_mut() {
            Some(form) if trimmed != "ripr" && !trimmed.starts_with("ripr ") => {
                form.push(' ');
                form.push_str(trimmed);
            }
            _ => forms.push(trimmed.to_string()),
        }
    }
    forms
}

fn form_requires(usage: &str, name: &str) -> bool {
    let mut depth = 0i32;
    let bytes = usage.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'[' | b'(' => depth += 1,
            b']' | b')' => depth -= 1,
            b'-' if depth == 0 && usage[index..].starts_with(name) => {
                let after = usage[index + name.len()..].chars().next();
                if after.is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '-')) {
                    return true;
                }
            }
            _ => {}
        }
        index += 1;
    }
    false
}

/// The flag inventory of the command at `path`, from its help body, or an
/// empty list when the path prints no body of its own (a group header).
pub(crate) fn flags_for(path: &str, body: &str) -> Vec<FlagJson> {
    let mut seen = std::collections::BTreeSet::new();
    let mut flags = Vec::new();
    for option in parse_options(body) {
        // #17342: `--all` only widens `--help` (`ripr check --help --all`)
        // and the parser refuses it alone, so a catalog row listing it told
        // agents to pass a flag that fails.
        if crate::cli::suggest::HELP_ONLY_FLAGS.contains(&option.name.as_str()) {
            continue;
        }
        if !seen.insert(option.name.clone()) {
            continue;
        }
        let repeatable = {
            let lowered = option.description.to_ascii_lowercase();
            lowered.contains("repeatable") || lowered.contains("may be repeated")
        };
        let mut values = closed_values(path, &option.name);
        if values.is_empty()
            && let Some(literal) = &option.literal_value
        {
            values.extend(literal.split('|').map(str::to_string));
        }
        let env = FLAG_ENVS
            .iter()
            .find(|(scope, flag, _)| (*scope == "*" || *scope == path) && *flag == option.name)
            .map(|(_, _, env)| *env);
        flags.push(FlagJson {
            takes_value: option.takes_value,
            required: required_in_usage(path, body, &option.name),
            name: option.name,
            values,
            repeatable,
            env,
        });
    }
    flags.sort_by(|left, right| left.name.cmp(&right.name));
    flags
}

#[cfg(test)]
mod tests;
