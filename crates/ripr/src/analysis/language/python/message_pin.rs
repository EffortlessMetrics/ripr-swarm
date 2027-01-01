//! Message-pin evidence for the Python preview adapter (#9185).
//!
//! A changed `raise Exc("old message")` -> `raise Exc("new message")` is
//! discriminated by an exception assertion only when the assertion's
//! `match=` / expected-regex pattern accepts one message and rejects the
//! other. A plain literal pattern that matches BOTH messages (the unchanged
//! prefix `negative value` of `negative value: must be at least zero`) pins
//! only the exception class, as the call without a pattern does, so a strong
//! error-variant oracle does not discriminate the message change.
//!
//! RIPR-SPEC-0238 rule 2 reads the context-free trivial patterns (`''`,
//! `.*`, alternations). This gate adds the change-aware reading: the old and
//! the new message are both known from the diff, so the pattern is evaluated
//! against each. It engages only when static evidence can read everything it
//! needs: a message-only change of one single-argument literal `raise`, and
//! for EVERY strong error-variant assertion of every strong related test a
//! pattern written as a literal or as `re.escape("...")` whose syntax
//! `pattern.rs` reads (#17973, #20809). Other regex syntax (alternatives,
//! counted groups, look-around), a computed pattern, an unreadable message, a
//! `str(exc.value) == ...` comparison or other assertion shape fails open and
//! keeps the existing verdict.
//!
//! The message may also be an f-string or a literal `%` / `str.format`
//! template (#17760). Each interpolated value is an unknown run of text,
//! read only when the old and the new message interpolate the same values
//! the same way. A pattern then counts as matching a message when it matches
//! inside one literal run, whatever the values are, and as matching neither
//! when no match can touch a literal character, so its outcome depends on
//! the values alone and is the same for the old and the new text. Any other
//! reading (a match that may straddle a value and the edited text) fails
//! open.
//!
//! A literal pattern that matches NEITHER message cannot pass against the
//! changed raise before or after the edit. The related test passes before the
//! edit, so it pins a different raise (#16972: a sibling `raise` whose
//! `assertRaisesRegex` shares the owner; #17580: a raise in a callee) and
//! counts as not discriminating, alongside the match-both patterns. That
//! reading needs `str()` of the raised exception to be its one message
//! argument, so it applies only to an untouched builtin class other than
//! `KeyError`, or to a same-file class that only names such a builtin as its
//! base (`class ParseError(ValueError): pass`, #17973), and only when no
//! `try` / `with` of the owner encloses the changed raise (it could re-raise
//! the message wrapped); otherwise it fails open as before. Under the same
//! conditions, an assertion that expects only builtin classes the raised class
//! is not an instance of (`pytest.raises(IndexError)` against
//! `raise ValueError(..)`) never catches the changed raise and counts as not
//! discriminating as well (#17580).
//!
//! A literal pattern that matches the old message and rejects the new one can
//! also be non-discriminating when an unchanged sibling raise still carries
//! that same old message (#17016): the assertion may pass on the sibling
//! without reaching the edited raise. It keeps credit only when static
//! evidence establishes that every strong owner call represented by the
//! candidate reaches the edited raise before any same-message sibling. The
//! proof is deliberately strict; when it cannot establish reach, the pattern
//! counts as non-discriminating (a possible missed credit, never a false
//! `exposed`).
//!
//! The same reading covers the two-step form `msg = "..."` then
//! `raise Exc(msg)` (the attrs `default_if_none` instance of #9185). The
//! changed line is then a plain assignment, and the message is resolved
//! through the raise only when the owner mentions the name exactly twice: the
//! assignment and one single-line `raise Exc(name)`. Any other mention (a
//! rebind, a second use, a nested scope, a keyword) or dynamic scope access
//! leaves the message unresolved and keeps the existing verdict.
//!
//! The same reading covers a message-only edit of a multi-line
//! `raise Exc(\n    "message"\n)` when the changed line is the lone string
//! literal between the opening `raise Exc(` and the closing `)`, or the
//! lone message followed by that `)` on the same line.
//!
//! A `raise` with several arguments is read by `several_arguments.rs`
//! (#22772): the other arguments are unknown text around the message.

use super::admission::nested_blocks;
use super::assertion_selection::PythonAssertionFocus;
use super::exception_variant::{
    builtin_exception_ancestors, builtin_exception_parent, builtin_new_outside_local_old,
    expected_classes, known_not_subclass, old_class_outside, owner_scope_leaves_unbound,
    raised_type_name,
};
use super::module_constants::{
    ModuleBindingFacts, assigned_attributes, body_rebinds_name, function_binds_name_once,
    visit_exprs_in_statements, visit_statements, walk_expr,
};
use super::related_tests::{
    PythonRelatedCandidate, exception_body_observes_token, import_source_module_matches_owner,
    module_name_identifies_owner_for,
};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start};
use super::{PythonAssertion, PythonOwner};
use crate::analysis::language::python::rustpython_substrate::{Mode, Parse, Tok, lexer::lex};
use crate::domain::{OracleKind, OracleStrength};
use pattern::Pattern;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::path::Path;

pub(super) mod silent_argument;

pub(super) mod argument_raise;
pub(super) mod local_read;
pub(super) mod membership;
pub(super) mod other_raise;
mod owner_run;
mod several_arguments;

/// Why a message-only change to a `raise` is not discriminated.
pub(super) struct MessagePinGap {
    /// The changed message a distinguishing `match=` pattern must reject
    /// the old text for.
    pub(super) discriminator: String,
    /// Which patterns accept both messages.
    pub(super) reason: String,
    /// What a distinguishing assertion must do.
    pub(super) action: &'static str,
    /// Every strong assertion carries a pattern that matches neither message.
    /// Where an argument call can raise first, `argument_raise` names that
    /// cause instead.
    pub(super) matches_neither_only: bool,
}

