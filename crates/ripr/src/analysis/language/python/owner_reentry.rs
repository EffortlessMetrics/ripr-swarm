//! Calls back into an owner from its own file (#19548).
//!
//! The activation rules read the strong test calls of an owner as the inputs
//! its changed line sees. That holds only while every run of the owner starts
//! at a test call. A function that calls itself, or a function of the same
//! file that the owner calls and that calls the owner back, can run the
//! changed line with a value no test call spells:
//!
//! ```python
//! def fee(n):
//!     if n == 0:
//!         return fallback()
//!     if n > 100:
//!         return 2
//!     return 1
//!
//! def fallback():
//!     return fee(100)
//! ```
//!
//! `fee(0)` evaluates `n > 100` at `n == 100`, so a test that calls only
//! `fee(0)`, `fee(5)` and `fee(500)` still tells `>` from `>=`.
//!
//! The reading is textual, stays inside one file and counts only a call
//! spelled as code (not in a string or a comment) in a form that names the
//! called function:
//!
//! - a function outside a class: its bare name followed by `(`;
//! - a method: `Class.name(` anywhere, or `self.name(` / `cls.name(` in a
//!   method of the same class, also through the class of the instance
//!   (`type(self).name(`, `self.__class__.name(`);
//! - `__init__`, `__new__` and `__post_init__`: also the bare `Class(`.
//!
//! `super().name(`, a call on any other receiver (`self._items.get(`), a bare
//! call inside a method to a name the method shares (`round(self.v)`), a bare
//! call to a name that is a parameter of the caller, a call to a nested
//! function from outside the function that holds it, and a call inside a
//! lambda body on the lambda's own line name no function here. A walk that
//! visits more than 64 functions stops and answers "no".
//!
//! Not seen, so the earlier reading stays: a cycle through another module; a
//! call through an alias, a lambda, a stored attribute or a base class; the
//! owner handed on as a value (`apply(fee, 100)`); a method Python calls for
//! an operator or a builtin (`self + x`, `len(self)`); recursion through
//! another object (`self.left.depth()`); a decorator that calls the function
//! again.
//!
//! Read as a call though it may not run inside the test call: a call written
//! in a nested function the caller only defines or hands on (a callback), a
//! bare call to a name a local assignment has rebound, a call in a default
//! argument or a decorator expression, a call in a lambda body continued on a
//! later line, and `self.name(` between two classes that share their
//! innermost name.

use super::PythonOwner;
use super::related_tests::PythonHiddenCode;
use crate::domain::OwnerKind;
use std::cell::RefCell;
use std::rc::Rc;

/// How many functions the walk visits before it stops and answers "no".
const REENTRY_WALK_BUDGET: usize = 64;

/// What building an instance of a class runs.
const CONSTRUCTION_METHODS: &[&str] = &["__init__", "__new__", "__post_init__"];

fn is_word(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_'
}

/// `source` with every string and comment blanked, line breaks kept.
pub(super) fn code_only(source: &str) -> String {
    #[cfg(test)]
    CODE_ONLY_BUILDS.with(|builds| builds.set(builds.get() + 1));
    let mut hidden = PythonHiddenCode::new(source);
    let mut code = String::with_capacity(source.len());
    for (offset, ch) in source.char_indices() {
        if ch != '\n' && hidden.hides(offset) {
            code.push(' ');
        } else {
            code.push(ch);
        }
    }
    code
}

/// The last source blanked on this thread and its [`code_only`] text.
///
/// Every owner of one file asks about the same source, one after another, so
/// one entry turns a blanking pass per owner into one per file (#20592). The
/// key is the whole source text: a hit is the answer a fresh pass would give.
struct CodeOnlyMemo {
    source: String,
    code: Rc<str>,
}

