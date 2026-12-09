//! Constructor calls as owner-call rows for `__init__` / `__post_init__`
//! (#17850).
//!
//! A test reaches a constructor dunder by building the class (`Config(retries=-1)`),
//! never by naming `__init__`, so the boundary gate saw no owner call, failed
//! open, and a predicate boundary on `self.retries` kept a strong oracle's
//! `exposed` reading although no test input sat on the boundary. This module
//! reads `Class(...)` calls as calls of a stand-in function whose parameters
//! are the constructor's inputs, then exposes each bound input under the
//! `self.<name>` spelling the guard reads:
//!
//! - `__init__`: the method's own parameters; `self.p` is bound only when the
//!   body's top level writes `self.p = p` and nothing else in the body writes
//!   `self.p` or `p`.
//! - `__post_init__` of a `@dataclass` whose `__post_init__` takes only
//!   `self`: the class body's annotated fields in order, with literal
//!   defaults. Any field shape the reader does not model (`field(...)`,
//!   `InitVar`, `ClassVar`, `KW_ONLY`, a dataclass option) gives no rows.
//!
//! No rows means the caller keeps its existing reading; a test that builds
//! the class another way (a factory, a subclass) has no row and marks a gap,
//! so the gate never excludes on a partial view.

use super::{
    CallRow, PythonModuleConstant, PythonOwner, PythonRelatedCandidate, candidate_call_rows,
};
use crate::analysis::language::python::{OwnerKind, PythonParameter};