/// Evidence that every strong error-variant assertion pins the changed
/// `raise` with a literal pattern that accepts the old and the new message
/// alike, or that accepts neither and so pins another raise (#16972). `None`
/// when the change is not a readable message-only edit, when no strong
/// error-variant assertion exists, or when any one of them is not readable or
/// tells the two messages apart.
pub(super) fn python_message_pin_gap(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<MessagePinGap> {
    let old_line_text = old_line_text?;
    let lone = changed_message(line_text, old_line_text, owner, owner_source, line);
    let argument = if lone.is_none() {
        several_arguments::argument_message(line_text, old_line_text, owner_source, line)
    } else {
        None
    };
    let argument_raise_line = argument.as_ref().map(|argument| argument.raise_line);
    let (new_exception, old_message, new_message) =
        lone.or_else(|| argument.map(|read| (read.exception, read.old, read.new)))?;
    if old_message == new_message {
        return None;
    }
    let membership = membership::has_membership(related_candidates)
        .then(|| {
            membership::MembershipChange::read(line_text, old_line_text, owner, owner_source, line)
        })
        .flatten();
    let mut both: Vec<String> = Vec::new();
    let mut neither: Vec<String> = Vec::new();
    let mut other_class: Vec<String> = Vec::new();
    let mut unreached: Vec<String> = Vec::new();
    let mut same_message_sibling: Option<bool> = None;
    // `str()` of the changed raise is its one message argument, the raise
    // reaches the owner's caller unwrapped, and no related test rebinds the
    // class. The matches-neither and other-class readings below both need it.
    let mut str_memo: Option<bool> = None;
    let mut message_is_str = || {
        *str_memo.get_or_insert_with(|| {
            builtin_str_is_message(owner, owner_source, &new_exception)
                && changed_raise_line(line_text, old_line_text, owner, owner_source, line)
                    .is_some_and(|raise_line| {
                        owner_raise_unwrapped(owner, owner_source, raise_line)
                    })
                && !related_tests_may_rebind(related_candidates, &new_exception)
        })
    };
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let mut candidate_reaches_raise: Option<bool> = None;
        for assertion in &candidate.test.assertions {
            if !focus.admits(assertion) {
                continue;
            }
            if let (Some(members), Some(change)) =
                (&assertion.exception_message_membership, &membership)
            {
                let accepts = match change.held_by(members) {
                    (true, true) => Some(&mut both),
                    (false, false) => Some(&mut neither),
                    (false, true) => return None,
                    (true, false) if change.is_pinned_by(candidate, assertion) => return None,
                    // Another raise may pass this check, so it is no pin.
                    (true, false) => None,
                };
                let pattern = format!(
                    "membership in ({})",
                    members
                        .iter()
                        .map(|member| format!("{member:?}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                if let Some(accepts) = accepts
                    && !accepts.contains(&pattern)
                {
                    accepts.push(pattern);
                }
            }
            if !is_strong_error_variant(assertion) {
                continue;
            }
            // An assertion that expects only builtin classes the changed raise
            // is not an instance of (`pytest.raises(IndexError)` against a
            // `raise ValueError(..)`) never catches that raise, with the old
            // message or the new one, so it observes a different raise
            // whatever its pattern or joined comparison (#17580). Each
            // expected name must be an untouched builtin in the test module.
            // Both readings below assume the raise reaches the assertion as
            // raised. Test-side code may catch it on the way and re-raise it
            // with another class or text (`except ValueError as e: raise
            // IndexError(str(e))`), so they fail open when it may (#17580
            // review).
            let translated = test_side_may_translate(candidate, assertion);
            if !translated
                && let Some(classes) = expected_classes(&assertion.text)
                && !classes.is_empty()
                && classes.iter().all(|class| {
                    builtin_class_cannot_catch(class, &new_exception)
                        && builtin_unbound_in_test(candidate, class)
                })
                && message_is_str()
            {
                let shown = classes.join(", ");
                if !other_class.contains(&shown) {
                    other_class.push(shown);
                }
                continue;
            }
            // A comparison joined after the `with` (rule 14, `assert
            // str(exc.value) == "..."`) is a second discriminator this gate
            // does not evaluate, so it fails open.
            if assertion
                .gate_text
                .strip_prefix(assertion.text.as_str())
                .is_some_and(|rest| {
                    rest.lines()
                        .any(|line| line.trim_start().starts_with("assert "))
                })
            {
                return None;
            }
            let pattern = literal_message_pattern(&assertion.text)?;
            if !pattern_is_read(&pattern) {
                return None;
            }
            // With several arguments or a pattern in regex syntax no reader of
            // the caught exception (`local_read.rs`) says whether a later
            // line checks the message.
            if (argument_raise_line.is_some() || !pattern_is_literal(&pattern))
                && several_arguments::reads_caught_exception(&candidate.test.body_text)
            {
                return None;
            }
            // With several arguments no reader of the caught exception
            // (`local_read.rs`) says whether a later line checks the message.
            if argument_raise_line.is_some()
                && several_arguments::reads_caught_exception(&candidate.test.body_text)
            {
                return None;
            }
            let readings = (
                pattern_reading(&pattern, &old_message),
                pattern_reading(&pattern, &new_message),
            );
            // #17016: a stale pattern matching the old message can pass on an
            // unchanged sibling raise that still carries that message. It
            // discriminates the edit only when this candidate is statically
            // established to reach the changed raise; otherwise it is another
            // non-discriminating pattern.
            if matches!(readings.0, PatternReading::Matches)
                && !matches!(readings.1, PatternReading::Matches)
                && let Some(raise_line) = argument_raise_line.or_else(|| {
                    changed_raise_start(line_text, old_line_text, owner, owner_source, line)
                })
                && *same_message_sibling.get_or_insert_with(|| {
                    owner_has_same_message_sibling(
                        owner,
                        owner_source,
                        raise_line,
                        &new_exception,
                        &old_message,
                    )
                })
            {
                let reaches = *candidate_reaches_raise.get_or_insert_with(|| {
                    owner_source.is_some_and(|source| {
                        every_call_reaches(owner, source, raise_line, candidate, focus)
                    })
                });
                if reaches {
                    return None;
                }
                if !unreached.contains(&pattern) {
                    unreached.push(pattern);
                }
                continue;
            }
            let bucket = match readings {
                (PatternReading::Matches, PatternReading::Matches) => &mut both,
                // #16972: a pattern that matches neither message cannot pass
                // against this raise before or after the edit. The related
                // test passes before the edit, so the exception it catches
                // comes from a different raise (a sibling of the owner or one
                // in a callee). It is read only when the raised class is an
                // untouched builtin whose `str()` is its one message argument;
                // anything else (a custom `__str__`, `KeyError`'s quoting)
                // fails open. No `try` / `with` of the owner may enclose the
                // changed raise, since it could catch it and re-raise it with
                // text the pattern does match (#17580 dropped the earlier
                // sibling-raise requirement: a callee's raise is pinned the
                // same way).
                (PatternReading::MissesText, PatternReading::MissesText)
                    if !translated && message_is_str() =>
                {
                    &mut neither
                }
                // One message matches and the other does not: the assertion
                // tells them apart (or is unreadable as either).
                _ => return None,
            };
            if !bucket.contains(&pattern) {
                bucket.push(pattern);
            }
        }
    }
    if both.is_empty() && neither.is_empty() && other_class.is_empty() && unreached.is_empty() {
        return None;
    }
    let around = |message: &str| {
        if argument_raise_line.is_some() {
            shown_message(message.trim_matches(HOLE))
        } else {
            shown_message(message)
        }
    };
    let interpolated = old_message.contains(HOLE) || new_message.contains(HOLE);
    let old_message = around(&old_message);
    let new_message = around(&new_message);
    let text = if argument_raise_line.is_some() {
        " outside the other arguments"
    } else if interpolated {
        " outside their interpolated values"
    } else {
        ""
    };
    // Another argument may hold the text such a pattern finds.
    let observes = if argument_raise_line.is_some() {
        "does not read the changed text"
    } else {
        "observes a different raise"
    };
    let names = |patterns: &[String]| {
        patterns
            .iter()
            .map(|pattern| format!("`{pattern}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let pattern_reason = match (both.is_empty(), neither.is_empty()) {
        (true, true) => None,
        (false, true) => Some(format!(
            "every strong related error assertion pins `{new_exception}` with a literal message pattern ({}) that matches the old message {old_message:?} and the new message {new_message:?} alike, so it pins only the exception class",
            names(&both)
        )),
        (true, false) => Some(format!(
            "no strong related error assertion pins this `{new_exception}` message: every literal message pattern ({}) matches neither the old message {old_message:?} nor the new message {new_message:?}{text}, so it {observes}",
            names(&neither)
        )),
        (false, false) => Some(format!(
            "no strong related error assertion tells the messages apart: the literal message patterns ({}) match the old message {old_message:?} and the new message {new_message:?} alike, and ({}) match neither{text}, so each pins only the exception class or a different raise",
            names(&both),
            names(&neither)
        )),
    };
    let separate_reason = match (pattern_reason, other_class.is_empty()) {
        (None, true) => None,
        (Some(reason), true) => Some(reason),
        (Some(reason), false) => Some(format!(
            "{reason}; other strong related error assertions expect only another exception class ({}), which never catches this `{new_exception}` raise",
            names(&other_class)
        )),
        (None, false) => Some(format!(
            "no strong related error assertion pins this `{new_exception}` message: every one expects another exception class ({}), which never catches this raise",
            names(&other_class)
        )),
    };
    let (reason, action) = if unreached.is_empty() {
        (
            separate_reason?,
            "Add a `match=` pattern that the old message does not satisfy.",
        )
    } else {
        let sibling = format!(
            "the literal message patterns ({}) match the old message {old_message:?} and reject the new message {new_message:?}, but an unchanged sibling raise carries the old message and static evidence does not place the assertion's owner call at the changed raise",
            names(&unreached)
        );
        (
            separate_reason.map_or_else(
                || {
                    format!(
                        "no strong related error assertion is established to discriminate this `{new_exception}` message edit: {sibling}"
                    )
                },
                |reason| format!("{reason}; of the others, {sibling}"),
            ),
            "Call the owner with input that reaches this raise, and assert a message pattern the old message does not satisfy.",
        )
    };
    Some(MessagePinGap {
        action,
        discriminator: format!("message {new_message:?}"),
        reason,
        matches_neither_only: both.is_empty() && other_class.is_empty() && unreached.is_empty(),
    })
}

/// Whether `str()` of a `raise Exc("message")` is exactly `message`: `Exc` is
/// a builtin exception class (not `KeyError`, which quotes its argument) that
/// neither the owner module nor the owner's own scope binds, or a plain
/// same-file subclass of one ([`plain_message_class`]), so a custom
/// `__str__` cannot reshape the text an `assertRaisesRegex` / `match=`
/// pattern searches.
fn builtin_str_is_message(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    exception: &str,
) -> bool {
    if exception == "KeyError" {
        return false;
    }
    let Some(source) = owner_source else {
        return false;
    };
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return false;
    };
    let facts = ModuleBindingFacts::of(source, &module.body);
    let class_keeps_message = if is_builtin_exception(exception) {
        facts.unbound(exception) || unbound_but_for_instance_dicts(source, &module.body, exception)
    } else {
        plain_message_class(exception, &module.body, &facts, 0)
    };
    class_keeps_message && owner_scope_leaves_unbound(Some(source), owner, &[exception])
}

/// Whether `name` is unbound in a module whose only namespace writers are
/// instance `__dict__` reads ([`instance_dict_reads`]; the cachetools
/// `cached` instance of #21137). Those write an instance, not the module, so
/// the builtin stays. Any other writer (`globals()`, `vars`, `exec`,
/// `setattr`, `sys.modules`, a `__dict__` of any other receiver) keeps the
/// module unread: it can copy a replacement in without spelling the name
/// (`globals().update(vars(shim))`).
fn unbound_but_for_instance_dicts(source: &str, statements: &[Stmt], name: &str) -> bool {
    const WRITE: &str = "__dict__";
    let is_word = |c: char| c == '_' || c.is_alphanumeric();
    let mut without = String::with_capacity(source.len());
    let mut spelled = 0;
    let mut rest = source;
    while let Some(at) = rest.find(WRITE) {
        let own_word = !rest[..at].chars().next_back().is_some_and(is_word)
            && !rest[at + WRITE.len()..].chars().next().is_some_and(is_word);
        without.push_str(&rest[..at]);
        // Same length, so every other offset of the text stays put.
        without.push_str(if own_word { "instance" } else { WRITE });
        spelled += usize::from(own_word);
        rest = &rest[at + WRITE.len()..];
    }
    without.push_str(rest);
    // Every spelling is one of the reads, so none sits in a string, a
    // comment or under another receiver.
    if spelled == 0 || source.contains(":=") || instance_dict_reads(statements) != Some(spelled) {
        return false;
    }
    // `module.__class__ = Mod` would make a method's `self` the module.
    let facts = ModuleBindingFacts::of(&without, statements);
    !facts.assigns_dunder() && facts.unbound(name)
}

/// How many `receiver.__dict__` reads the module's methods hold, or None
/// when one of them may name something other than an instance. A read counts
/// in an undecorated `def` directly in a top-level class, which the class
/// body does not rebind by a plain `load = staticmethod(load)` statement
/// (an annotated, tuple or alias rebinding still needs an explicit call
/// handing the method a module, which is not read), with no nested
/// `def` or `class` and no `lambda` or comprehension binding the receiver's
/// name, whose receiver is the method's first parameter without a default
/// (`self.__dict__.update(state)` in a `__setstate__`) or a local made by
/// `copy = cls.__new__(cls)`, bound once in the method and not declared
/// `global`. An explicit call that hands the method a module as its `self`
/// (`Box.__setstate__(module, state)`), the method bound to a module by
/// other means and a `__new__` that returns a module are not read.
fn instance_dict_reads(statements: &[Stmt]) -> Option<usize> {
    let mut reads = 0;
    for stmt in statements {
        let Stmt::ClassDef(class) = stmt else {
            continue;
        };
        for member in &class.body {
            let Stmt::FunctionDef(method) = member else {
                continue;
            };
            let found = method_instance_dict_reads(method)?;
            // `load = staticmethod(load)` frees the first parameter.
            if found > 0
                && class
                    .body
                    .iter()
                    .any(|other| assigns_name(other, method.name.as_str()))
            {
                return None;
            }
            reads += found;
        }
    }
    Some(reads)
}

fn assigns_name(stmt: &Stmt, name: &str) -> bool {
    let Stmt::Assign(assign) = stmt else {
        return false;
    };
    assign
        .targets
        .iter()
        .any(|target| matches!(target, Expr::Name(bound) if bound.id.as_str() == name))
}

fn method_instance_dict_reads(method: &ast::StmtFunctionDef) -> Option<usize> {
    let mut receivers: Vec<Option<String>> = Vec::new();
    // Names a `lambda`, a comprehension or a walrus inside the method binds.
    let mut shadows: Vec<String> = Vec::new();
    visit_exprs_in_statements(&method.body, &mut |expr| match expr {
        Expr::Attribute(attribute) if attribute.attr.as_str() == "__dict__" => {
            receivers.push(match attribute.value.as_ref() {
                Expr::Name(name) => Some(name.id.to_string()),
                _ => None,
            });
        }
        Expr::Lambda(lambda) => {
            let args = &lambda.args;
            shadows.extend(
                args.posonlyargs
                    .iter()
                    .chain(&args.args)
                    .chain(&args.kwonlyargs)
                    .map(|arg| arg.def.arg.to_string())
                    .chain(args.vararg.iter().map(|arg| arg.arg.to_string()))
                    .chain(args.kwarg.iter().map(|arg| arg.arg.to_string())),
            );
        }
        Expr::ListComp(ast::ExprListComp { generators, .. })
        | Expr::SetComp(ast::ExprSetComp { generators, .. })
        | Expr::DictComp(ast::ExprDictComp { generators, .. })
        | Expr::GeneratorExp(ast::ExprGeneratorExp { generators, .. }) => {
            for generator in generators {
                walk_expr(&generator.target, &mut |part| {
                    if let Expr::Name(name) = part {
                        shadows.push(name.id.to_string());
                    }
                });
            }
        }
        Expr::NamedExpr(named) => {
            if let Expr::Name(name) = named.target.as_ref() {
                shadows.push(name.id.to_string());
            }
        }
        _ => {}
    });
    if receivers.is_empty() {
        return Some(0);
    }
    let mut nested = false;
    visit_statements(&method.body, &mut |stmt| {
        nested |= matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        );
    });
    let shadowed = receivers
        .iter()
        .flatten()
        .any(|receiver| shadows.contains(receiver));
    if shadowed || nested || !method.decorator_list.is_empty() {
        return None;
    }
    let first = method
        .args
        .posonlyargs
        .iter()
        .chain(&method.args.args)
        .next()
        .filter(|arg| arg.default.is_none())
        .map(|arg| arg.def.arg.as_str());
    let instance = |receiver: &str| {
        function_binds_name_once(&method.args, &method.body, receiver)
            && !body_rebinds_name(&method.body, receiver)
            && (first == Some(receiver) || assigned_fresh_object(&method.body, receiver))
    };
    let reads = receivers.len();
    // Each distinct receiver is read once, however often the method uses it.
    receivers.sort();
    receivers.dedup();
    receivers
        .iter()
        .all(|receiver| receiver.as_deref().is_some_and(instance))
        .then_some(reads)
}

/// Whether the method assigns `name = cls.__new__(...)` for a bare `cls`,
/// the way a `__copy__` makes its copy. A class whose `__new__` hands back a
/// module is not read.
fn assigned_fresh_object(body: &[Stmt], name: &str) -> bool {
    let mut fresh = false;
    visit_statements(body, &mut |stmt| {
        let Stmt::Assign(assign) = stmt else {
            return;
        };
        let ([Expr::Name(target)], Expr::Call(call)) =
            (assign.targets.as_slice(), assign.value.as_ref())
        else {
            return;
        };
        fresh |= target.id.as_str() == name
            && matches!(
                call.func.as_ref(),
                Expr::Attribute(callee)
                    if callee.attr.as_str() == "__new__"
                        && matches!(callee.value.as_ref(), Expr::Name(_))
            );
    });
    fresh
}

fn is_builtin_exception(name: &str) -> bool {
    name == "BaseException" || builtin_exception_parent(name).is_some()
}

/// Whether `name` is a same-file exception class that cannot reshape its
/// message (#17973): bound exactly once in the module, by a top-level
/// `class` with no decorator or keyword, one base and a body of only `pass`,
/// `...` or a docstring, whose base is an unbound builtin exception class
/// other than `KeyError` or another such class. `str()` of
/// `raise ParseError("message")` is then `message`, as for the builtin. A
/// class with any method or attribute, several bases, an imported base or a
/// second binding is not read, and neither is any class of a module that
/// assigns a dunder attribute (`ParseError.__str__ = render`).
fn plain_message_class(
    name: &str,
    module_body: &[Stmt],
    facts: &ModuleBindingFacts,
    depth: usize,
) -> bool {
    if depth >= 4 || !facts.bound_once(name) || facts.assigns_dunder() {
        return false;
    }
    let Some(class) = module_body.iter().find_map(|statement| match statement {
        Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
        _ => None,
    }) else {
        return false;
    };
    let body_is_empty = class.body.iter().all(|statement| match statement {
        Stmt::Pass(_) => true,
        Stmt::Expr(expr) => matches!(
            expr.value.as_ref(),
            Expr::Constant(ast::ExprConstant {
                value: ast::Constant::Str(_) | ast::Constant::Ellipsis,
                ..
            })
        ),
        _ => false,
    });
    let [Expr::Name(base)] = class.bases.as_slice() else {
        return false;
    };
    let base = base.id.as_str();
    body_is_empty
        && class.decorator_list.is_empty()
        && class.keywords.is_empty()
        && base != "KeyError"
        && if is_builtin_exception(base) {
            facts.unbound(base)
        } else {
            plain_message_class(base, module_body, facts, depth + 1)
        }
}

/// Whether any related test may rebind `exception` where the owner looks it
/// up, read from syntactic writes only (#16972 review). The test's file
/// assigning that attribute anywhere (top level, `setUp`, the body:
/// `subject.ValueError = Tagged`) comes from the shared rebinding facts; the
/// test body and its requested fixtures are read for an attribute assignment
/// to the name and for a writer call whose argument names it
/// ([`writer_call_names`]); and any `patch` decorator fails open, since only
/// its name is kept. A word or string elsewhere (a regex literal
/// `"ValueError"`, `msg="patch"`, a callee such as `dispatch`) is not a write.
/// A rebound class may give `str()` other text than the message, so a
/// pattern matching neither raw message can still tell the edit apart.
fn related_tests_may_rebind(
    related_candidates: &[PythonRelatedCandidate<'_>],
    exception: &str,
) -> bool {
    related_candidates.iter().any(|candidate| {
        let rebinding = &candidate.test.constant_rebinding;
        rebinding
            .attributes
            .iter()
            .chain(rebinding.foreign_attributes.iter())
            .any(|attribute| attribute == exception)
            || candidate
                .test
                .decorators
                .iter()
                .any(|decorator| decorator.split('.').any(|part| part == "patch"))
            || std::iter::once(candidate.test.body_text.as_str())
                .chain(
                    candidate
                        .test
                        .fixture_defs
                        .iter()
                        .map(|def| def.body_text.as_str()),
                )
                .any(|text| text_may_rebind(text, exception))
    })
}

/// Whether `text` (a test body or a fixture body) writes `exception` as a
/// binding: an attribute assignment target (`subject.ValueError = Tagged`,
/// from the shared [`assigned_attributes`]) or a writer call that names it
/// ([`writer_call_names`]). Text that does not parse or lex fails open.
fn text_may_rebind(text: &str, exception: &str) -> bool {
    assigned_attributes(text).is_none_or(|names| names.iter().any(|name| name == exception))
        || writer_call_names(text, exception)
}

/// Whether a namespace-writer call in `text` names `exception` in its own
/// arguments: `setattr(subject, "ValueError", ..)`, `delattr(..)`,
/// `monkeypatch.setattr("mod.ValueError", ..)`, `patch("mod.ValueError")`,
/// `patch.object(subject, "ValueError", ..)`, `patch.multiple(subject,
/// ValueError=..)`, `patch.dict(vars(subject), {"ValueError": ..})`, or a
/// subscript write `vars(subject)["ValueError"] = ..`. A string argument
/// counts when it is the name or a dotted path ending in it. Lexing errors
/// fail open.
fn writer_call_names(text: &str, exception: &str) -> bool {
    let Some(tokens) = writer_tokens(text.trim()) else {
        return true;
    };
    let dotted_tail = format!(".{exception}");
    let names_exception = |value: &str| value == exception || value.ends_with(&dotted_tail);
    let name_at = |index: usize| match tokens.get(index) {
        Some(Tok::Name { name }) => Some(name.as_str()),
        _ => None,
    };
    for (index, token) in tokens.iter().enumerate() {
        // A subscript write: `[` "ValueError" `]` `=`.
        if let Tok::String { value, .. } = token
            && value == exception
            && index > 0
            && matches!(tokens.get(index - 1), Some(Tok::Lsqb))
            && matches!(tokens.get(index + 1), Some(Tok::Rsqb))
            && matches!(tokens.get(index + 2), Some(Tok::Equal))
        {
            return true;
        }
        let Some(name) = name_at(index) else {
            continue;
        };
        let after_patch = index >= 2
            && matches!(tokens.get(index - 1), Some(Tok::Dot))
            && name_at(index - 2) == Some("patch");
        let writer = matches!(name, "setattr" | "delattr" | "patch")
            || (after_patch && matches!(name, "object" | "multiple" | "dict"));
        if !writer || !matches!(tokens.get(index + 1), Some(Tok::Lpar)) {
            continue;
        }
        let mut depth = 0_usize;
        for (offset, argument) in tokens[index + 1..].iter().enumerate() {
            match argument {
                Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
                Tok::Rpar | Tok::Rsqb | Tok::Rbrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                Tok::String { value, .. } if names_exception(value) => return true,
                Tok::Name { name }
                    if name == exception
                        && depth == 1
                        && matches!(tokens.get(index + 2 + offset), Some(Tok::Equal)) =>
                {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

/// The body of the function or async function identified by `is_owner`,
/// wherever a statically live conditional, class, or enclosing scope nested
/// its definition. Nested definitions are searched because owner discovery
/// treats them as owners; the exact start line keeps same-named scopes apart.
fn owner_body<'a>(
    statements: &'a [Stmt],
    is_owner: &impl Fn(&str, rustpython_parser::text_size::TextRange) -> bool,
) -> Option<&'a [Stmt]> {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) if is_owner(function.name.as_str(), function.range) => {
                return Some(function.body.as_slice());
            }
            Stmt::AsyncFunctionDef(function)
                if is_owner(function.name.as_str(), function.range) =>
            {
                return Some(function.body.as_slice());
            }
            _ => {}
        }
        for block in nested_blocks(stmt) {
            if let Some(body) = owner_body(block, is_owner) {
                return Some(body);
            }
        }
    }
    None
}

/// Whether every owner call of the candidate's strong assertions is established
/// to reach the `raise` that starts at `raise_line` (#17016).
fn every_call_reaches(
    owner: &PythonOwner,
    source: &str,
    raise_line: usize,
    candidate: &PythonRelatedCandidate<'_>,
    focus: &PythonAssertionFocus,
) -> bool {
    !owner_bound_to_local(owner, &candidate.test.body_text)
        && super::guard_activation::python_line_entered_by_every_call(
            owner,
            source,
            raise_line,
            std::slice::from_ref(candidate),
            focus,
        )
}

/// Whether the test text binds the owner function object to a local name.
/// Call rows do not resolve calls through that alias, so an earlier aliased
/// call can raise before the direct call this reach proof reads; withhold
/// credit instead of treating the later row as evidence the assertion runs.
fn owner_bound_to_local(owner: &PythonOwner, body_text: &str) -> bool {
    body_text.lines().any(|line| {
        let line = line.trim();
        if line.starts_with('#') {
            return false;
        }
        let Some((target, value)) = line.split_once('=') else {
            return false;
        };
        let target = target.trim();
        value.trim() == owner.name
            && target != owner.name
            && !target.is_empty()
            && target
                .chars()
                .all(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
    })
}

/// Whether the owner's own body holds another one-literal `raise` of the same
/// exception whose message is the changed raise's OLD message. Such a sibling
/// can satisfy a stale `match=` pattern without ever executing the edited
/// raise (#17016). Nested `def` / `class` scopes are not owner raises;
/// unreadable or differently shaped raises simply do not count (fail open,
/// leaving the existing credit rules unchanged).
fn owner_has_same_message_sibling(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    raise_line: usize,
    exception: &str,
    old_message: &str,
) -> bool {
    let Some(source) = owner_source else {
        return false;
    };
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return false;
    };
    let text = SourceText::new(source);
    let is_owner = |name: &str, range: rustpython_parser::text_size::TextRange| {
        name == owner.name && line_for_range_start(&text, range) == owner.start_line
    };
    let Some(body) = owner_body(module.body.as_slice(), &is_owner) else {
        return false;
    };
    let mut pending = vec![body];
    while let Some(block) = pending.pop() {
        for stmt in block {
            match stmt {
                Stmt::Raise(raise) => {
                    if line_for_range_start(&text, raise.range) != raise_line
                        && literal_raise_message(stmt).is_some_and(|(raised_exception, message)| {
                            raised_exception == exception && message == old_message
                        })
                    {
                        return true;
                    }
                }
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
                _ => pending.extend(nested_blocks(stmt)),
            }
        }
    }
    false
}

/// The exception expression and literal message of an AST `raise Exc("...")`,
/// with or without a `from` clause. Chaining (`from None`, `from err`) only
/// changes `__cause__` and the printed traceback; the raised exception and its
/// message, which a `match=` pattern reads, are the same (#17016 review). This
/// reader only finds siblings that withhold credit, so reading more of them
/// can only keep a finding weaker.
fn literal_raise_message(stmt: &Stmt) -> Option<(String, String)> {
    let Stmt::Raise(raise) = stmt else {
        return None;
    };
    let Expr::Call(call) = raise.exc.as_deref()? else {
        return None;
    };
    if !call.keywords.is_empty() {
        return None;
    }
    let [Expr::Constant(constant)] = call.args.as_slice() else {
        return None;
    };
    let ast::Constant::Str(message) = &constant.value else {
        return None;
    };
    Some((super::expr_full_name(&call.func)?, message.clone()))
}

/// The lexer emits one token per string literal, while Python uses one
/// value for adjacent ordinary strings inside an argument or subscript.
fn writer_tokens(text: &str) -> Option<Vec<Tok>> {
    let mut tokens = Vec::new();
    for result in lex(text, Mode::Module) {
        let (mut token, range) = result.ok()?;
        if let Tok::String { value, kind, .. } = &mut token
            && !kind.is_any_fstring()
            && !kind.is_any_bytes()
        {
            if value.contains('\\') && !kind.is_raw() {
                let literal = text.get(range.start().to_usize()..range.end().to_usize())?;
                let Expr::Constant(constant) = Expr::parse(literal, "<writer-string>").ok()? else {
                    return None;
                };
                let ast::Constant::Str(decoded) = constant.value else {
                    return None;
                };
                *value = decoded;
            }
            if let Some(Tok::String {
                value: previous,
                kind,
                ..
            }) = tokens.last_mut()
                && !kind.is_any_fstring()
                && !kind.is_any_bytes()
            {
                previous.push_str(value);
                continue;
            }
        }
        tokens.push(token);
    }
    Some(tokens)
}

/// Whether the changed raise on `line` leaves the owner unwrapped: the line
/// lies in the owner's own body, outside any nested `def` / `class` and any
/// `try` or `with` block of the owner. A `try` / `with` around the raise may
/// catch it and re-raise it with text that wraps the message, so a pattern
/// matching neither raw message may still tell the two apart, and a raise in a
/// nested `def` may be called from such a block; both shapes fail open
/// (#16972). A `try` / `with` elsewhere in the owner cannot catch this raise
/// (#17580).
fn owner_raise_unwrapped(owner: &PythonOwner, owner_source: Option<&str>, line: usize) -> bool {
    let Some(source) = owner_source else {
        return false;
    };
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return false;
    };
    let text = SourceText::new(source);
    // The same owner lookup as `owner_scope_leaves_unbound`, which
    // `builtin_str_is_message` already requires: a module-level or class-level
    // `def`.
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
    });
    let Some(function) = function else {
        return false;
    };
    let encloses = |range| {
        line_for_range_start(&text, range) <= line && line <= line_for_range_end(&text, range)
    };
    if !function
        .body
        .iter()
        .any(|stmt| encloses(ast::Ranged::range(stmt)))
    {
        return false;
    }
    let mut pending = vec![function.body.as_slice()];
    while let Some(block) = pending.pop() {
        for stmt in block {
            match stmt {
                Stmt::Try(_)
                | Stmt::TryStar(_)
                | Stmt::With(_)
                | Stmt::AsyncWith(_)
                | Stmt::FunctionDef(_)
                | Stmt::AsyncFunctionDef(_)
                | Stmt::ClassDef(_)
                    if encloses(ast::Ranged::range(stmt)) =>
                {
                    return false;
                }
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
                _ => pending.extend(nested_blocks(stmt)),
            }
        }
    }
    true
}

/// Whether `pytest.raises(expected)` / `assertRaises(expected)` never catches
/// a raised `raised`: both are listed builtin classes (an exception context
/// catches an instance of its class or a subclass), and `expected` is neither
/// `raised` nor one of its builtin ancestors (#17580).
fn builtin_class_cannot_catch(expected: &str, raised: &str) -> bool {
    let (Some(_), Some(raised_ancestors)) = (
        builtin_exception_ancestors(expected),
        builtin_exception_ancestors(raised),
    ) else {
        return false;
    };
    expected != raised && !raised_ancestors.contains(&expected)
}

/// Whether `name` resolves to the builtin in the related test: neither the
/// test nor its module binds or imports it, the module has no star import,
/// and the test, its decorators and its requested fixtures write no
/// attribute of that name ([`related_tests_may_rebind`]). Module-level writer
/// calls are not read, as for the raised class; a missed binding can only
/// skip an assertion that does catch the raise, a missed credit, never an
/// `exposed` reading for one that does not.
fn builtin_unbound_in_test(candidate: &PythonRelatedCandidate<'_>, name: &str) -> bool {
    let test = candidate.test;
    let rebinding = &test.constant_rebinding;
    !rebinding.names.iter().any(|bound| bound == name)
        && !rebinding.module_names.iter().any(|bound| bound == name)
        && !rebinding.module_bound.iter().any(|bound| bound == name)
        && test
            .imports
            .iter()
            .all(|import| import.alias != name && import.imported != "*")
        && !related_tests_may_rebind(std::slice::from_ref(candidate), name)
}

/// Whether code between the related test and the owner may catch the owner's
/// raise and re-raise it as another class or with other text, so that what
/// `assertion` sees is not the raise as written (#17580 review). Read
/// conservatively, so a stray match only fails open:
///
/// - a `try` or `raise` statement anywhere in the test body
///   (`except ValueError as e: raise IndexError(str(e))`, or a nested
///   context-manager def);
/// - a `with` statement whose items are not all exception assertions: more
///   `with` lines than the test's `with`-form exception assertions, or a
///   multi-item `with` (a context manager's `__exit__` may translate);
/// - a call, in the assertion's own body or callable, to a function the test
///   module defines or to a `self.` method other than an assertion (its
///   handlers are not read here);
/// - a same-module forwarder between the test and the owner (#19203), whose
///   own handlers this gate does not read.
fn test_side_may_translate(
    candidate: &PythonRelatedCandidate<'_>,
    assertion: &PythonAssertion,
) -> bool {
    let test = candidate.test;
    if candidate.forwarder.is_some() {
        return true;
    }
    let statement_starts = |keyword: &str| {
        test.body_text.lines().any(|line| {
            line.trim_start().strip_prefix(keyword).is_some_and(|rest| {
                rest.is_empty()
                    || rest.starts_with(|c: char| c.is_whitespace() || c == ':' || c == '(')
            })
        })
    };
    if statement_starts("try") || statement_starts("raise") {
        return true;
    }
    let with_lines: Vec<&str> = test
        .body_text
        .lines()
        .map(|line| {
            let line = line.trim_start();
            line.strip_prefix("async").map_or(line, str::trim_start)
        })
        .filter(|line| {
            line.strip_prefix("with")
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '('))
        })
        .collect();
    let exception_withs = test
        .assertions
        .iter()
        .filter(|assertion| assertion.exception_body_end.is_some())
        .count();
    if with_lines.len() > exception_withs || with_lines.iter().any(|line| with_has_items(line)) {
        return true;
    }
    let observed = [
        assertion
            .exception_body_end
            .and_then(|end| assertion.gate_text.get(..end))
            .unwrap_or(""),
        assertion.callable_call.as_deref().unwrap_or(""),
    ];
    observed.iter().any(|text| {
        test.constant_rebinding
            .helper_names
            .iter()
            .any(|helper| calls_bare_name(text, helper))
            || self_method_call(text)
    })
}

