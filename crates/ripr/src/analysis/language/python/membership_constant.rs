//! Membership in a module-level tuple constant, for the guarded-arm reader
//! (#17965; RIPR-SPEC-0260, "Understood guard forms").
//!
//! `if name in COLORS:` with `COLORS = ("red", "green")` at module scope
//! guards a line exactly as `if name in ("red", "green"):` does, but the
//! guard reader only reads a display the condition spells. This module
//! respells the constant as its display so the same reader decides the row.
//!
//! The name is respelled only when nothing can make it mean another value:
//!
//! - the module binds it once, at top level, to a tuple of scalar literals,
//!   and never rebinds it (the stability the scalar constants need). A list,
//!   set or dict can be changed in place and is not read;
//! - the owner does not shadow it: no parameter of that name, no binding of
//!   it before the guard, no `global`/`nonlocal`/`del` of it, and no nested
//!   `def`, `class` or `lambda` in the owner;
//! - no related test, and no fixture it requests, names it or assigns it as
//!   an attribute (`colors.COLORS = (..)`, `monkeypatch.setattr`).
//!
//! Anything else leaves the condition as written, which the guard reader
//! cannot decide, so the row keeps its credit.

use super::PythonOwner;
use super::guard_activation::parameter_rebound_before;
use super::guard_atoms::split_top_level;
use super::module_constants::{mentions_identifier, module_tuple_elements};
use super::related_tests::PythonRelatedCandidate;
use super::source_facts::parse_module_result;
use super::source_utils::SourceText;
use rustpython_parser::ast::Mod;

/// `condition` with each `in NAME` whose `NAME` is a readable module tuple
/// constant respelled as `in (<elements>)`; unchanged when none is.
pub(super) fn spell_module_tuples(
    condition: &str,
    condition_line: usize,
    owner: &PythonOwner,
    owner_source: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> String {
    let parts = split_top_level(condition, " in ");
    if parts.len() < 2 {
        return condition.to_string();
    }
    let mut out = parts[0].to_string();
    for part in &parts[1..] {
        out.push_str(" in ");
        let name_end = part
            .char_indices()
            .find(|(_, ch)| !(crate::analysis::is_name_letter(ch) || *ch == '_'))
            .map_or(part.len(), |(index, _)| index);
        let (name, rest) = part.split_at(name_end);
        // The name must be the whole right operand: `in COLORS`,
        // `in COLORS and ready`, never `in COLORS.values()` or `in COLORS[0]`.
        let whole_operand = rest.is_empty() || rest.starts_with(' ');
        match whole_operand
            .then(|| {
                tuple_display(
                    name,
                    condition_line,
                    owner,
                    owner_source,
                    related_candidates,
                )
            })
            .flatten()
        {
            Some(display) => {
                out.push_str(&display);
                out.push_str(rest);
            }
            None => out.push_str(part),
        }
    }
    out
}

fn tuple_display(
    name: &str,
    condition_line: usize,
    owner: &PythonOwner,
    owner_source: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<String> {
    let first = name.chars().next()?;
    if !(first.is_alphabetic() || first == '_') {
        return None;
    }
    if owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == name)
        || parameter_rebound_before(owner_source, owner.start_line, condition_line, name)
        || owner_may_shadow(owner_source, owner, name)
    {
        return None;
    }
    let named_by_test = related_candidates.iter().any(|candidate| {
        let test = candidate.test;
        mentions_identifier(&test.body_text, name)
            || test
                .fixture_defs
                .iter()
                .any(|fixture| mentions_identifier(&fixture.body_text, name))
            || test.constant_rebinding.assigns_attribute(name)
            || test.constant_rebinding.rebinds(name)
    });
    if named_by_test {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, owner_source) else {
        return None;
    };
    let elements = module_tuple_elements(&SourceText::new(owner_source), &module.body, name)?;
    // A one-element tuple needs its comma to stay a tuple.
    Some(match elements.as_slice() {
        [only] => format!("({only},)"),
        _ => format!("({})", elements.join(", ")),
    })
}

/// Whether the owner body can make `name` read something other than the
/// module binding: a `global`, `nonlocal` or `del` of it, or a nested scope
/// (`def`, `class`, `lambda`) whose bindings this reader does not follow.
fn owner_may_shadow(owner_source: &str, owner: &PythonOwner, name: &str) -> bool {
    owner_source
        .lines()
        .skip(owner.start_line)
        .take(owner.end_line.saturating_sub(owner.start_line))
        .any(|line| {
            let trimmed = line.trim_start();
            (["global ", "nonlocal ", "del "]
                .iter()
                .any(|prefix| trimmed.starts_with(prefix))
                && mentions_identifier(trimmed, name))
                || ["def ", "async def ", "class "]
                    .iter()
                    .any(|prefix| trimmed.starts_with(prefix))
                || mentions_identifier(trimmed, "lambda")
        })
}
