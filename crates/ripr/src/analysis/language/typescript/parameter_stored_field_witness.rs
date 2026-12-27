//! A changed field of an object literal stored on an owner parameter (#20488).
//!
//! ```ts
//! export function addIssue(dataset: Dataset, config: Config): void {
//!   const issue = {
//!     abortEarly: config.abortEarly,
//!     abortPipeEarly: config.abortPipeEarly, // edit: config.abortEarly
//!   };
//!   dataset.issues = [issue];
//! }
//! ```
//!
//! The changed value is written onto the caller's object, not the return value.
//! A strong assertion on `dataset.issues?.[0].abortPipeEarly` after the call
//! can discriminate when the call's config literals separate the old and new
//! stored values.

use super::mock_payload_guard::identifier_offsets;
use super::value_hiding_guard::is_plain_identifier;
use super::*;

/// One edited property line inside a non-return object literal.
pub(crate) fn inline_object_field_change(
    old_line: Option<&str>,
    new_line: &str,
) -> Option<TypeScriptChangedField> {
    let old_line = old_line?;
    let key = field_key_from_line(new_line)?;
    if field_key_from_line(old_line)? != key {
        return None;
    }
    let new_value = property_value_text(new_line)?;
    let old_value = property_value_text(old_line)?;
    if old_value == new_value {
        return None;
    }
    Some(TypeScriptChangedField {
        key,
        value: new_value,
        old_value,
    })
}

/// Where the constructed object lands on a parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParameterStoredFieldSink {
    pub(crate) parameter: String,
    pub(crate) collection_member: String,
}

/// Whether the changed object-literal field is stored on a parameter member
/// through a single local object binding.
pub(crate) fn read_sink(
    owner: &TypeScriptOwner,
    line_text: &str,
    field: &TypeScriptChangedField,
    workspace_root: Option<&Path>,
) -> Option<ParameterStoredFieldSink> {
    let key = field_key_from_line(line_text)?;
    if field.key != key {
        return None;
    }
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let lines = owner_source_lines(owner, workspace_root)?;
    let line_index = lines
        .iter()
        .position(|line| line.trim() == line_text.trim())
        .or_else(|| {
            lines
                .iter()
                .position(|line| line.contains(&field.key) && line.contains(':'))
        });
    let line_index = line_index?;
    let owned_source;
    let source = if let Some(text) = owner.source_text.as_deref() {
        text
    } else {
        owned_source = workspace_root.and_then(|root| read_owner_source_text(root, owner))?;
        owned_source.as_str()
    };
    let masked = ts_mask_literals_and_comments(source);
    let object_local = enclosing_object_local(&lines, line_index)
        .or_else(|| object_local_from_collection_store(&masked, &owner.params));
    let object_local = object_local?;
    if !identifier_offsets(&masked, "return").is_empty() {
        return None;
    }
    let (parameter, member) = parameter_collection_store(&masked, &object_local, &owner.params)?;
    Some(ParameterStoredFieldSink {
        parameter,
        collection_member: member,
    })
}

/// Whether a strong exact assertion on the parameter field witnesses the sink.
pub(crate) fn witnesses(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    sink: &ParameterStoredFieldSink,
    field: &TypeScriptChangedField,
    owner: &TypeScriptOwner,
    names: &[&str],
    receivers: &[String],
) -> bool {
    if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
        || assertion.oracle_kind != OracleKind::ExactValue
        || !matches!(
            assertion.matcher.as_str(),
            "toBe" | "toEqual" | "toStrictEqual"
        )
    {
        return false;
    }
    if assertion.observed_expression.is_none() {
        return false;
    }
    owner_call_witnesses_sink(test, assertion, sink, field, owner, names, receivers)
}

fn property_value_text(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let (_, rest) = trimmed.split_once(':')?;
    let rest = strip_trailing_line_comment(rest);
    let value = rest.trim().trim_end_matches(',').trim();
    if value.is_empty() {
        return None;
    }
    Some(value.to_string())
}