/// Whether `text` calls `name` as a bare name: an identifier boundary
/// before it (no attribute receiver), then optional whitespace and `(`
/// (`run(x)`, `run (x)`). Strings and comments are not skipped, so a stray
/// match only fails open.
fn calls_bare_name(text: &str, name: &str) -> bool {
    let ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    text.match_indices(name).any(|(index, _)| {
        let before = text.get(..index).unwrap_or("");
        let boundary = before
            .trim_end()
            .chars()
            .next_back()
            .is_none_or(|c| c != '.')
            && before.chars().next_back().is_none_or(|c| !ident(c));
        let after = text.get(index + name.len()..).unwrap_or("");
        boundary && !after.starts_with(ident) && after.trim_start().starts_with('(')
    })
}

/// Whether `text` calls a `self.` method that is not one of unittest's own
/// `assert*` / `fail*` methods, whitespace allowed around the dot and before
/// the parenthesis (`self . run (x)`).
fn self_method_call(text: &str) -> bool {
    let ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    text.match_indices("self").any(|(index, _)| {
        let before_ok = text
            .get(..index)
            .unwrap_or("")
            .chars()
            .next_back()
            .is_none_or(|c| !ident(c) && c != '.');
        let Some(rest) = text
            .get(index + "self".len()..)
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix('.'))
            .map(str::trim_start)
        else {
            return false;
        };
        let name: String = rest.chars().take_while(|c| ident(*c)).collect();
        before_ok
            && !name.is_empty()
            && !name.starts_with("assert")
            && !name.starts_with("fail")
            && rest
                .get(name.len()..)
                .is_some_and(|after| after.trim_start().starts_with('('))
    })
}

