//! Guards on a loop element for the guarded-arm gate (#11739, RIPR-SPEC-0260,
//! "Understood guard forms").
//!
//! `guard_atoms.rs` evaluates a guard on an owner parameter. A guard on the
//! element of `for arg in args:` hides an edit the same way: click's
//! `if not arg: continue` never runs for `expand(["a", "b"])`. When a strong
//! related call spells `args` as a display of scalar literals, every value the
//! loop binds is known, so the guard is read once per element with the same
//! closed forms. It has an answer for the row only when every element gives
//! the same one.
//!
//! The reading needs the innermost block that loops around the guard to be
//! `for NAME in PARAMETER:`, the parameter to hold the call's own display when
//! the loop starts, no mention of the parameter inside the loop (its body may
//! grow the list) and no rebinding of the element before the guard. Anything
//! else answers `None`, which never excludes a row.

use super::arm_activation::builtin_names_intact;
use super::boundary::{Binding, CallRow};
use super::guard_atoms::{RowSubject, guard_condition_holds, row_subject};
use super::module_constants::{PythonModuleConstant, mentions_identifier};
use super::{PythonOwner, PythonParameter};
use std::collections::BTreeMap;

/// The builtins the guard forms name. The guard is read away from the rest of
/// the file, so their bindings are checked here.
const READ_BUILTINS: [&str; 16] = [
    "len",
    "isinstance",
    "int",
    "float",
    "str",
    "bool",
    "bytes",
    "bytearray",
    "complex",
    "list",
    "tuple",
    "dict",
    "set",
    "frozenset",
    "range",
    "type",
];

/// Whether the guard on `condition_line` (0-based) gives the same answer for
/// every element of the loop around it, and which.
pub(super) fn element_condition_holds(
    owner: &PythonOwner,
    condition: &str,
    condition_line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
) -> Option<bool> {
    let element_loop = enclosing_element_loop(owner, owner_source, condition_line)?;
    if !mentions_identifier(condition, &element_loop.element) {
        return None;
    }
    let RowSubject::Sequence(elements) = row_subject(
        owner,
        &element_loop.parameter,
        element_loop.header,
        row,
        constants,
        owner_source,
    )?
    else {
        return None;
    };
    let builtins: Vec<&str> = READ_BUILTINS
        .into_iter()
        .filter(|name| mentions_identifier(condition, name))
        .collect();
    if !builtin_names_intact(owner, owner_source, &builtins) {
        return None;
    }
    // The loop body up to the guard, as a function of the element.
    let body: Vec<&str> = owner_source
        .lines()
        .skip(element_loop.header + 1)
        .take(condition_line - element_loop.header)
        .collect();
    let source = format!("def body({}):\n{}\n", element_loop.element, body.join("\n"));
    let mut reader = owner.clone();
    reader.start_line = 1;
    reader.end_line = body.len() + 1;
    reader.parameters = vec![PythonParameter {
        name: element_loop.element.clone(),
        default: None,
        keyword_only: false,
        positional_only: false,
    }];
    let mut answer = None;
    for element in elements {
        let mut bound = row.clone();
        bound.elements = BTreeMap::new();
        bound.dict_keys = BTreeMap::new();
        bound.bindings = BTreeMap::from([(
            element_loop.element.clone(),
            Binding {
                value: element,
                from_default: false,
            },
        )]);
        let holds = guard_condition_holds(&reader, condition, body.len(), &bound, &[], &source)?;
        if *answer.get_or_insert(holds) != holds {
            return None;
        }
    }
    answer
}

struct ElementLoop {
    /// 0-based line of the `for` header.
    header: usize,
    element: String,
    parameter: String,
}

/// The `for NAME in PARAMETER:` that directly loops around `line`, when the
/// loop never mentions the parameter again.
fn enclosing_element_loop(
    owner: &PythonOwner,
    owner_source: &str,
    line: usize,
) -> Option<ElementLoop> {
    let lines = super::line_index::line_index(owner_source);
    let mut threshold = lines.indent(line)?;
    let body_start = super::guard_activation::owner_body_start(owner_source, owner);
    for header in (body_start..line).rev() {
        let (masked, _) = lines.triple(header)?;
        let text = super::arm_activation::strip_comment(lines.line(header)?).trim();
        let indent = lines.indent(header)?;
        if masked || text.is_empty() || indent >= threshold {
            continue;
        }
        threshold = indent;
        let Some(target) = text.strip_prefix("for ") else {
            if ["if ", "elif ", "else:", "try:", "with "]
                .iter()
                .any(|opener| text.starts_with(opener))
            {
                continue;
            }
            return None;
        };
        let (element, parameter) = target.strip_suffix(':')?.split_once(" in ")?;
        let (element, parameter) = (element.trim(), parameter.trim());
        let plain = |name: &str| {
            !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
        };
        if !plain(element)
            || element == parameter
            || !owner.parameters.iter().any(|known| known.name == parameter)
        {
            return None;
        }
        let mentioned = (header + 1..owner.end_line.min(lines.len()))
            .map_while(|index| {
                let text = lines.line(index)?;
                let inside = text.trim().is_empty()
                    || text.trim_start().starts_with('#')
                    || lines.triple(index)?.0
                    || lines.indent(index)? > indent;
                inside.then_some(text)
            })
            .any(|text| mentions_identifier(text, parameter));
        return (!mentioned).then(|| ElementLoop {
            header,
            element: element.to_string(),
            parameter: parameter.to_string(),
        });
    }
    None
}