/// Rows, gaps and unread inputs read from constructor calls, or None when the
/// owner is not a constructor dunder this module models.
pub(super) fn constructor_call_rows(
    owner: &PythonOwner,
    owner_source: &str,
    constants: &[PythonModuleConstant],
    strong_candidates: &[&PythonRelatedCandidate<'_>],
) -> Option<(Vec<CallRow>, bool, bool)> {
    if owner.owner_kind != Some(OwnerKind::Method) || owner.class_path.contains('.') {
        return None;
    }
    let class = owner.class_path.as_str();
    if class.is_empty() {
        return None;
    }
    let lines: Vec<&str> = owner_source.lines().collect();
    let (parameters, aliases) = match owner.name.as_str() {
        "__init__" => init_inputs(owner, &lines)?,
        "__post_init__" => dataclass_inputs(owner, &lines, class)?,
        _ => return None,
    };
    let mut stand_in = owner.clone();
    stand_in.name = class.to_string();
    stand_in.qualified_name = class.to_string();
    stand_in.owner_kind = Some(OwnerKind::Function);
    stand_in.class_path = String::new();
    stand_in.parameters = parameters;
    let mut rows = Vec::new();
    let mut gaps = false;
    let mut unread = false;
    for candidate in strong_candidates {
        let (candidate_rows, candidate_gaps, candidate_unread) =
            candidate_call_rows(&stand_in, constants, candidate, false, 0);
        rows.extend(candidate_rows);
        gaps |= candidate_gaps;
        unread |= candidate_unread;
    }
    for row in &mut rows {
        for (parameter, attribute) in &aliases {
            if let Some(binding) = row.bindings.get(parameter).cloned() {
                row.bindings.insert(attribute.clone(), binding);
            }
        }
    }
    Some((rows, gaps, unread))
}

/// `__init__`'s parameters after `self`, and `self.p` aliases for each
/// parameter the body's top level stores unchanged.
fn init_inputs(
    owner: &PythonOwner,
    lines: &[&str],
) -> Option<(Vec<PythonParameter>, Vec<(String, String)>)> {
    let parameters: Vec<PythonParameter> = owner.parameters.iter().skip(1).cloned().collect();
    let body = body_lines(owner, lines)?;
    let indent = body
        .iter()
        .find(|line| !line.trim().is_empty() && !line.trim().starts_with('#'))
        .map(|line| leading(line))?;
    let mut aliases = Vec::new();
    for parameter in &parameters {
        let name = parameter.name.as_str();
        let attribute = format!("self.{name}");
        let store = format!("{attribute} = {name}");
        let stored = body
            .iter()
            .any(|line| leading(line) == indent && line.trim() == store);
        let writes = body
            .iter()
            .filter(|line| writes_name(line.trim(), &attribute) || writes_name(line.trim(), name))
            .count();
        if stored && writes == 1 {
            aliases.push((name.to_string(), attribute));
        }
    }
    Some((parameters, aliases))
}

/// The annotated fields of a plain `@dataclass` class body, as constructor
/// parameters with their literal defaults, each aliased to `self.<field>`.
fn dataclass_inputs(
    owner: &PythonOwner,
    lines: &[&str],
    class: &str,
) -> Option<(Vec<PythonParameter>, Vec<(String, String)>)> {
    if owner.parameters.len() != 1 {
        return None;
    }
    let header = lines.iter().position(|line| {
        let trimmed = line.trim_start();
        leading(line) == 0
            && (trimmed.starts_with(&format!("class {class}:"))
                || trimmed.starts_with(&format!("class {class}(")))
    })?;
    // Exactly one plain `@dataclass` decorator directly above the class.
    let mut decorators = Vec::new();
    for line in lines[..header].iter().rev() {
        let trimmed = line.trim();
        if !trimmed.starts_with('@') {
            break;
        }
        decorators.push(trimmed);
    }
    if !matches!(
        decorators.as_slice(),
        ["@dataclass" | "@dataclass()" | "@dataclasses.dataclass" | "@dataclasses.dataclass()"]
    ) || !lines[header].trim_end().ends_with(':')
        || lines[header].contains('(')
    {
        return None;
    }
    let mut parameters = Vec::new();
    let mut aliases = Vec::new();
    let mut indent = None;
    for line in &lines[header + 1..] {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let width = leading(line);
        if width == 0 {
            break;
        }
        let indent = *indent.get_or_insert(width);
        if width != indent {
            continue;
        }
        if trimmed.starts_with("def ") || trimmed.starts_with('@') {
            break;
        }
        if trimmed.starts_with("\"\"\"") || trimmed.starts_with("'''") {
            // A docstring at the top of the body; multi-line ones end the read.
            if parameters.is_empty() && trimmed.len() > 3 && trimmed[3..].contains(&trimmed[..3]) {
                continue;
            }
            return None;
        }
        let (name, rest) = trimmed.split_once(':')?;
        let name = name.trim();
        if !name.chars().all(|ch| ch.is_alphanumeric() || ch == '_') || name.is_empty() {
            return None;
        }
        let (annotation, default) = match rest.split_once('=') {
            Some((annotation, default)) => (annotation.trim(), Some(default.trim())),
            None => (rest.trim(), None),
        };
        if ["InitVar", "ClassVar", "KW_ONLY", "field", "Field"]
            .iter()
            .any(|marker| {
                annotation.contains(marker) || default.is_some_and(|d| d.contains(marker))
            })
        {
            return None;
        }
        if default.is_none()
            && parameters
                .iter()
                .any(|p: &PythonParameter| p.default.is_some())
        {
            // Python refuses a non-default field after a default one.
            return None;
        }
        aliases.push((name.to_string(), format!("self.{name}")));
        parameters.push(PythonParameter {
            name: name.to_string(),
            default: default.map(str::to_string),
            keyword_only: false,
            positional_only: false,
        });
    }
    (!parameters.is_empty()).then_some((parameters, aliases))
}

/// The owner's body lines after its `def` header line.
fn body_lines<'a>(owner: &PythonOwner, lines: &[&'a str]) -> Option<Vec<&'a str>> {
    let start = owner.start_line.checked_sub(1)?;
    let end = owner.end_line.min(lines.len());
    let header_end = (start..end).find(|index| lines[*index].trim_end().ends_with(':'))?;
    Some(lines[header_end + 1..end].to_vec())
}

fn leading(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Whether a statement assigns `target` (`target = ...`, `target += ...`).
fn writes_name(statement: &str, target: &str) -> bool {
    let Some(rest) = statement.strip_prefix(target) else {
        return false;
    };
    let rest = rest.trim_start();
    rest.starts_with('=') && !rest.starts_with("==")
        || [
            "+=", "-=", "*=", "/=", "//=", "%=", "|=", "&=", "^=", "**=", "<<=", ">>=",
        ]
        .iter()
        .any(|op| rest.starts_with(op))
}
