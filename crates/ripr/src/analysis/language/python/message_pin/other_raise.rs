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
//! the new message, the edit earns no credit.
//!
//! A pattern that the old message satisfied is different: the new message
//! fails a test that reaches the changed `raise`. Credit is then withheld only
//! where every call of the test is read to miss that `raise`. An added `raise`
//! has no old message, so a test of the version before it ended in another
//! `raise`; there credit is also withheld where the reach is not read, unless
//! every `raise` the pattern matches is read to be missed.
//!
//! The whole statement is read from the owner's source. Its class has to keep
//! its message, no `try` or `with` of the owner may enclose it, and the tests
//! may not translate it. Anything else keeps the reading it had.

use super::super::guard_activation;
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
    let others: Vec<(usize, &str)> = raises
        .iter()
        .filter(|raise| raise.first != changed.first)
        .filter_map(|raise| Some((raise.first, raise.message.as_ref()?.text.as_str())))
        .collect();
    let before = old_line_text
        .and_then(|old| old_message(source, owner, line, old, changed))
        .filter(|before| before != message && before.holes == message.holes);

    let mut patterns: Vec<String> = Vec::new();
    let mut reach_unread = false;
    let candidates = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle());
    for candidate in candidates {
        let mut missed: Option<bool> = None;
        for (assertion, pattern) in named_pattern::with_patterns(candidate.test) {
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
            let pattern = pattern?;
            let misses = |text: &str| {
                pattern_is_read(&pattern)
                    && pattern_reading(&pattern, text) == PatternReading::MissesText
            };
            let answering: Vec<usize> = others
                .iter()
                .filter(|(_, text)| pattern_is_read(&pattern) && !misses(text))
                .map(|(first, _)| *first)
                .collect();
            let never = before.as_ref().is_some_and(|before| misses(&before.text));
            if !misses(&message.text) || (answering.is_empty() && !never) {
                return None;
            }
            let calls_miss =
                |first: usize| every_call_misses(owner, source, first, candidate, focus);
            // The pattern may have matched before the edit, so a test that
            // reaches the changed `raise` notices the new message (#17016).
            if !never && !*missed.get_or_insert_with(|| calls_miss(changed.first)) {
                let added = old_line_text.is_none();
                if !added
                    || block_reaches(owner, source, changed.first, candidate, assertion, focus)
                    || answering.iter().all(|first| calls_miss(*first))
                {
                    return None;
                }
                reach_unread = true;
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
    let patterns = patterns.join(", ");
    let (reach, answer) = if reach_unread {
        ("is read to reach", "another raise can answer it")
    } else {
        ("reaches", "it observes a different raise")
    };
    Some(MessagePinGap {
        action: "Add a test that reaches this `raise` and matches its message.",
        discriminator: format!("message {shown:?}"),
        reason: format!(
            "no strong related error assertion {reach} this `{}`: its message is {shown:?}, and every literal message pattern ({patterns}) needs another one, so {answer}",
            changed.exception,
        ),
        matches_neither_only: true,
    })
}

/// Whether every call of the test is read to end without the `raise` at
/// `raise_line`. A call that is not read may reach it.
fn every_call_misses(
    owner: &PythonOwner,
    source: &str,
    raise_line: usize,
    candidate: &PythonRelatedCandidate<'_>,
    focus: &PythonAssertionFocus,
) -> bool {
    !owner_bound_to_local(owner, &candidate.test.body_text)
        && guard_activation::python_guarded_arm_gap(
            owner,
            source,
            raise_line,
            std::slice::from_ref(candidate),
            focus,
        )
        .is_some()
}

/// Whether every call in the block of `assertion` is read to reach the `raise`
/// at `raise_line`. A call of the test outside the block raises nothing.
fn block_reaches(
    owner: &PythonOwner,
    source: &str,
    raise_line: usize,
    candidate: &PythonRelatedCandidate<'_>,
    assertion: &PythonAssertion,
    focus: &PythonAssertionFocus,
) -> bool {
    !owner_bound_to_local(owner, &candidate.test.body_text)
        && guard_activation::python_calls_between_enter_line(
            owner,
            source,
            raise_line,
            candidate,
            block_lines(assertion),
            focus,
        )
}

/// Whether the block of `assertion` is one call of the owner that is read to
/// end without the `raise` at `raise_line`, perhaps in another `raise`.
pub(super) fn block_misses(
    owner: &PythonOwner,
    source: &str,
    raise_line: usize,
    candidate: &PythonRelatedCandidate<'_>,
    assertion: &PythonAssertion,
    focus: &PythonAssertionFocus,
) -> bool {
    block_is_one_call(owner, assertion)
        && !owner_bound_to_local(owner, &candidate.test.body_text)
        && (guard_activation::python_calls_between_miss_line(
            owner,
            source,
            raise_line,
            candidate,
            block_lines(assertion),
            focus,
        ) || owner_raises(source, owner).is_some_and(|raises| {
            raises
                .iter()
                .filter(|raise| !raise.holds(raise_line))
                .any(|raise| block_reaches(owner, source, raise.first, candidate, assertion, focus))
        }))
}

/// Whether the `with` block of `assertion` holds one call of the owner and
/// nothing else, so no other statement can run the changed line.
fn block_is_one_call(owner: &PythonOwner, assertion: &PythonAssertion) -> bool {
    let Some(block) = assertion
        .exception_body_end
        .and_then(|end| assertion.gate_text.get(..end))
        .and_then(|text| text.strip_prefix(assertion.text.as_str()))
    else {
        return false;
    };
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<block>"), block.trim()) else {
        return false;
    };
    let value = match module.body.as_slice() {
        [Stmt::Expr(statement)] => &statement.value,
        [Stmt::Assign(statement)] => &statement.value,
        _ => return false,
    };
    let call = match value.as_ref() {
        Expr::Await(awaited) => awaited.value.as_ref(),
        value => value,
    };
    matches!(call, Expr::Call(call) if match call.func.as_ref() {
        Expr::Name(name) => name.id.as_str() == owner.name,
        Expr::Attribute(attribute) => attribute.attr.as_str() == owner.name,
        _ => false,
    })
}

/// The lines of the test that the `with` block of `assertion` takes.
fn block_lines(assertion: &PythonAssertion) -> std::ops::Range<usize> {
    let end = assertion
        .exception_body_end
        .unwrap_or(assertion.gate_text.len());
    let height = assertion
        .gate_text
        .get(..end)
        .map_or(1, |block| block.lines().count().max(1));
    assertion.line..assertion.line + height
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