/// Whether the `with` header on `line` lists more than one item: a comma at
/// bracket depth zero before the header's colon. A parenthesized header
/// (`with (pytest.raises(E), tr()):`, Python 3.10) counts as several items,
/// as does a header that does not end on this line. Quotes are skipped
/// roughly.
fn with_has_items(line: &str) -> bool {
    let header = line.trim_start_matches("with").trim_start();
    if header.starts_with('(') {
        return true;
    }
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for c in header.chars() {
        match (quote, c) {
            (Some(open), _) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => return true,
            (None, ':') if depth == 0 => return false,
            _ => {}
        }
    }
    true
}

/// A raised-type replacement (`raise Old(..)` -> `raise New(..)`) whose strong
/// related error assertions all fail to name `New` exactly (#15356). A
/// `pytest.raises(Base, match=...)` / `assertRaisesRegex(Base, ...)` passes
/// for the old and the new class alike when `New` derives from `Base` (or is
/// `Base`), so it pins only the base class. Only an assertion expecting
/// exactly `New` (and the old class lying outside `New`'s subtree, so the
/// assertion fails before the edit), with the name resolving to the owner's
/// own class (the same import, a plain import from the owner's module, or an
/// untouched builtin), is read as discriminating. An imported `New` must also
/// be a class statement of its own in its defining module
/// (`imported_class_distinct`): an alias of the old builtin there
/// (`New = ValueError`) accepts the old raise too; any other shape, a tuple, the old type, a base class or
/// `Exception` keeps the finding weak. `None` when the raised type does not
/// change, no strong error assertion exists, or one of them names `New` exactly.
pub(super) fn python_raised_type_pin_gap(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    imported_class_distinct: bool,
) -> Option<MessagePinGap> {
    let old_type = raised_type_name(old_line_text?)?;
    let new_type = raised_type_name(line_text)?;
    if old_type == new_type {
        return None;
    }
    let owner_import = owner.imports.iter().find(|import| import.alias == new_type);
    let builtin = builtin_exception_parent(&new_type).is_some();
    // Both raised names must read as module-level classes in the owner's
    // scope, or neither escape below can tell the two raises apart.
    let scope_clear =
        owner_scope_leaves_unbound(owner_source, owner, &[old_type.as_str(), new_type.as_str()]);
    let mut seen = false;
    // An exact context on an imported class whose module was not read as a
    // class statement of its own: it may be an alias of the old class.
    let mut unproven_import = false;
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        for assertion in test
            .assertions
            .iter()
            .filter(|assertion| is_strong_error_variant(assertion) && focus.admits(assertion))
        {
            seen = true;
            // An escape credits only an assertion whose own `with` body (or
            // callable call) runs the owner: another exception context in
            // the same test pins some other raise (#15356 review).
            let runs_owner = scope_clear
                && exception_body_observes_token(
                    &assertion.gate_text,
                    &assertion.text,
                    assertion.exception_body_end,
                    &owner.name,
                );
            let exact = runs_owner
                && expected_classes(&assertion.text)
                    .is_some_and(|classes| classes == [new_type.clone()]);
            let rebinding = &test.constant_rebinding;
            let test_import = test.imports.iter().find(|import| import.alias == new_type);
            let resolves = !rebinding.module_opaque
                && !rebinding.rebinds(&new_type)
                && match (owner_import, test_import) {
                    (Some(own), Some(theirs)) => {
                        // The same import in both modules (relative imports are
                        // stored resolved against their own file, so packages
                        // that differ never compare equal); a test-local package
                        // of the import's root demotes it.
                        own.imported == theirs.imported
                            && !own.source_module.is_empty()
                            && own.source_module == theirs.source_module
                            && module_name_identifies_owner_for(
                                owner,
                                &theirs.source_module,
                                &test.file,
                            )
                    }
                    (Some(_), None) => false,
                    (None, Some(theirs)) => {
                        !builtin
                            && theirs.imported == new_type
                            && import_source_module_matches_owner(theirs, owner, &test.file)
                    }
                    (None, None) => {
                        builtin
                            && !rebinding.module_bound.contains(&new_type)
                            && test.imports.iter().all(|import| import.imported != "*")
                    }
                };
            if exact
                && resolves
                && old_class_outside(
                    owner_source,
                    &old_type,
                    &new_type,
                    owner_import.is_some(),
                    &owner.imports,
                )
            {
                if owner_import.is_none() || imported_class_distinct {
                    return None;
                }
                unproven_import = true;
            }
            // An exact old-class expectation the new class is statically known
            // not to satisfy fails against the new raise, which the edit does
            // notice (RIPR-SPEC-0238 example 14). The old name must resolve in
            // the test module to the owner's class: an untouched builtin (not
            // bound or imported there, no star import), or a class the owner
            // module defines and the test imports plainly from it (a narrowing
            // `raise Sub(..)` -> `raise Base(..)` under `pytest.raises(Sub)`).
            let old_resolves = if builtin_exception_parent(&old_type).is_some() {
                !rebinding.module_bound.contains(&old_type)
                    && test
                        .imports
                        .iter()
                        .all(|import| import.alias != old_type && import.imported != "*")
            } else {
                !rebinding.module_opaque
                    && !rebinding.rebinds(&old_type)
                    && owner.imports.iter().all(|import| import.alias != old_type)
                    && test
                        .imports
                        .iter()
                        .filter(|import| import.alias == old_type)
                        .count()
                        == 1
                    && test.imports.iter().any(|import| {
                        import.alias == old_type
                            && import.imported == old_type
                            && import_source_module_matches_owner(import, owner, &test.file)
                    })
            };
            let stale = runs_owner
                && expected_classes(&assertion.text)
                    .is_some_and(|classes| classes.iter().all(|class| *class == old_type))
                && old_resolves
                && owner_source.is_some_and(|source| {
                    known_not_subclass(source, &new_type, &old_type) == Some(true)
                        || (builtin_exception_parent(&old_type).is_none()
                            && builtin_new_outside_local_old(source, &new_type, &old_type))
                });
            if stale {
                return None;
            }
        }
    }
    if seen && unproven_import {
        return Some(MessagePinGap {
            action: "Check that the new class is a class of its own; an alias of the old class raises the same class before and after, and no test can tell those raises apart.",
            discriminator: format!("pytest.raises({new_type}) on a class distinct from {old_type}"),
            reason: format!(
                "the raised class changed from `{old_type}` to `{new_type}` and a strong related error assertion expects `{new_type}` exactly, though static evidence cannot show that its defining module binds `{new_type}` as a class of its own over builtin exceptions (the module was not read, the name is not bound by one class statement, or a base is imported or unread), so it cannot show that the old raise fails that assertion (an alias such as `{new_type} = {old_type}` accepts both)"
            ),
            matches_neither_only: false,
        });
    }
    seen.then(|| MessagePinGap {
        action: "Add an assertion that expects the new class exactly.",
        discriminator: format!("pytest.raises({new_type})"),
        reason: format!(
            "the raised class changed from `{old_type}` to `{new_type}`, and no strong related error assertion expects `{new_type}` exactly, so each passes for the old class as well (a base class, the old class or `Exception` accepts the new raise)"
        ),
        matches_neither_only: false,
    })
}