thread_local! {
    static CODE_ONLY_MEMO: RefCell<Option<CodeOnlyMemo>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    static CODE_ONLY_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many blanking passes this thread has run (test-only work count).
#[cfg(test)]
pub(super) fn code_only_builds() -> usize {
    CODE_ONLY_BUILDS.with(std::cell::Cell::get)
}

/// [`code_only`] of `source`, from the memo when the last question on this
/// thread was about the same text.
fn code_only_shared(source: &str) -> Rc<str> {
    let hit = CODE_ONLY_MEMO.with(|memo| {
        memo.borrow()
            .as_ref()
            .filter(|entry| entry.source == source)
            .map(|entry| Rc::clone(&entry.code))
    });
    if let Some(code) = hit {
        return code;
    }
    let code: Rc<str> = Rc::from(code_only(source));
    CODE_ONLY_MEMO.with(|memo| {
        *memo.borrow_mut() = Some(CodeOnlyMemo {
            source: source.to_string(),
            code: Rc::clone(&code),
        });
    });
    code
}

/// `line` without the name a `def` or `class` header declares.
fn without_declared_name(line: &str) -> &str {
    let code = line.trim_start();
    let code = code.strip_prefix("async ").map_or(code, str::trim_start);
    for keyword in ["def ", "class "] {
        if let Some(rest) = code.strip_prefix(keyword) {
            return rest.trim_start().trim_start_matches(is_word);
        }
    }
    line
}

/// Whether `lambda` starts at byte `start` of `line` as a keyword.
fn lambda_keyword_at(line: &str, start: usize) -> bool {
    !line[..start].chars().next_back().is_some_and(is_word)
        && !line[start + "lambda".len()..]
            .chars()
            .next()
            .is_some_and(is_word)
}

/// `line` with each lambda body blanked: a lambda's body runs when something
/// calls the lambda, not where it is written. A body ends at a `,` or a
/// closing bracket outside its own brackets, or at the end of the line; the
/// code after it stays.
pub(super) fn without_lambda_bodies(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest
        .match_indices("lambda")
        .map(|(start, _)| start)
        .find(|start| lambda_keyword_at(rest, *start))
    {
        out.push_str(&rest[..start]);
        let mut depth = 0usize;
        let mut in_body = false;
        let mut end = rest.len();
        for (offset, ch) in rest[start..].char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => {
                    end = start + offset;
                    break;
                }
                ')' | ']' | '}' => depth -= 1,
                ':' if depth == 0 && !in_body => in_body = true,
                ',' if depth == 0 && in_body => {
                    end = start + offset;
                    break;
                }
                _ => {}
            }
        }
        out.extend(std::iter::repeat_n(' ', rest[start..end].chars().count()));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// How a call names what it calls.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CallForm<'a> {
    /// `name(`.
    Bare,
    /// `receiver.name(`, where the receiver is one plain name.
    On(&'a str),
}

/// The forms in which code line `line` calls `name`. A call on a longer
/// receiver (`a.b.name(`, `super().name(`) has no form.
pub(super) fn call_forms<'a>(line: &'a str, name: &str) -> Vec<CallForm<'a>> {
    if name.is_empty() {
        return Vec::new();
    }
    let line = without_declared_name(line);
    line.match_indices(name)
        .filter_map(|(start, _)| {
            let before = &line[..start];
            let after = &line[start + name.len()..];
            if after.chars().next().is_some_and(is_word) || !after.trim_start().starts_with('(') {
                return None;
            }
            let Some(receiver_end) = before.strip_suffix('.') else {
                return (!before.chars().next_back().is_some_and(is_word))
                    .then_some(CallForm::Bare);
            };
            let before_receiver = receiver_end.trim_end_matches(is_word);
            let receiver = &receiver_end[before_receiver.len()..];
            let plain = !receiver.is_empty()
                && !before_receiver.ends_with('.')
                && !before_receiver.ends_with(')')
                && !before_receiver.ends_with(']');
            plain.then_some(CallForm::On(receiver))
        })
        .collect()
}

/// The class a method belongs to.
fn class_of(function: &PythonOwner) -> Option<&str> {
    matches!(
        function.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    )
    .then(|| function.qualified_name.rsplit('.').nth(1))
    .flatten()
}