fn read_owner_source_text(root: &Path, owner: &TypeScriptOwner) -> Option<String> {
    let path = root.join(&owner.file);
    let source = super::bounded_read::read_source_text(&path)?;
    Some(
        super::bounded_read::normalize_crlf(source)
            .lines()
            .skip(owner.start_line.saturating_sub(1))
            .take(owner.end_line.saturating_sub(owner.start_line) + 1)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn field_key_from_line(line_text: &str) -> Option<String> {
    let trimmed = line_text.trim();
    let (key, rest) = trimmed.split_once(':')?;
    let rest = strip_trailing_line_comment(rest);
    let key = key.trim().trim_matches('"').trim_matches('\'');
    if key.is_empty()
        || !key
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
    {
        return None;
    }
    if rest
        .trim_end_matches(',')
        .trim_end_matches('}')
        .trim()
        .is_empty()
    {
        return None;
    }
    Some(key.to_string())
}

fn enclosing_object_local(lines: &[String], changed_index: usize) -> Option<String> {
    for line in lines.iter().take(changed_index + 1).rev() {
        if let Some(name) = object_binding_name(line) {
            return Some(name);
        }
    }
    None
}

fn object_binding_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed
        .strip_prefix("const ")
        .or_else(|| trimmed.strip_prefix("let "))?;
    let name = rest
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .map_or(rest, |index| &rest[..index]);
    if name.is_empty() || !is_plain_identifier(name) {
        return None;
    }
    let after_name = rest.get(name.len()..)?.trim_start();
    if after_name.starts_with('=')
        && (after_name.contains('{') || after_name == "{" || after_name.starts_with("{"))
    {
        return Some(name.to_string());
    }
    None
}

fn object_local_from_collection_store(body: &str, params: &[String]) -> Option<String> {
    for parameter in params {
        for store in find_member_stores(body, parameter) {
            let text = store.text;
            if let Some(start) = text.find('[') {
                let inner = text[start + 1..].split(']').next()?.trim();
                if is_plain_identifier(inner) {
                    return Some(inner.to_string());
                }
            }
            if let Some(marker) = text.find(".push(") {
                let rest = &text[marker + ".push(".len()..];
                let local = rest.split(')').next()?.trim();
                if is_plain_identifier(local) {
                    return Some(local.to_string());
                }
            }
        }
    }
    None
}

fn parameter_collection_store(
    body: &str,
    object_local: &str,
    params: &[String],
) -> Option<(String, String)> {
    for parameter in params {
        for member_start in find_member_stores(body, parameter) {
            let member = member_start.member;
            let store = member_start.text;
            if store.contains(&format!("[{object_local}]"))
                || store.contains(&format!("[ {object_local} ]"))
                || store.contains(&format!(".push({object_local})"))
                || store.contains(&format!(".push( {object_local} )"))
            {
                return Some((parameter.clone(), member));
            }
        }
    }
    None
}

struct MemberStore<'a> {
    member: String,
    text: &'a str,
}

fn find_member_stores<'a>(body: &'a str, parameter: &str) -> Vec<MemberStore<'a>> {
    let mut stores = Vec::new();
    for at in identifier_offsets(body, parameter) {
        let rest = body[at + parameter.len()..].trim_start();
        let Some(after_dot) = rest.strip_prefix("?.").or_else(|| rest.strip_prefix('.')) else {
            continue;
        };
        let member = member_name(after_dot);
        let Some(member) = member else {
            continue;
        };
        let after_member = after_dot[member.len()..].trim_start();
        if after_member.starts_with(".push(") || starts_simple_assignment(after_member) {
            let end = body[at..]
                .find(';')
                .map_or(body.len() - at, |offset| offset + 1);
            stores.push(MemberStore {
                member,
                text: &body[at..at + end],
            });
        }
    }
    stores
}

fn member_name(text: &str) -> Option<String> {
    let end = text
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .unwrap_or(text.len());
    let member = text.get(..end)?;
    if member.is_empty() || !is_plain_identifier(member) {
        return None;
    }
    Some(member.to_string())
}

fn starts_simple_assignment(after_member: &str) -> bool {
    let mut chars = after_member.chars();
    match (chars.next(), chars.next()) {
        (Some('='), Some('=')) => false,
        (Some('='), _) => true,
        _ => false,
    }
}

/// Call-site argument at the sink parameter index (may differ from the formal name).
fn call_argument_root(argument: &str) -> Option<String> {
    let trimmed = argument.trim();
    let end = trimmed
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .unwrap_or(trimmed.len());
    let root = trimmed.get(..end)?;
    if root.is_empty() || !is_plain_identifier(root) {
        return None;
    }
    Some(root.to_string())
}

fn assertion_reads_stored_field(
    observed: &str,
    call_root: &str,
    sink: &ParameterStoredFieldSink,
    field_key: &str,
) -> bool {
    parsed_stored_field_observation(observed, field_key)
        .is_some_and(|(root, member)| root == call_root && member == sink.collection_member)
}

fn parsed_stored_field_observation(observed: &str, field_key: &str) -> Option<(String, String)> {
    let normalized = super::classifier::ts_normalize_bracket_field_reads(observed.trim());
    let masked = ts_mask_literals_and_comments(&normalized);
    let field_suffix = format!(".{field_key}");
    if !masked.ends_with(&field_suffix) {
        return None;
    }
    let mut rest = masked[..masked.len().saturating_sub(field_suffix.len())].trim_end();
    if !rest.ends_with("[0]") {
        return None;
    }
    rest = rest[..rest.len().saturating_sub(3)].trim_end();
    if rest.ends_with("?.") {
        rest = &rest[..rest.len().saturating_sub(2)];
    } else if rest.ends_with('.') {
        rest = &rest[..rest.len().saturating_sub(1)];
    }
    let (root, member) = split_root_and_member(rest)?;
    Some((root, member))
}

