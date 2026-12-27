//! Literal membership checks on a raised error's text (#17436).
//!
//! `assert str(exc.value) in ("old", "other")` rejects a changed message when
//! the old one is a member and the new one is not. Unlike `== "old"`, a pass
//! does not show that the changed raise ran: another raise may have given
//! `"other"`. So a container with a second member counts only when
//!
//! - the `with` body is one direct call of the changed owner whose arguments
//!   cannot raise, and nothing on the test side may translate the error;
//! - no other `raise` or `assert` in the owner's module can give one of the
//!   members. One whose text is not read counts as one that can.
//!
//! - the owner runs nothing else that can raise: no other call, subscript,
//!   arithmetic, unpacking or `with` (`owner_run.rs`).

use super::{
    changed_message, changed_raise_line, expected_classes,
    local_read::RaiseChange,
    owner_run::{OwnerRun, is_signed_number},
    owner_scope_leaves_unbound, test_side_may_translate,
};
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::exception_variant::builtin_exception_parent;
use crate::analysis::language::python::module_constants::{ModuleBindingFacts, visit_statements};
use crate::analysis::language::python::related_tests::{
    PythonRelatedCandidate, builtin_is_shadowed, exception_body, import_source_module_matches_owner,
};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{
    SourceText, line_for_range_end, line_for_range_start,
};
use crate::analysis::language::python::{PythonAssertion, PythonImport, PythonOwner, PythonTest};
use crate::domain::{OracleKind, OracleStrength};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::path::{Path, PathBuf};

/// One membership check that tells the old message from the new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct MembershipPin {
    file: PathBuf,
    test_line: usize,
    assertion_line: usize,
    gate_text: String,
    /// The comparison through a local that joins the gate text of the copy.
    comparison: Option<String>,
}

impl MembershipPin {
    pub(in crate::analysis::language::python) fn names(
        &self,
        test: &PythonTest,
        assertion: &PythonAssertion,
    ) -> bool {
        self.file == test.file
            && self.test_line == test.line
            && self.assertion_line == assertion.line
            && self.gate_text == assertion.gate_text
    }
}