pub(super) fn is_strong_error_variant(assertion: &PythonAssertion) -> bool {
    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
        && matches!(assertion.oracle_kind, OracleKind::ExactErrorVariant)
}

/// The message argument of a one-line `raise Exc(argument)`.
enum RaiseArgument {
    Literal(Message),
    Name(String),
}

/// Stands for one interpolated value in [`Message::text`]. A literal that
/// already holds it is not read.
const HOLE: char = '\u{E000}';

/// A message read from a string literal, an f-string or a literal `%` /
/// `str.format` template. `text` is the literal text with one [`HOLE`] per
/// interpolated value; `holes` names each value and how it is formatted, so
/// two messages share their values only when `holes` is equal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Message {
    text: String,
    holes: Vec<String>,
}

impl Message {
    fn literal(text: &str) -> Option<Self> {
        (!text.contains(HOLE)).then(|| Self {
            text: text.to_string(),
            holes: Vec::new(),
        })
    }
}

/// The literal text of the message `expr` builds, split where a value is
/// formatted in or a character has a meaning of its own in a regular
/// expression, so `pytest.raises(match=...)` finds each run as it is written.
/// `.` stays: it matches itself.
///
/// The values are only gaps between runs, so an f-string whose values
/// [`message_expr`] cannot name (`{type(value)}`) is read as well.
pub(super) fn plain_message_runs(expr: &Expr) -> Option<Vec<String>> {
    let text = match (message_expr(expr), expr) {
        (Some(message), _) => message.text,
        (None, Expr::JoinedStr(joined)) => {
            let mut text = String::new();
            for part in &joined.values {
                match part {
                    Expr::Constant(_) => text.push_str(&message_expr(part)?.text),
                    _ => text.push(HOLE),
                }
            }
            text
        }
        _ => return None,
    };
    Some(
        text.split(|ch: char| ch == HOLE || ch.is_control() || r#"\^$*+?{}[]|()""#.contains(ch))
            .map(str::to_string)
            .collect(),
    )
}

/// The message an expression builds: a `str` literal, an f-string whose
/// values are plain names, attributes, literals or tuples of them, or such a
/// value formatted into a literal `%` / `str.format` template.
fn message_expr(expr: &Expr) -> Option<Message> {
    match expr {
        Expr::Constant(constant) => {
            let ast::Constant::Str(text) = &constant.value else {
                return None;
            };
            Message::literal(text)
        }
        Expr::JoinedStr(joined) => {
            let mut message = Message::default();
            for part in &joined.values {
                match part {
                    Expr::Constant(constant) => {
                        let ast::Constant::Str(text) = &constant.value else {
                            return None;
                        };
                        message.text.push_str(&Message::literal(text)?.text);
                    }
                    Expr::FormattedValue(value) => {
                        let spec = match value.format_spec.as_deref() {
                            None => String::new(),
                            Some(spec) => {
                                let spec = message_expr(spec)?;
                                if !spec.holes.is_empty() {
                                    return None;
                                }
                                spec.text
                            }
                        };
                        message.text.push(HOLE);
                        message.holes.push(format!(
                            "{}!{:?}:{spec}",
                            value_key(&value.value)?,
                            value.conversion
                        ));
                    }
                    _ => return None,
                }
            }
            Some(message)
        }
        Expr::BinOp(binop) if matches!(binop.op, ast::Operator::Mod) => {
            let Expr::Constant(constant) = binop.left.as_ref() else {
                return None;
            };
            let ast::Constant::Str(template) = &constant.value else {
                return None;
            };
            percent_template(template, &value_key(&binop.right)?)
        }
        Expr::Call(call) => {
            let Expr::Attribute(attribute) = call.func.as_ref() else {
                return None;
            };
            if attribute.attr.as_str() != "format" {
                return None;
            }
            let Expr::Constant(constant) = attribute.value.as_ref() else {
                return None;
            };
            let ast::Constant::Str(template) = &constant.value else {
                return None;
            };
            let mut arguments = Vec::new();
            for argument in &call.args {
                arguments.push(value_key(argument)?);
            }
            for keyword in &call.keywords {
                arguments.push(format!(
                    "{}={}",
                    keyword.arg.as_ref()?.as_str(),
                    value_key(&keyword.value)?
                ));
            }
            format_template(template, &arguments.join(","))
        }
        _ => None,
    }
}

/// A key for an interpolated value that is a name, a dotted attribute, a
/// literal or a tuple of them. Anything that may evaluate differently (a
/// call, a subscript, an operator) is not read.
fn value_key(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => Some(format!(
            "{}.{}",
            value_key(&attribute.value)?,
            attribute.attr
        )),
        Expr::Constant(constant) => Some(format!("{:?}", constant.value)),
        Expr::Tuple(tuple) => {
            let mut keys = Vec::new();
            for element in &tuple.elts {
                keys.push(value_key(element)?);
            }
            Some(format!("({})", keys.join(",")))
        }
        _ => None,
    }
}

