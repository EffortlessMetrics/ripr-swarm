//! The header of an inserted `if` arm no observed input enters (#11739,
//! RIPR-SPEC-0260, "Inserted arms").
//!
//! `guard_activation.rs` asks whether an input reaches a changed line. The
//! header of an arm runs for every input, so it answered nothing for an edit
//! that inserts the whole arm: click's added `if not arg: continue` read
//! `exposed` on the header while its body read `weakly_exposed`. When no
//! input enters the arm, the owner does what it did before the edit, so the
//! header has the same gap as the body.
//!
//! That holds only while the arm changes nothing by being there. A condition
//! that may raise, a `yield`, and a name the arm makes local each change calls
//! that never enter it, so those keep the header's verdict.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::guard_activation::{GuardedArmGap, python_inserted_arm_gap};
use super::module_constants::mentions_identifier;
use super::related_tests::PythonRelatedCandidate;
use crate::analysis::diff::ChangedLine;
use rustpython_parser::lexer::lex;
use rustpython_parser::{Mode, Parse, Tok, ast};
use std::collections::BTreeSet;

/// The first body line of the arm `header` opens, when the edit inserted the
/// whole arm. `replaces` says whether an added line stands in for an old one.
///
/// `None` when any line of the arm existed before (an `if` wrapped around old
/// code stops that code for the inputs that fail it), when the edit removed a
/// line of the owner that already chose by a value, when an `if` has an
/// `elif` or `else` arm, which runs for exactly those inputs, when the owner
/// itself is new, so it had no earlier behavior to keep, or when the arm
/// changes the owner without running ([`changes_owner_scope`]).
pub(super) fn inserted_arm_body(
    source: &str,
    owner: &PythonOwner,
    header: &ChangedLine,
    added: &[ChangedLine],
    removed: &[ChangedLine],
    replaces: impl Fn(usize) -> bool,
) -> Option<usize> {
    let text = super::arm_activation::strip_comment(&header.text).trim();
    let opens_chain = text.starts_with("if ");
    if !(opens_chain || text.starts_with("elif ")) || !text.ends_with(':') {
        return None;
    }
    let lines = super::line_index::line_index(source);
    let indent = lines.indent(header.line.checked_sub(1)?)?;
    let mut first = None;
    let mut arm = vec![text];
    let mut end = lines.len();
    let inserted = |line: usize, text: &str| {
        !replaces(line)
            && added.iter().any(|other| other.line == line)
            && !removed.iter().any(|old| old.text.trim() == text.trim())
    };
    let owner_line = lines.line(owner.start_line.checked_sub(1)?)?;
    if !inserted(header.line, &header.text) || inserted(owner.start_line, owner_line) {
        return None;
    }
    // Old code of the owner that already chose by a value may have run for the
    // inputs the new condition turns away: `x if n >= 10 else 0` spelled out
    // as `if n > 10:` differs at 10, which never enters the arm.
    let chose_before = removed.iter().any(|old| {
        let text = old.text.trim();
        (owner.start_line..=owner.end_line + 1).contains(&old.new_side_line)
            && !text.starts_with('#')
            && super::boundary::inserted_guard::chooses(text)
    });
    if chose_before {
        return None;
    }
    for index in header.line..lines.len() {
        let text = lines.line(index)?;
        let (masked, _) = lines.triple(index)?;
        if !masked && (text.trim().is_empty() || text.trim_start().starts_with('#')) {
            continue;
        }
        if !masked && lines.indent(index)? <= indent {
            let next = text.trim_start();
            if opens_chain
                && lines.indent(index)? == indent
                && (next.starts_with("elif ") || next.starts_with("else:"))
            {
                return None;
            }
            end = index;
            break;
        }
        if !inserted(index + 1, text) {
            return None;
        }
        first.get_or_insert(index + 1);
        arm.push(text);
    }
    // The owner without the arm. A `pass` stands in for an `if`, which may be
    // all its block holds; an `elif` follows a block that stays.
    // Its other inserted lines stay out of `earlier` too: a second new arm
    // that sets the same name does not show that the name was local before.
    let (mut outside, mut earlier) = (Vec::new(), Vec::new());
    for index in owner.start_line - 1..owner.end_line.min(lines.len()) {
        if index + 1 == header.line && opens_chain {
            earlier.push(format!("{}pass", " ".repeat(indent)));
        }
        if !(header.line - 1..end).contains(&index) {
            let text = lines.line(index)?;
            outside.push(text);
            if !inserted(index + 1, text) {
                earlier.push(text.to_string());
            }
        }
    }
    if changes_owner_scope(owner, &arm, &outside, &earlier) {
        return None;
    }
    first
}