/// Every membership check of the related tests that pins the changed raise,
/// and every comparison through a local that does (`local_read.rs`).
pub(in crate::analysis::language::python) fn membership_pins(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Vec<MembershipPin> {
    let mut pins = Vec::new();
    let mut add = |test: &PythonTest, assertion: &PythonAssertion, comparison: Option<String>| {
        pins.push(MembershipPin {
            file: test.file.clone(),
            test_line: test.line,
            assertion_line: assertion.line,
            gate_text: assertion.gate_text.clone(),
            comparison,
        });
    };
    let assertions = || {
        related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .flat_map(|candidate| {
                candidate
                    .test
                    .assertions
                    .iter()
                    .map(move |assertion| (candidate, assertion))
            })
            .filter(|(_, assertion)| focus.admits(assertion))
    };
    if assertions().any(|(_, assertion)| !assertion.exception_local_pins.is_empty())
        && let Some(change) = RaiseChange::read(line_text, old_line_text, owner, owner_source, line)
    {
        for (candidate, assertion) in assertions() {
            if let Some(pin) = change.pinned_by(candidate.test, assertion) {
                add(candidate.test, assertion, Some(pin.comparison.clone()));
            }
        }
    }
    if has_membership(related_candidates)
        && let Some(change) = old_line_text
            .and_then(|old| MembershipChange::read(line_text, old, owner, owner_source, line))
    {
        for (candidate, assertion) in assertions() {
            if change.is_pinned_by(candidate, assertion) {
                add(candidate.test, assertion, None);
            }
        }
    }
    pins
}

/// A copy of `test` whose pinned checks read as exact error assertions, or
/// `None` when it holds none.
pub(in crate::analysis::language::python) fn pinned_test(
    test: &PythonTest,
    pins: &[MembershipPin],
) -> Option<PythonTest> {
    let pin_of = |assertion: &PythonAssertion| pins.iter().find(|pin| pin.names(test, assertion));
    if !test
        .assertions
        .iter()
        .any(|assertion| pin_of(assertion).is_some())
    {
        return None;
    }
    let mut copy = test.clone();
    for (assertion, original) in copy.assertions.iter_mut().zip(&test.assertions) {
        if let Some(pin) = pin_of(original) {
            if let Some(comparison) = &pin.comparison {
                assertion.gate_text = format!("{}\n{comparison}", assertion.gate_text);
            }
            assertion.oracle_kind = OracleKind::ExactErrorVariant;
            assertion.oracle_strength = OracleStrength::Strong;
        }
    }
    Some(copy)
}

pub(super) fn has_membership(related_candidates: &[PythonRelatedCandidate<'_>]) -> bool {
    related_candidates.iter().any(|candidate| {
        candidate
            .test
            .assertions
            .iter()
            .any(|assertion| assertion.exception_message_membership.is_some())
    })
}

/// A message-only raise edit as `str(<raised error>)` shows it.
pub(super) struct MembershipChange<'a> {
    owner: &'a PythonOwner,
    old: String,
    new: String,
    /// What every other raise of the owner's module gives, or `None` when one
    /// of them is not read.
    other_texts: Option<Vec<String>>,
    /// The owner's body, or `None` when it is not one plain function.
    run: Option<OwnerRun>,
}

impl<'a> MembershipChange<'a> {
    pub(super) fn read(
        line_text: &str,
        old_line_text: &str,
        owner: &'a PythonOwner,
        owner_source: Option<&str>,
        line: usize,
    ) -> Option<Self> {
        let (exception, old, new) =
            changed_message(line_text, old_line_text, owner, owner_source, line)?;
        // A project class of the same name may show any text.
        if !raises_builtin(owner, owner_source, &exception) {
            return None;
        }
        let raise_line = changed_raise_line(line_text, old_line_text, owner, owner_source, line);
        Some(Self {
            owner,
            old: exception_str_display(&exception, &old)?,
            new: exception_str_display(&exception, &new)?,
            other_texts: raise_line
                .and_then(|raise_line| other_raise_texts(owner_source?, raise_line)),
            run: raise_line.and_then(|raise_line| owner_run(owner, owner_source?, raise_line)),
        })
    }

    /// Whether `members` holds the old and the new text.
    pub(super) fn held_by(&self, members: &[String]) -> (bool, bool) {
        (members.contains(&self.old), members.contains(&self.new))
    }

    /// Whether `assertion` passes only on the changed raise with its old text.
    pub(super) fn is_pinned_by(
        &self,
        candidate: &PythonRelatedCandidate<'_>,
        assertion: &PythonAssertion,
    ) -> bool {
        let Some(members) = &assertion.exception_message_membership else {
            return false;
        };
        let bindings = &candidate.test.constant_rebinding;
        if self.held_by(members) != (true, false)
            || bindings.rebinds("str")
            || bindings.helper_names.iter().any(|name| name == "str")
        {
            return false;
        }
        // `in ("old",)` pins the message as `== "old"` does.
        if members.iter().all(|member| *member == self.old) {
            return true;
        }
        self.other_texts
            .as_ref()
            .is_some_and(|texts| !members.iter().any(|member| texts.contains(member)))
            && !test_side_may_translate(candidate, assertion)
            // No statement raises these: `x < 0` on a string, or a name the
            // test passes and never binds.
            && !members.iter().any(|member| {
                ["not supported between", "is not defined", "not associated with a value"]
                    .iter()
                    .any(|text| member.contains(text))
            })
            && owner_call_in_body(self.owner, candidate.test, assertion).is_some_and(|call| {
                // A class the test module binds itself is read as none.
                let expected = expected_classes(&assertion.text)
                    .filter(|classes| {
                        !classes
                            .iter()
                            .any(|class| builtin_is_shadowed(candidate.test, class))
                    })
                    .unwrap_or_default();
                self.run
                    .as_ref()
                    .is_some_and(|run| run.raises_only_by_statement(&call, &expected))
            })
    }
}

/// Whether `exception` in the owner is the builtin name, not the module's or
/// the owner's own binding.
fn raises_builtin(owner: &PythonOwner, owner_source: Option<&str>, exception: &str) -> bool {
    let Some(source) = owner_source else {
        return false;
    };
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return false;
    };
    ModuleBindingFacts::of(source, &module.body).unbound(exception)
        && owner_scope_leaves_unbound(owner_source, owner, &[exception])
}