/// The message of `"template" % operand`: each conversion specifier is one
/// value; `%%` is a literal `%`. An unreadable specifier is not read.
fn percent_template(template: &str, operand: &str) -> Option<Message> {
    if template.contains(HOLE) {
        return None;
    }
    let mut message = Message::default();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            message.text.push(ch);
            continue;
        }
        if chars.peek() == Some(&'%') {
            chars.next();
            message.text.push('%');
            continue;
        }
        let mut spec = String::new();
        if chars.peek() == Some(&'(') {
            for key in chars.by_ref() {
                spec.push(key);
                if key == ')' {
                    break;
                }
            }
            if !spec.ends_with(')') {
                return None;
            }
        }
        loop {
            let flag = chars.next()?;
            spec.push(flag);
            if "diouxXeEfFgGcrsa".contains(flag) {
                break;
            }
            if !("#0- +*.hlL".contains(flag) || flag.is_ascii_digit()) {
                return None;
            }
        }
        message.text.push(HOLE);
        message.holes.push(format!("%{spec}|{operand}"));
    }
    Some(message)
}

/// The message of `"template".format(arguments)`: each replacement field is
/// one value; `{{` and `}}` are literal braces. A stray `}` or an unclosed
/// field is not read.
fn format_template(template: &str, arguments: &str) -> Option<Message> {
    if template.contains(HOLE) {
        return None;
    }
    let mut message = Message::default();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                message.text.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                message.text.push('}');
            }
            '}' => return None,
            '{' => {
                let mut field = String::new();
                let mut depth = 1_usize;
                loop {
                    let inner = chars.next()?;
                    match inner {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    field.push(inner);
                }
                message.text.push(HOLE);
                message.holes.push(format!("{{{field}}}|{arguments}"));
            }
            _ => message.text.push(ch),
        }
    }
    Some(message)
}

