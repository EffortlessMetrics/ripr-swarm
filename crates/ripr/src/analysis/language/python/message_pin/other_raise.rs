//! An edit inside a `raise` that every error assertion reads past.
//!
//! The message-pin reading needs the old and the new message on the changed
//! line. An added `raise`, and one written over several lines, give no such
//! pair:
//!
//! ```python
//! if not roots:
//!     raise ValueError(
//!         f"The {package_name!r} package was not installed in a"
//!         " way that PackageLoader understands."
//!     )
//! ...
//! raise ValueError(f"PackageLoader could not find a {path!r} directory")
//! ```
//!
//! `pytest.raises(ValueError, match="could not find a 'templates' directory")`
//! pins the second `raise`. An edit inside the first one changes only calls
//! that reach it, and a test that reached it would see its message and fail.
//! So when no `match=` pattern of the related tests can match that message,
//! and each can match another `raise` of the function, or neither the old nor
//! the new message, the edit earns no credit. A test whose every call is
//! established to reach the changed `raise` keeps its credit: the new message fails it.
//!
//! The whole statement is read from the owner's source. Its class has to keep
//! its message, no `try` or `with` of the owner may enclose it, and the tests
//! may not translate it. Anything else keeps the reading it had.

use super::*;
use rustpython_parser::ast::Ranged;

/// The gap of a change inside a `raise` that other raises answer for.
pub(in crate::analysis::language::python) fn python_other_raise_gap(
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<MessagePinGap> {
    let source = owner_source?;
    let raises = owner_raises(source, owner)?;
    let changed = raises.iter().find(|raise| raise.holds(line))?;
    let message = changed.message.as_ref()?;
    // A message that is only a value may say anything.
    if !message.text.chars().any(char::is_alphanumeric) {
        return None;
    }
    let others: Vec<&str> = raises
        .iter()
        .filter(|raise| raise.first != changed.first)
        .filter_map(|raise| raise.message.as_ref())
        .map(|message| message.text.as_str())
        .collect();
    let before = old_line_text
        .and_then(|old| old_message(source, owner, line, old, changed))
        .filter(|before| before != message && before.holes == message.holes);

    let mut patterns: Vec<String> = Vec::new();
    let candidates = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle());
    for candidate in candidates {
        let mut reaches: Option<bool> = None;
        for assertion in &candidate.test.assertions {
            if !focus.admits(assertion) {
                continue;
            }
            if assertion.exception_message_membership.is_some() {
                return None;
            }
            if !is_strong_error_variant(assertion) {
                continue;
            }
            if test_side_may_translate(candidate, assertion) || compares_after(assertion) {
                return None;
            }
            let pattern = literal_message_pattern(&assertion.text)?;
            let misses = |text: &str| {
                pattern_is_literal(&pattern)
                    && pattern_reading(&pattern, text) == PatternReading::MissesText
            };
            let elsewhere = pattern_is_literal(&pattern) && others.iter().any(|text| !misses(text));
            let never = before.as_ref().is_some_and(|before| misses(&before.text));
            if !misses(&message.text) || !(elsewhere || never) {
                return None;
            }
            // A test established to reach the changed `raise` reads its message, so
            // the new one fails it, whatever another raise says (#17016).
            if !never
                && *reaches.get_or_insert_with(|| {
                    every_call_reaches(owner, source, changed.first, candidate, focus)
                })
            {
                return None;
            }
            if !patterns.contains(&pattern) {
                patterns.push(pattern);
            }
        }
    }
    if patterns.is_empty()
        || !str_is_message(owner, source, &changed.exception)
        || !owner_raise_unwrapped(owner, owner_source, changed.first)
        || related_tests_may_rebind(related_candidates, &changed.exception)
    {
        return None;
    }
    let shown = shown_message(&message.text);
    let patterns: Vec<String> = patterns.iter().map(|text| format!("`{text}`")).collect();
    Some(MessagePinGap {
        action: "Add a test that reaches this `raise` and matches its message.",
        discriminator: format!("message {shown:?}"),
        reason: format!(
            "no strong related error assertion reaches this `{}`: its message is {shown:?}, and every literal message pattern ({}) needs another one, so it observes a different raise",
            changed.exception,
            patterns.join(", ")
        ),
        matches_neither_only: true,
    })
}