/// `str()` of a builtin exception raised with one string argument. `KeyError`
/// shows the argument's `repr`, read only where that is the text in single
/// quotes. `None` for a class that is no builtin exception.
fn exception_str_display(exception: &str, message: &str) -> Option<String> {
    if exception != "BaseException" && builtin_exception_parent(exception).is_none() {
        return None;
    }
    if exception != "KeyError" {
        return Some(message.to_string());
    }
    let plain = |c: char| {
        c.is_alphanumeric() || (c == ' ' || c.is_ascii_punctuation()) && !"'\"\\".contains(c)
    };
    message.chars().all(plain).then(|| format!("'{message}'"))
}

/// The text of every `raise` and `assert` in the owner's module except the
/// one at `raise_line`, or `None` when one of them is not a builtin exception
/// with at most one literal message.
fn other_raise_texts(source: &str, raise_line: usize) -> Option<Vec<String>> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return None;
    };
    let bindings = ModuleBindingFacts::of(source, &module.body);
    let text = SourceText::new(source);
    let mut changed = 0usize;
    let mut texts = Some(Vec::new());
    visit_statements(&module.body, &mut |stmt| {
        let given = match stmt {
            Stmt::Raise(raise)
                if line_for_range_start(&text, raise.range) <= raise_line
                    && raise_line <= line_for_range_end(&text, raise.range) =>
            {
                changed += 1;
                return;
            }
            Stmt::Raise(raise) => raise
                .exc
                .as_deref()
                .and_then(raised_text)
                .filter(|(exception, _)| bindings.unbound(exception))
                .and_then(|(exception, message)| exception_str_display(&exception, &message)),
            Stmt::Assert(assert) => match assert.msg.as_deref() {
                None => Some(String::new()),
                Some(message) => string_literal(message),
            },
            _ => return,
        };
        match (given, texts.as_mut()) {
            (Some(given), Some(texts)) => texts.push(given),
            (None, _) => texts = None,
            (Some(_), None) => {}
        }
    });
    texts.filter(|_| changed == 1)
}

/// The class and message of `Exc("message")`, `Exc()` or `Exc`.
fn raised_text(raised: &Expr) -> Option<(String, String)> {
    let (class, message) = match raised {
        Expr::Name(name) => (name, String::new()),
        Expr::Call(call) if call.keywords.is_empty() => {
            let Expr::Name(name) = call.func.as_ref() else {
                return None;
            };
            match call.args.as_slice() {
                [] => (name, String::new()),
                [argument] => (name, string_literal(argument)?),
                _ => return None,
            }
        }
        _ => return None,
    };
    // `str(KeyError())` is empty, not a quoted empty string.
    if class.id.as_str() == "KeyError" && message.is_empty() {
        return None;
    }
    Some((class.id.to_string(), message))
}

fn string_literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Str(text),
            ..
        }) => Some(text.clone()),
        _ => None,
    }
}

fn owner_run(owner: &PythonOwner, source: &str, raise_line: usize) -> Option<OwnerRun> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), source) else {
        return None;
    };
    let bindings = ModuleBindingFacts::of(source, &module.body);
    OwnerRun::read(owner, source, &module.body, bindings, raise_line)
}