/// A message's text for a reason line, each interpolated value shown as
/// `{...}`.
fn shown_message(text: &str) -> String {
    text.replace(HOLE, "{...}")
}

/// The exception expression text and the message of a line that is exactly
/// `raise Exc(<message>)`.
pub(super) fn single_raise_message(line: &str) -> Option<(String, Message)> {
    match single_raise_argument(line)? {
        (exception, RaiseArgument::Literal(message)) => Some((exception, message)),
        _ => None,
    }
}

/// The name and message of a line that is exactly `name = <message>`.
fn assigned_message(line: &str) -> Option<(String, Message)> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<message-assign>"), line.trim())
    else {
        return None;
    };
    let [Stmt::Assign(assign)] = module.body.as_slice() else {
        return None;
    };
    let [Expr::Name(name)] = assign.targets.as_slice() else {
        return None;
    };
    Some((name.id.to_string(), message_expr(assign.value.as_ref())?))
}

/// The raised exception and the old and new message text of the changed
/// line: a message-only edit of `raise Exc("...")`, or of the `name = "..."`
/// the owner raises through `raise Exc(name)`. An f-string or template
/// message is read only when both versions interpolate the same values the
/// same way; its text then holds one [`HOLE`] per value.
fn changed_message(
    line_text: &str,
    old_line_text: &str,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
) -> Option<(String, String, String)> {
    let (exception, old_message, new_message) =
        changed_message_values(line_text, old_line_text, owner, owner_source, line)?;
    (old_message.holes == new_message.holes).then_some((
        exception,
        old_message.text,
        new_message.text,
    ))
}

fn changed_message_values(
    line_text: &str,
    old_line_text: &str,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
) -> Option<(String, Message, Message)> {
    if let (Some((old_exception, old_message)), Some((new_exception, new_message))) = (
        single_raise_message(old_line_text),
        single_raise_message(line_text),
    ) && raise_exception_context_matches(old_line_text, line_text)
    {
        return (old_exception == new_exception).then_some((
            new_exception,
            old_message,
            new_message,
        ));
    }
    if let (Some((old_name, old_message)), Some((new_name, new_message))) =
        (assigned_message(old_line_text), assigned_message(line_text))
        && old_name == new_name
    {
        return raised_through_local(owner, owner_source?, line, &new_name)
            .map(|exception| (exception, old_message, new_message));
    }
    multiline_raise_message(line_text, old_line_text, owner, owner_source, line)
}

/// The raised exception and the old and new message when the changed line is
/// the lone string literal of a multi-line `raise Exc(\n    "..."\n)`.
fn multiline_raise_message(
    line_text: &str,
    old_line_text: &str,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
) -> Option<(String, Message, Message)> {
    let (old_message, old_closes) = raise_message_line(old_line_text)?;
    let (new_message, closes) = raise_message_line(line_text)?;
    if old_closes != closes {
        return None;
    }
    let owner_source = owner_source?;
    let lines: Vec<&str> = owner_source.lines().collect();
    let start = owner.start_line.checked_sub(1)?;
    let changed = line.checked_sub(1)?;
    let end = owner.end_line.min(lines.len());
    if changed <= start || changed >= end {
        return None;
    }
    let current_line = lines.get(changed)?;
    if raise_message_line(current_line)? != (new_message.clone(), closes) {
        return None;
    }
    let above = lines.get(changed.checked_sub(1)?)?.trim();
    if above.is_empty() || above.starts_with('#') {
        return None;
    }
    let exception = multiline_raise_opening(above)?;
    if !closes && lines.get(changed + 1)?.trim() != ")" {
        return None;
    }
    Some((exception, old_message, new_message))
}

/// The message expression of a multi-line raise's argument line, and whether
/// that line also closes the call (`    f"...")`, the wcwidth form).
fn raise_message_line(line: &str) -> Option<(Message, bool)> {
    if let Some(message) = line
        .trim_end()
        .strip_suffix(')')
        .and_then(plain_str_literal_line)
    {
        return Some((message, true));
    }
    // A line ending in a call's own `)`, such as `"{}".format(a)`.
    Some((plain_str_literal_line(line)?, false))
}

/// One message expression on a line, optionally with one trailing `,`.
fn plain_str_literal_line(line: &str) -> Option<Message> {
    let trimmed = line.trim();
    let (source, trailing_comma) = if let Some(without) = trimmed.strip_suffix(',') {
        (without.trim_end(), true)
    } else {
        (trimmed, false)
    };
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<str-literal-line>"), source)
    else {
        return None;
    };
    let [Stmt::Expr(expr)] = module.body.as_slice() else {
        return None;
    };
    plain_str_literal_expr(expr.value.as_ref(), trailing_comma)
}

fn plain_str_literal_expr(expr: &Expr, trailing_comma: bool) -> Option<Message> {
    match expr {
        Expr::Tuple(tuple) if trailing_comma && tuple.elts.len() == 1 => {
            plain_str_literal_expr(&tuple.elts[0], false)
        }
        Expr::Tuple(_) => None,
        _ => message_expr(expr),
    }
}

/// The exception name of a line that is exactly `raise <dotted.Name>(`.
fn multiline_raise_opening(line: &str) -> Option<String> {
    let text = line.trim();
    let rest = text.strip_prefix("raise ")?.trim();
    if !rest.ends_with('(') {
        return None;
    }
    let name = rest.strip_suffix('(')?.trim();
    if name.is_empty() {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<raise-open>"), name) else {
        return None;
    };
    let [Stmt::Expr(expr)] = module.body.as_slice() else {
        return None;
    };
    super::expr_full_name(expr.value.as_ref())
}

/// How many times `text` mentions `name` as a whole identifier.
fn mentions(text: &str, name: &str) -> usize {
    let is_identifier = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    text.match_indices(name)
        .filter(|(index, _)| {
            let before = text[..*index].chars().next_back();
            let after = text[index + name.len()..].chars().next();
            !before.is_some_and(is_identifier) && !after.is_some_and(is_identifier)
        })
        .count()
}