/// Whether an arm changes the owner for inputs that never enter it: a `yield`
/// makes the owner a generator, and a name bound only in the arm is local
/// everywhere, so another line that reads it no longer finds the global. An
/// arm this cannot read counts as one that does. `outside` holds the owner's
/// other lines, `earlier` those of them the edit did not insert.
fn changes_owner_scope(
    owner: &PythonOwner,
    arm: &[&str],
    outside: &[&str],
    earlier: &[String],
) -> bool {
    let Some((header, body)) = arm.split_first() else {
        return true;
    };
    let header = header.strip_prefix("el").unwrap_or(header);
    let text = format!("{header}\n{}\n", body.join("\n"));
    let unread = lex(&text, Mode::Module).any(|token| {
        matches!(
            token,
            Err(_)
                | Ok((
                    Tok::Yield
                        | Tok::Await
                        | Tok::ColonEqual
                        | Tok::Global
                        | Tok::Nonlocal
                        | Tok::Import
                        | Tok::Del
                        | Tok::Match,
                    _
                ))
        )
    });
    let Ok(arm) = ast::Suite::parse(&text, "<inserted-arm>") else {
        return true;
    };
    let mut names = BTreeSet::new();
    super::admission::bound_names(&arm, &mut names);
    names.retain(|name| {
        !owner.parameters.iter().any(|known| known.name == *name)
            && outside.iter().any(|line| mentions_identifier(line, name))
    });
    if unread || names.is_empty() {
        return unread;
    }
    // A keyword argument, a slice bound or a nested function's own local
    // looks like a binding in the text, so the owner's locals are parsed.
    owner_locals(earlier).is_none_or(|locals| !names.is_subset(&locals))
}

/// The names the statements of the function spelled by `lines` bind.
fn owner_locals(lines: &[String]) -> Option<BTreeSet<String>> {
    let text = lines.join("\n") + "\n";
    // A method keeps its indentation under a block of its own.
    let nested = text.starts_with([' ', '\t']);
    let text = if nested {
        format!("if True:\n{text}")
    } else {
        text
    };
    let mut statements = ast::Suite::parse(&text, "<owner>").ok()?;
    if nested && let Some(ast::Stmt::If(block)) = statements.pop() {
        statements = block.body;
    }
    let body = match statements.pop()? {
        ast::Stmt::FunctionDef(function) => function.body,
        ast::Stmt::AsyncFunctionDef(function) => function.body,
        _ => return None,
    };
    let mut names = BTreeSet::new();
    super::admission::bound_names(&body, &mut names);
    Some(names)
}

/// The guarded-arm gap of the inserted arm's body, told about its header on
/// the 0-based line `header`.
pub(super) fn python_inserted_guard_gap(
    owner: &PythonOwner,
    owner_source: &str,
    header: usize,
    body: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    let mut gap =
        python_inserted_arm_gap(owner, owner_source, body, header, related_candidates, focus)?;
    gap.reason = gap.reason.replace(
        "the changed line never executes under an observed input",
        "the inserted arm never runs under an observed input, so no observed call can notice it",
    );
    gap.inserted_header = true;
    Some(gap)
}