/// The one call of `owner` the assertion's `with` body is, when nothing in it
/// can raise before the owner runs.
fn owner_call_in_body(
    owner: &PythonOwner,
    test: &PythonTest,
    assertion: &PythonAssertion,
) -> Option<ast::ExprCall> {
    let body = exception_body(
        &assertion.gate_text,
        &assertion.text,
        assertion.exception_body_end,
    )?;
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<with-body>"), body) else {
        return None;
    };
    let [Stmt::Expr(statement)] = module.body.as_slice() else {
        return None;
    };
    let Expr::Call(call) = statement.value.as_ref() else {
        return None;
    };
    let direct = names_owner(owner, test, &call.func)
        && call.args.iter().all(|arg| cannot_raise(test, arg))
        && call
            .keywords
            .iter()
            .all(|keyword| keyword.arg.is_some() && cannot_raise(test, &keyword.value));
    direct.then(|| call.clone())
}

/// Whether `callee` names the owner: its import, a name of the owner's module
/// in the same file, `module.owner`, or for a method an attribute of a name.
fn names_owner(owner: &PythonOwner, test: &PythonTest, callee: &Expr) -> bool {
    let Some(path) = dotted_name(callee) else {
        return false;
    };
    let (root, last) = (path[0], path[path.len() - 1]);
    if test.constant_rebinding.rebinds(root) && path.len() == 1 {
        return false;
    }
    let import = test.imports.iter().find(|import| import.alias == root);
    match (import, path.len()) {
        (Some(import), 1) => {
            import.imported == owner.name
                && import_source_module_matches_owner(import, owner, &test.file)
        }
        (None, 1) => last == owner.name && test.file == owner.file,
        (Some(import), _) if owner.class_path.is_empty() => {
            // `import pkg.demo` spells the module in the call; `from pkg
            // import demo` and `import pkg.demo as demo` in the import.
            let mut module = if import.source_module.is_empty() {
                import.imported.clone()
            } else {
                format!("{}.{}", import.source_module, import.imported)
            };
            let spelled = path[..path.len() - 1].join(".");
            if spelled.starts_with(&format!("{module}.")) {
                module = spelled;
            } else if path.len() > 2 && spelled != module {
                return false;
            }
            let through = PythonImport {
                imported: owner.name.clone(),
                alias: owner.name.clone(),
                source_module: module,
            };
            last == owner.name && import_source_module_matches_owner(&through, owner, &test.file)
        }
        // The receiver gates decide which instance a method call reaches.
        _ => !owner.class_path.is_empty() && last == owner.name,
    }
}

fn dotted_name(expr: &Expr) -> Option<Vec<&str>> {
    match expr {
        Expr::Name(name) => Some(vec![name.id.as_str()]),
        Expr::Attribute(attribute) => {
            let mut path = dotted_name(&attribute.value)?;
            path.push(attribute.attr.as_str());
            Some(path)
        }
        _ => None,
    }
}

/// Whether evaluating the argument, or the owner calling it, raises nothing
/// the test side wrote: literals, names other than the module's own helpers,
/// displays of those, and `io.StringIO` / `io.BytesIO` over a literal.
fn cannot_raise(test: &PythonTest, argument: &Expr) -> bool {
    let all = |elements: &[Expr]| elements.iter().all(|element| cannot_raise(test, element));
    match argument {
        Expr::Constant(_) => true,
        Expr::UnaryOp(unary) => is_signed_number(unary),
        Expr::Name(name) => !test
            .constant_rebinding
            .helper_names
            .iter()
            .any(|helper| helper == name.id.as_str()),
        Expr::Tuple(tuple) => all(&tuple.elts),
        Expr::List(list) => all(&list.elts),
        Expr::Call(call) => {
            let Expr::Name(class) = call.func.as_ref() else {
                return false;
            };
            let name = class.id.as_str();
            let from_io = test.imports.iter().any(|import| {
                import.alias == name && import.imported == name && import.source_module == "io"
            });
            from_io
                && !test.constant_rebinding.rebinds(name)
                && call.keywords.is_empty()
                && match call.args.as_slice() {
                    [] => matches!(name, "StringIO" | "BytesIO"),
                    [Expr::Constant(constant)] => matches!(
                        (name, &constant.value),
                        ("StringIO", ast::Constant::Str(_)) | ("BytesIO", ast::Constant::Bytes(_))
                    ),
                    _ => false,
                }
        }
        _ => false,
    }
}