/// The exception of the single `raise Exc(name)` an owner raises through the
/// local `name` assigned on `line`. `None` unless the owner is a function
/// whose source mentions `name` exactly twice (the assignment, then that one
/// raise), so a rebind, a second use, a nested scope, a keyword argument or a
/// dynamic scope read leaves the message unresolved.
fn raised_through_local(
    owner: &PythonOwner,
    owner_source: &str,
    line: usize,
    name: &str,
) -> Option<String> {
    raised_through_local_at(owner, owner_source, line, name).map(|(exception, _)| exception)
}

/// [`raised_through_local`] with the 1-based line of the resolved raise.
fn raised_through_local_at(
    owner: &PythonOwner,
    owner_source: &str,
    line: usize,
    name: &str,
) -> Option<(String, usize)> {
    let lines: Vec<&str> = owner_source.lines().collect();
    let start = owner.start_line.checked_sub(1)?;
    let changed = line.checked_sub(1)?;
    let end = owner.end_line.min(lines.len());
    let header = lines.get(start)?.trim_start();
    if !(header.starts_with("def ") || header.starts_with("async def "))
        || changed <= start
        || changed >= end
    {
        return None;
    }
    let body = lines.get(start..end)?;
    if body.iter().any(|text| {
        ["locals", "vars", "globals", "exec", "eval", "setattr"]
            .iter()
            .any(|dynamic| mentions(text, dynamic) > 0)
    }) {
        return None;
    }
    let mut raised: Option<(usize, &str)> = None;
    for (offset, text) in body.iter().enumerate() {
        let index = start + offset;
        match (index == changed, mentions(text, name)) {
            (_, 0) | (true, 1) => {}
            (false, 1) if raised.is_none() => raised = Some((index, text)),
            _ => return None,
        }
    }
    let (index, text) = raised?;
    if index <= changed {
        return None;
    }
    match single_raise_argument(text)? {
        (exception, RaiseArgument::Name(raised_name)) if raised_name == name => {
            Some((exception, index + 1))
        }
        _ => None,
    }
}

fn expr_is_none_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::None,
            ..
        })
    )
}

#[derive(PartialEq, Eq)]
enum RaiseExceptionContext {
    Absent,
    FromNone,
    Other,
}

fn raise_exception_context(line: &str) -> Option<RaiseExceptionContext> {
    let text = line.trim();
    if !text.starts_with("raise ") {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<raise-context>"), text) else {
        return None;
    };
    let [Stmt::Raise(raise)] = module.body.as_slice() else {
        return None;
    };
    Some(match raise.cause.as_deref() {
        None => RaiseExceptionContext::Absent,
        Some(cause) if expr_is_none_literal(cause) => RaiseExceptionContext::FromNone,
        Some(_) => RaiseExceptionContext::Other,
    })
}

fn raise_exception_context_matches(old_line: &str, new_line: &str) -> bool {
    matches!(
        (raise_exception_context(old_line), raise_exception_context(new_line)),
        (Some(left), Some(right)) if left == right
    )
}

/// The 1-based line of the raise a message edit changes: the changed line
/// itself, or for the two-step `name = "..."` form the later
/// `raise Exc(name)` it resolves through (#17580 review). `None` when the
/// two-step raise cannot be resolved.
fn changed_raise_line(
    line_text: &str,
    old_line_text: &str,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
) -> Option<usize> {
    match (assigned_message(old_line_text), assigned_message(line_text)) {
        (Some((old_name, _)), Some((new_name, _))) if old_name == new_name => {
            raised_through_local_at(owner, owner_source?, line, &new_name).map(|(_, at)| at)
        }
        _ => Some(line),
    }
}

/// The first line of the changed raise: [`changed_raise_line`], or the line
/// above it when the changed line is the message line of a multi-line raise.
fn changed_raise_start(
    line_text: &str,
    old_line_text: &str,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
) -> Option<usize> {
    let raise_line = changed_raise_line(line_text, old_line_text, owner, owner_source, line)?;
    let multiline =
        multiline_raise_message(line_text, old_line_text, owner, owner_source, line).is_some();
    if multiline {
        raise_line.checked_sub(1)
    } else {
        Some(raise_line)
    }
}

/// The exception expression text and the message argument of a line that is
/// exactly `raise Exc(<one message expression or one bare name>)`.
fn single_raise_argument(line: &str) -> Option<(String, RaiseArgument)> {
    let text = line.trim();
    if !text.starts_with("raise ") {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<raise-message>"), text) else {
        return None;
    };
    let [Stmt::Raise(raise)] = module.body.as_slice() else {
        return None;
    };
    if let Some(cause) = raise.cause.as_deref()
        && !expr_is_none_literal(cause)
    {
        return None;
    }
    let Expr::Call(call) = raise.exc.as_deref()? else {
        return None;
    };
    if !call.keywords.is_empty() {
        return None;
    }
    let argument = match call.args.as_slice() {
        [Expr::Name(name)] => RaiseArgument::Name(name.id.to_string()),
        [message] => RaiseArgument::Literal(message_expr(message)?),
        _ => return None,
    };
    Some((super::expr_full_name(&call.func)?, argument))
}

/// The literal message pattern of a `pytest.raises(E, match=...)` or
/// `assertRaisesRegex(E, pattern, ...)` assertion text. `None` for every
/// other shape (the callable form of `pytest.raises` hands `match=` to the
/// callable, RIPR-SPEC-0238 rule 13).
pub(super) fn literal_message_pattern(assertion_text: &str) -> Option<String> {
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("<message-pattern>"), assertion_text.trim())
    else {
        return None;
    };
    let [Stmt::Expr(statement)] = module.body.as_slice() else {
        return None;
    };
    let Expr::Call(call) = statement.value.as_ref() else {
        return None;
    };
    let callee = super::expr_full_name(&call.func)?;
    let last = callee.rsplit('.').next().unwrap_or(&callee);
    let keyword = |name: &str| {
        call.keywords
            .iter()
            .find(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == name))
            .map(|keyword| &keyword.value)
    };
    let pattern = match last {
        "raises" if call.args.len() < 2 => keyword("match")?,
        "assertRaisesRegex" => call.args.get(1).or_else(|| keyword("expected_regex"))?,
        _ => return None,
    };
    // `re.escape("...")` is the pattern of its text.
    let (pattern, escaped) = match pattern {
        Expr::Call(call)
            if call.keywords.is_empty()
                && super::expr_full_name(&call.func).as_deref() == Some("re.escape") =>
        {
            let [text] = call.args.as_slice() else {
                return None;
            };
            (text, true)
        }
        pattern => (pattern, false),
    };
    let Expr::Constant(constant) = pattern else {
        return None;
    };
    let ast::Constant::Str(text) = &constant.value else {
        return None;
    };
    Some(if escaped {
        escaped_pattern(text)
    } else {
        text.clone()
    })
}

/// A pattern that finds exactly `text`, with only its regex characters
/// escaped.
fn escaped_pattern(text: &str) -> String {
    let mut pattern = String::new();
    for ch in text.chars() {
        if r"\.^$*+?{}[]|()".contains(ch) {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern
}

/// Whether `re.search(pattern, message)` holds for a pattern made only of
/// literal characters and the `.` wildcard. A pattern with any other regex
/// syntax is not evaluated and reports `false`, which keeps the gate off.
fn pattern_matches(pattern: &str, message: &str) -> bool {
    if !pattern_is_literal(pattern) {
        return false;
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let message: Vec<char> = message.chars().collect();
    if pattern.len() > message.len() {
        return false;
    }
    (0..=message.len() - pattern.len()).any(|start| {
        pattern
            .iter()
            .zip(&message[start..])
            .all(|(expected, actual)| (*expected == '.' && *actual != '\n') || expected == actual)
    })
}

/// How a literal pattern reads against a message whose interpolated values
/// are unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatternReading {
    /// It matches inside one literal run, whatever the values are.
    Matches,
    /// No match can touch a literal character, so whether it matches depends
    /// on the values alone (for a message without values: it never matches).
    MissesText,
    /// A match may straddle a value and the literal text.
    Unknown,
}

fn pattern_reading(pattern: &str, message: &str) -> PatternReading {
    let Some(pattern) = Pattern::read(pattern) else {
        return PatternReading::Unknown;
    };
    let message: Vec<char> = message.chars().collect();
    if pattern.matches(&message) {
        PatternReading::Matches
    } else if pattern.may_match_text(&message) {
        PatternReading::Unknown
    } else {
        PatternReading::MissesText
    }
}

/// Whether [`pattern_reading`] can read a pattern (`pattern.rs`).
fn pattern_is_read(pattern: &str) -> bool {
    Pattern::read(pattern).is_some()
}

/// Whether a pattern is made only of literal characters and the `.`
/// wildcard, the only patterns [`pattern_matches`] evaluates.
fn pattern_is_literal(pattern: &str) -> bool {
    !pattern.chars().any(|ch| {
        matches!(
            ch,
            '\\' | '^' | '$' | '*' | '+' | '?' | '{' | '}' | '[' | ']' | '|' | '(' | ')'
        )
    })
}

mod pattern;

#[cfg(test)]
mod tests;