/// Whether the owner can run again inside one call: it calls itself, or a
/// function of its file that it calls, directly or through others, calls it.
/// False without the source.
pub(super) fn runs_again_in_its_file(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    source: Option<&str>,
) -> bool {
    let Some(source) = source else {
        return false;
    };
    // A class body and the module scope run once. A name that appears once,
    // in the owner's `def`, is called by nothing; a construction method is
    // called through its class name instead.
    if owner.is_module_owner()
        || owner.owner_kind.is_none()
        || owner.name.is_empty()
        || (!CONSTRUCTION_METHODS.contains(&owner.name.as_str())
            && source.match_indices(owner.name.as_str()).nth(1).is_none())
    {
        return false;
    }
    let code = code_only_shared(source);
    let lines: Vec<&str> = code.lines().collect();
    let inside_owner = |line: usize| owner.start_line <= line && line <= owner.end_line;
    // Whether `caller` calls `callee` on its own lines. A function that
    // encloses the owner is read without the owner's lines.
    let calls = |caller: &PythonOwner, callee: &PythonOwner| {
        let encloses_owner = !std::ptr::eq(caller, owner)
            && caller.start_line <= owner.start_line
            && owner.end_line <= caller.end_line;
        let callee_class = class_of(callee);
        let same_class = callee_class.is_some() && callee_class == class_of(caller);
        let constructs =
            callee_class.filter(|_| CONSTRUCTION_METHODS.contains(&callee.name.as_str()));
        // A function nested in another is in scope only inside that other,
        // and a parameter of the caller hides a function of the same name.
        let bare_in_scope = callee_class.is_none()
            && !caller
                .parameters
                .iter()
                .any(|parameter| parameter.name == callee.name)
            && callee
                .qualified_name
                .rsplit_once('.')
                .is_none_or(|(parent, _)| {
                    caller.qualified_name == parent
                        || caller
                            .qualified_name
                            .strip_prefix(parent)
                            .is_some_and(|rest| rest.starts_with('.'))
                });
        (caller.start_line..=caller.end_line).any(|line| {
            if encloses_owner && inside_owner(line) {
                return false;
            }
            let Some(text) = line.checked_sub(1).and_then(|index| lines.get(index)) else {
                return false;
            };
            // Blanking a lambda body adds no name, and the two receiver
            // rewrites end in `.`, which no call form's name can follow, so
            // a line that spells neither name has no call form to find.
            if !text.contains(callee.name.as_str())
                && constructs.is_none_or(|class| !text.contains(class))
            {
                return false;
            }
            let text = without_lambda_bodies(text)
                .replace("type(self).", "self.")
                .replace("self.__class__.", "self.");
            let text = text.as_str();
            call_forms(text, &callee.name)
                .iter()
                .any(|form| match form {
                    CallForm::Bare => bare_in_scope,
                    CallForm::On(receiver) => {
                        Some(*receiver) == callee_class
                            || (same_class && matches!(*receiver, "self" | "cls"))
                    }
                })
                || constructs.is_some_and(|class| call_forms(text, class).contains(&CallForm::Bare))
        })
    };
    if calls(owner, owner) {
        return true;
    }
    // Functions and methods of the file outside the owner's own lines. The
    // owner's nested functions are part of its lines. A class has no kind;
    // its lines belong to its methods.
    let others: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.owner_kind.is_some()
                && !other.is_module_owner()
                && !(owner.start_line <= other.start_line && other.end_line <= owner.end_line)
                && other.file == owner.file
        })
        .collect();
    // Most owners are called by no other function of their file.
    let calls_owner: Vec<bool> = others.iter().map(|other| calls(other, owner)).collect();
    if !calls_owner.contains(&true) {
        return false;
    }
    let mut visited = vec![false; others.len()];
    let mut queue: Vec<&PythonOwner> = vec![owner];
    let mut walked = 0usize;
    while let Some(current) = queue.pop() {
        for (index, other) in others.iter().enumerate() {
            if visited[index] || !calls(current, other) {
                continue;
            }
            visited[index] = true;
            if calls_owner[index] {
                return true;
            }
            walked += 1;
            if walked > REENTRY_WALK_BUDGET {
                return false;
            }
            queue.push(other);
        }
    }
    false
}

/// A copy of `owner` marked as running again inside a call, when
/// [`runs_again_in_its_file`] says so and it is not marked yet.
pub(super) fn marked_if_run_again(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    source: Option<&str>,
) -> Option<PythonOwner> {
    if owner.term_facts.runs_beyond_test_calls() || !runs_again_in_its_file(owner, owners, source) {
        return None;
    }
    Some(marked_as_run_again(owner))
}

/// `owner`, marked as running again inside one call.
pub(super) fn marked_as_run_again(owner: &PythonOwner) -> PythonOwner {
    let mut marked = owner.clone();
    marked.term_facts = marked.term_facts.with_run_again();
    marked
}