fn split_root_and_member(path: &str) -> Option<(String, String)> {
    let member = path
        .rfind("?.")
        .map(|index| &path[index + 2..])
        .or_else(|| path.rfind('.').map(|index| &path[index + 1..]))?;
    if member.is_empty() || !is_plain_identifier(member) {
        return None;
    }
    let root_end = path.len().saturating_sub(member.len());
    let root = path[..root_end]
        .trim_end_matches("?.")
        .trim_end_matches('.')
        .trim_end_matches('?')
        .trim();
    if root.is_empty() || !is_plain_identifier(root) {
        return None;
    }
    Some((root.to_string(), member.to_string()))
}

fn owner_call_witnesses_sink(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    sink: &ParameterStoredFieldSink,
    field: &TypeScriptChangedField,
    owner: &TypeScriptOwner,
    names: &[&str],
    receivers: &[String],
) -> bool {
    let Some(sink_param_index) = owner
        .params
        .iter()
        .position(|param| param == &sink.parameter)
    else {
        return false;
    };
    let (config_param, old_prop, new_prop) = match (
        value_source_parts(&field.old_value),
        value_source_parts(&field.value),
    ) {
        (Some(left), Some(right)) if left.0 == right.0 => (left.0, left.1, right.1),
        _ => return false,
    };
    let Some(config_index) = owner
        .params
        .iter()
        .position(|param| param == &config_param)
    else {
        return false;
    };
    let Some(expected) = assertion
        .expected_value_or_variant
        .as_deref()
        .and_then(boolean_literal)
    else {
        return false;
    };
    let Some(observed) = assertion.observed_expression.as_deref() else {
        return false;
    };
    let body = ts_mask_literals_and_comments(&test.body_text);
    names.iter().any(|name| {
        owner_call_arguments(&body, name, receivers)
            .into_iter()
            .any(|args| {
                let Some(argument) = args.get(sink_param_index) else {
                    return false;
                };
                let Some(call_root) = call_argument_root(argument) else {
                    return false;
                };
                if !assertion_reads_stored_field(observed, &call_root, sink, &field.key) {
                    return false;
                }
                let Some(config_object) = args.get(config_index) else {
                    return false;
                };
                let Some(old_value) = object_bool_property(config_object, &old_prop) else {
                    return false;
                };
                let Some(new_value) = object_bool_property(config_object, &new_prop) else {
                    return false;
                };
                old_value != new_value && (expected == old_value || expected == new_value)
            })
    })
}

fn value_source_parts(text: &str) -> Option<(String, String)> {
    let text = text.trim().trim_end_matches(',');
    let (parameter, property) = text.split_once('.')?;
    let parameter = parameter.trim_end_matches('?');
    if !is_plain_identifier(parameter) || !is_plain_identifier(property) {
        return None;
    }
    Some((parameter.to_string(), property.to_string()))
}

/// Drop a trailing `//` comment outside quotes (withholding credit only).
fn strip_trailing_line_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous = '\0';
    for (index, ch) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
        } else if matches!(ch, '"' | '\'' | '`') {
            quote = Some(ch);
        } else if ch == '/' && previous == '/' {
            return &line[..index.saturating_sub(1)];
        }
        previous = ch;
    }
    line
}

fn boolean_literal(text: &str) -> Option<bool> {
    match text.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn object_bool_property(object_text: &str, key: &str) -> Option<bool> {
    let text = object_text.trim();
    let inner = text.strip_prefix('{')?.strip_suffix('}')?.trim();
    for segment in split_top_level_commas(inner) {
        let Some((name, value)) = segment.split_once(':') else {
            continue;
        };
        let name = name.trim().trim_matches('"').trim_matches('\'').trim();
        if name == key {
            return boolean_literal(value);
        }
    }
    None
}

fn split_top_level_commas(text: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut depth = 0u32;
    let mut quote = None::<char>;
    let mut previous = '\0';
    for (index, ch) in text.char_indices() {
        match quote {
            Some(marker) if previous != '\\' => {
                if ch == marker {
                    quote = None;
                }
            }
            Some(_) => {}
            None => match ch {
                '"' | '\'' | '`' => quote = Some(ch),
                '{' | '[' | '(' => depth += 1,
                '}' | ']' | ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    segments.push(text[start..index].trim());
                    start = index + 1;
                }
                _ => {}
            },
        }
        previous = ch;
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        segments.push(tail);
    }
    segments
}