/// Whether `str()` of the raised exception is its message. A module that uses
/// `__dict__` or a parameter named `globals` counts as one that may write its
/// namespace, yet it cannot replace a builtin class it never spells as data.
fn str_is_message(owner: &PythonOwner, source: &str, exception: &str) -> bool {
    builtin_str_is_message(owner, Some(source), exception)
        || (exception != "KeyError"
            && is_builtin_exception(exception)
            && module_facts(source).is_some_and(|facts| facts.never_replaces(source, exception))
            && owner_scope_leaves_unbound(Some(source), owner, &[exception]))
}

fn module_facts(source: &str) -> Option<ModuleBindingFacts> {
    match parse_module_result(Path::new("<module>"), source) {
        Ok(Mod::Module(module)) => Some(ModuleBindingFacts::of(source, &module.body)),
        _ => None,
    }
}

/// Whether the exception is compared after its `with` block, as in
/// `assert str(exc.value) == "..."`.
fn compares_after(assertion: &PythonAssertion) -> bool {
    assertion
        .gate_text
        .strip_prefix(assertion.text.as_str())
        .is_some_and(|rest| {
            rest.lines()
                .any(|line| line.trim_start().starts_with("assert "))
        })
}

/// One `raise` of the owner.
struct OwnerRaise {
    first: usize,
    last: usize,
    exception: String,
    /// `None` where the message is not one readable argument.
    message: Option<Message>,
}

impl OwnerRaise {
    fn holds(&self, line: usize) -> bool {
        (self.first..=self.last).contains(&line)
    }
}

/// The message the changed `raise` had with the old line in place. `None`
/// unless the statement still raises the same class there.
fn old_message(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    old: &str,
    changed: &OwnerRaise,
) -> Option<Message> {
    let at = line.checked_sub(1)?;
    let mut lines: Vec<&str> = source.lines().collect();
    *lines.get_mut(at)? = old;
    let raises = owner_raises(&lines.join("\n"), owner)?;
    raises
        .into_iter()
        .find(|raise| raise.first == changed.first)
        .filter(|raise| raise.exception == changed.exception)?
        .message
}

/// Every `raise Exc(...)` of the owner's own body.
fn owner_raises(source: &str, owner: &PythonOwner) -> Option<Vec<OwnerRaise>> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return None;
    };
    let text = SourceText::new(source);
    let is_owner = |function: &ast::StmtFunctionDef| {
        function.name.as_str() == owner.name
            && line_for_range_start(&text, function.range) == owner.start_line
    };
    let function = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if is_owner(function) => Some(function),
        Stmt::ClassDef(class) => class.body.iter().find_map(|inner| match inner {
            Stmt::FunctionDef(function) if is_owner(function) => Some(function),
            _ => None,
        }),
        _ => None,
    })?;
    let mut raises = Vec::new();
    let mut pending = vec![function.body.as_slice()];
    while let Some(block) = pending.pop() {
        for stmt in block {
            match stmt {
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
                Stmt::Raise(raise) => {
                    let Some(Expr::Call(call)) = raise.exc.as_deref() else {
                        continue;
                    };
                    let Some(exception) = super::super::expr_full_name(&call.func) else {
                        continue;
                    };
                    let message = match call.args.as_slice() {
                        [only] if call.keywords.is_empty() => message_expr(only),
                        _ => None,
                    };
                    raises.push(OwnerRaise {
                        first: line_for_range_start(&text, raise.range()),
                        last: line_for_range_end(&text, raise.range()),
                        exception,
                        message,
                    });
                }
                _ => pending.extend(nested_blocks(stmt)),
            }
        }
    }
    Some(raises)
}

#[cfg(test)]
mod tests;
