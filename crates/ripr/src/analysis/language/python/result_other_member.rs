//! A changed store into one key or attribute of the returned object, read by
//! an assertion that looks only at another one (#17865 part B,
//! RIPR-SPEC-0238).
//!
//! `assert headers_for(500)["Content-Type"] == "text/plain"` calls the owner
//! and compares exactly, but a changed `headers["Cache-Control"] = "no-store"`
//! cannot move the value it compares. [`MemberStore::of`] proves from the
//! owner's source that the changed statement decides that one member and
//! nothing else. [`MemberStore::unread_by`] then says whether every read of
//! the owner's result in one assertion goes to a different member.
//!
//! The reading only withholds credit, and every unknown keeps it:
//!
//! - the changed and the old line are both one plain store of the same literal
//!   key or attribute into the same local, and the new value cannot raise or
//!   call anything the old value did not ([`cannot_misbehave`]);
//! - the owner is undecorated (`staticmethod` and `classmethod` aside) and is
//!   not a generator;
//! - the local is bound only to a dict display, `dict(..)`,
//!   `SimpleNamespace(..)` or a call of a plain class of the same file
//!   ([`plain_class`]), so storing one member cannot change another;
//! - every other mention of the local in the owner is a store of a literal
//!   member or a bare `return` of it. A read (`out["b"] = out["a"]`), a call
//!   that takes it, an alias or a nested function keeps the credit;
//! - the owner does not mention its own name, so it cannot read the stored
//!   member back from a recursive call.

use super::bound_receiver_guard::leaf_statements;
use super::method_result_local::{first_member_read, member_selector};
use super::module_constants::mentions_identifier;
use super::module_parse::parse_module_shared;
use super::related_tests::{is_python_identifier_char, python_text_hides_code};
use super::sink_alignment::blank_quoted_strings;
use super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{Arguments, Constant, Expr, Mod, Operator, Ranged, Stmt};

/// The one member of the returned object the changed line decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MemberStore {
    /// The member in the selector spelling of `method_result_local`.
    selector: String,
    /// The member as Python spells it after the object (`["K"]`, `.attr`).
    pub(super) spelled: String,
}

impl MemberStore {
    /// The member the changed `line` (1-based, in the file `source`) stores,
    /// when the store decides nothing else the result carries.
    pub(super) fn of(
        source: &str,
        owner: &PythonOwner,
        line: usize,
        line_text: &str,
        old_line_text: Option<&str>,
    ) -> Option<Self> {
        let old_line = old_line_text?;
        // A cheap screen first: most changed lines store no member.
        if !line_text.contains('=') || !line_text.contains(['[', '.']) {
            return None;
        }
        if owner.term_facts.may_yield()
            || owner
                .decorators
                .iter()
                .any(|name| !matches!(name.as_str(), "staticmethod" | "classmethod" | "async_def"))
        {
            return None;
        }
        let new = MemberAssignment::parse(line_text)?;
        let old = MemberAssignment::parse(old_line)?;
        if new.object != old.object || new.member != old.member {
            return None;
        }

        let source_lines: Vec<&str> = source.lines().collect();
        let owner_lines = source_lines.get(owner.start_line.checked_sub(1)?..owner.end_line)?;
        if source_lines.get(line.checked_sub(1)?).copied() != Some(line_text)
            || !(owner.start_line..=owner.end_line).contains(&line)
        {
            return None;
        }
        let module = parse_module_shared(&owner.file, source).ok()?;
        let Mod::Module(module) = &*module else {
            return None;
        };
        // A method's own indentation is valid only inside a block.
        let nested = owner_lines.first()?.starts_with([' ', '\t']);
        let text = owner_lines.join("\n");
        let text = if nested {
            format!("if 1:\n{text}")
        } else {
            text
        };
        let function = parse_module_shared(&owner.file, &text).ok()?;
        let Mod::Module(function) = &*function else {
            return None;
        };
        let suite = match &function.body[..] {
            [Stmt::If(wrapper)] if nested => &wrapper.body,
            _ if !nested => &function.body,
            _ => return None,
        };
        let (body, parameters) = match &suite[..] {
            [Stmt::FunctionDef(function)] => (&function.body, &function.args),
            [Stmt::AsyncFunctionDef(function)] => (&function.body, &function.args),
            _ => return None,
        };
        // A name the edit introduces must hold a value when the line runs: an
        // unbound one raises, and any assertion notices that.
        let changed_line = line - owner.start_line + usize::from(nested);
        let bound = |name: &str| {
            let unbound_again = owner_lines.iter().any(|text| {
                let code = text.trim_start();
                (code.starts_with("del ") || code.starts_with("except"))
                    && mentions_identifier(code, name)
            });
            !unbound_again
                && (is_parameter(parameters, name)
                    || body.iter().any(|statement| {
                        assigns(statement, name)
                            && text[..statement.range().end().to_usize()]
                                .matches('\n')
                                .count()
                                < changed_line
                    }))
        };
        if !cannot_misbehave(old.value(), new.value(), &bound) {
            return None;
        }
        // An owner that calls itself may read the stored member from its own
        // result and put it under the asserted one. Its `def` line names it
        // once.
        let own_name = owner.name.rsplit('.').next()?;
        let named: usize = owner_lines
            .iter()
            .map(|text| whole_words(text, own_name).count())
            .sum();
        if named != 1 {
            return None;
        }
        // Every whole-word mention of the local, in code, strings (an
        // f-string reads it) and comments, must be one of the statements
        // accepted here; one mention left over keeps the credit.
        let mentions: usize = owner_lines
            .iter()
            .map(|text| {
                whole_words(text, &new.object)
                    .filter(|at| !text[..*at].ends_with('.'))
                    .count()
            })
            .sum();
        let by_attribute = matches!(new.member, Member::Attribute(_));
        let (mut accepted, mut returned, mut built) = (0usize, false, false);
        for statement in leaf_statements(body) {
            match statement {
                Stmt::Return(stmt) => {
                    if stmt
                        .value
                        .as_deref()
                        .is_some_and(|value| names(value, &new.object))
                    {
                        accepted += 1;
                        returned = true;
                    }
                }
                Stmt::Assign(stmt) => {
                    let [target] = &stmt.targets[..] else {
                        continue;
                    };
                    if names(target, &new.object) {
                        if !builds_plain_object(&stmt.value, by_attribute, &module.body, source) {
                            return None;
                        }
                        accepted += 1;
                        built = true;
                    } else if stored_member(target).is_some_and(|(object, _)| object == new.object)
                    {
                        accepted += 1;
                    }
                }
                _ => {}
            }
        }
        if !built || !returned || accepted != mentions {
            return None;
        }
        new.member.store()
    }

    /// Whether the assertion `text` reads the owner's result, and each read
    /// goes to a literal member other than the stored one. `callees` are the
    /// names the assertion may call the owner by, `locals` the test locals
    /// that hold its result.
    pub(super) fn unread_by(
        &self,
        text: &str,
        test: &PythonTest,
        callees: &[String],
        locals: &[String],
    ) -> bool {
        let blank = blank_quoted_strings(text);
        let mut read = false;
        for (name, called) in callees
            .iter()
            .map(|name| (name.as_str(), true))
            .chain(locals.iter().map(|name| (name.as_str(), false)))
        {
            for at in whole_words(&blank, name) {
                let member = first_member_read(text, &blank, at + name.len(), called);
                // An object stored by attribute is read by attribute, a dict
                // by key; anything else is not read here. A dunder such as
                // `__dict__` can show every attribute at once.
                let other = member.is_some_and(|member| {
                    member != self.selector
                        && !member.starts_with(".__")
                        && member.starts_with('.') == self.selector.starts_with('.')
                });
                if !other || python_text_hides_code(text, at) {
                    return false;
                }
                read = true;
            }
        }
        // A result local the test also uses outside its assertions may be
        // changed there, or may hand the stored member to another name.
        let used_elsewhere = |local: &String| {
            mentions_identifier(&blank, local)
                && non_assertion_lines(test)
                    .filter(|line| mentions_identifier(line, local))
                    .count()
                    != 1
        };
        read && !locals.iter().any(used_elsewhere)
            && !compares_with_the_result(&blank, test, callees, locals)
    }
}

fn non_assertion_lines(test: &PythonTest) -> impl Iterator<Item = &str> {
    test.body_text.lines().filter(|line| {
        let statement = line.trim_start();
        !statement.starts_with("assert") && !statement.starts_with("self.assert")
    })
}

/// Byte offsets where `name` stands as a whole identifier. A dotted callee
/// (`m.f`) and the bare name it ends with (`f`) both match inside `m.f(..)`,
/// which reads the same call twice and changes no answer.
fn whole_words<'a>(blank: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let edge = |ch: Option<char>| !ch.is_some_and(is_python_identifier_char);
    blank
        .match_indices(name)
        .map(|(at, _)| at)
        .filter(move |at| {
            !name.is_empty()
                && edge(blank[..*at].chars().next_back())
                && edge(blank[at + name.len()..].chars().next())
        })
}

/// Whether the assertion also names a test local that a line of the test ties
/// to the owner's result (`cc = r["Cache-Control"]`, then
/// `assert r["Vary"] == cc`): the comparison may see the changed member.
fn compares_with_the_result(
    blank: &str,
    test: &PythonTest,
    callees: &[String],
    locals: &[String],
) -> bool {
    let known = |word: &str| {
        locals.iter().any(|name| name == word)
            || callees
                .iter()
                .any(|name| name.split('.').any(|part| part == word))
    };
    let bound_beside_the_result = |word: &str| {
        non_assertion_lines(test).any(|line| {
            mentions_identifier(line, word)
                && callees
                    .iter()
                    .filter_map(|name| name.rsplit('.').next())
                    .chain(locals.iter().map(String::as_str))
                    .any(|name| mentions_identifier(line, name))
        })
    };
    blank
        .split(|ch: char| !is_python_identifier_char(ch))
        .filter(|word| {
            !word.is_empty() && !word.starts_with(|ch: char| ch.is_ascii_digit()) && !known(word)
        })
        .any(|word| !receives_the_call(blank, word) && bound_beside_the_result(word))
}

/// Whether every mention of `word` is a receiver or a called name (`view` in
/// `view.headers_for(..)`, `len` in `len(..)`).
fn receives_the_call(blank: &str, word: &str) -> bool {
    whole_words(blank, word).all(|at| blank[at + word.len()..].starts_with(['.', '(']))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Member {
    /// The key as the source spells it.
    Key(String),
    Attribute(String),
}

impl Member {
    fn store(&self) -> Option<MemberStore> {
        let spelled = match self {
            Self::Key(key) => format!("[{key}]"),
            Self::Attribute(name) => format!(".{name}"),
        };
        Some(MemberStore {
            selector: member_selector(&spelled)?,
            spelled,
        })
    }
}

/// One line that is a single `object[KEY] = value` or `object.attr = value`.
struct MemberAssignment<'a> {
    object: String,
    member: Member,
    value: Expr,
    text: &'a str,
}

impl<'a> MemberAssignment<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let text = line.trim();
        let module =
            super::source_facts::parse_module_result(std::path::Path::new("<line>"), text).ok()?;
        let Mod::Module(module) = module else {
            return None;
        };
        let [Stmt::Assign(assign)] = &module.body[..] else {
            return None;
        };
        let [target] = &assign.targets[..] else {
            return None;
        };
        let (object, member) = stored_member(target)?;
        Some(Self {
            object: object.to_string(),
            member,
            value: (*assign.value).clone(),
            text,
        })
    }

    fn value(&self) -> Spelled<'_> {
        Spelled {
            expr: &self.value,
            text: self.text,
        }
    }
}

/// An expression with the line it was parsed from.
#[derive(Clone, Copy)]
struct Spelled<'a> {
    expr: &'a Expr,
    text: &'a str,
}

impl<'a> Spelled<'a> {
    fn part(self, expr: &'a Expr) -> Self {
        Self { expr, ..self }
    }

    fn source(self) -> Option<&'a str> {
        let range = self.expr.range();
        self.text
            .get(usize::from(range.start())..usize::from(range.end()))
    }

    fn same_code(self, other: Spelled<'_>) -> bool {
        self.source().is_some() && self.source() == other.source()
    }
}

fn names(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Name(known) if known.id.as_str() == name)
}

/// Whether `value` builds an object whose members are independent: storing
/// one changes no other.
fn builds_plain_object(value: &Expr, by_attribute: bool, module: &[Stmt], source: &str) -> bool {
    if !by_attribute {
        return match value {
            Expr::Dict(_) => true,
            Expr::Call(call) => names(&call.func, "dict"),
            _ => false,
        };
    }
    let Expr::Call(call) = value else {
        return false;
    };
    match &*call.func {
        Expr::Name(name) if name.id.as_str() == "SimpleNamespace" => true,
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "SimpleNamespace" && names(&attribute.value, "types")
        }
        Expr::Name(name) => plain_class(name.id.as_str(), module, source),
        _ => false,
    }
}

/// Whether `name` is one class of this file whose attributes are plain
/// instance slots: no base, metaclass, property, descriptor or attribute hook
/// that could tie one attribute to another.
fn plain_class(name: &str, module: &[Stmt], source: &str) -> bool {
    let mut classes = module.iter().filter_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
        _ => None,
    });
    let (Some(class), None) = (classes.next(), classes.next()) else {
        return false;
    };
    let dataclass = |decorator: &Expr| match decorator {
        Expr::Call(call) => names(&call.func, "dataclass"),
        decorator => names(decorator, "dataclass"),
    };
    let plain_method = |name: &str, decorators: &[Expr]| {
        decorators.is_empty()
            && (!name.starts_with("__")
                || matches!(name, "__init__" | "__repr__" | "__str__" | "__eq__"))
    };
    let member = |stmt: &Stmt| match stmt {
        Stmt::Pass(_) => true,
        Stmt::Expr(stmt) => matches!(&*stmt.value, Expr::Constant(_)),
        Stmt::Assign(stmt) => matches!(&*stmt.value, Expr::Constant(_)),
        Stmt::AnnAssign(stmt) => match stmt.value.as_deref() {
            None | Some(Expr::Constant(_)) => true,
            Some(Expr::Call(call)) => names(&call.func, "field"),
            Some(_) => false,
        },
        Stmt::FunctionDef(def) => plain_method(def.name.as_str(), &def.decorator_list),
        Stmt::AsyncFunctionDef(def) => plain_method(def.name.as_str(), &def.decorator_list),
        _ => false,
    };
    class.keywords.is_empty()
        && class.bases.iter().all(|base| names(base, "object"))
        && class.decorator_list.iter().all(dataclass)
        && class.body.iter().all(member)
        // `Out.kind = property(..)`, `Out = wrap(Out)`, `setattr(Out, ..)`.
        && !source.lines().any(|line| {
            whole_words(line, name).any(|at| {
                let after = line[at + name.len()..].trim_start();
                after.starts_with('.')
                    || (after.starts_with('=') && !after.starts_with("=="))
                    || line[..at].trim_end().ends_with("setattr(")
            })
        })
}

/// The local and the literal member an assignment target writes.
fn stored_member(target: &Expr) -> Option<(&str, Member)> {
    match target {
        Expr::Subscript(subscript) => {
            let Expr::Name(name) = &*subscript.value else {
                return None;
            };
            let Expr::Constant(key) = &*subscript.slice else {
                return None;
            };
            let key = match &key.value {
                Constant::Str(text) if !text.contains(['"', '\'', '\\', '\n']) => {
                    format!("\"{text}\"")
                }
                Constant::Int(value) => value.to_string(),
                _ => return None,
            };
            Some((name.id.as_str(), Member::Key(key)))
        }
        Expr::Attribute(attribute) => match &*attribute.value {
            Expr::Name(name) => Some((
                name.id.as_str(),
                Member::Attribute(attribute.attr.to_string()),
            )),
            _ => None,
        },
        _ => None,
    }
}

/// Whether evaluating `new` instead of `old` can change nothing but the value
/// itself. A new call, lookup or operator could raise, or could change an
/// object another member holds, and then any assertion on the result sees the
/// edit. `bound` says whether a name is known to hold a value; a name the old
/// value read holds one too.
fn cannot_misbehave(old: Spelled<'_>, new: Spelled<'_>, bound: &dyn Fn(&str) -> bool) -> bool {
    if old.same_code(new) {
        return true;
    }
    if let (Expr::BinOp(old_op), Expr::BinOp(new_op)) = (old.expr, new.expr) {
        let total = |op: &Operator| matches!(op, Operator::Add | Operator::Sub | Operator::Mult);
        let operand = |from: Spelled<'_>, to: Spelled<'_>| {
            same_kind_constants(from.expr, to.expr)
                || ((from.same_code(to) || matches!(from.expr, Expr::BinOp(_)))
                    && cannot_misbehave(from, to, bound))
        };
        // `s + 1` ran, so `s` is a number and takes any of the three. `s * 2`
        // also runs for a string or a list, which takes no other operator.
        let numeric = (is_number(&old_op.left) && is_number(&old_op.right))
            || (old_op.op != Operator::Mult
                && (is_number(&old_op.left) || is_number(&old_op.right)));
        return total(&old_op.op)
            && total(&new_op.op)
            && (old_op.op == new_op.op || numeric)
            && operand(old.part(&old_op.left), new.part(&new_op.left))
            && operand(old.part(&old_op.right), new.part(&new_op.right));
    }
    let read_before = |name: &str| !is_inert(old.expr, &|read| read != name);
    is_inert(old.expr, &|_| true) && is_inert(new.expr, &|name| read_before(name) || bound(name))
}

/// A value built from constants and bound names alone.
fn is_inert(value: &Expr, bound: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Expr::Constant(_) => true,
        Expr::Name(name) => bound(name.id.as_str()),
        Expr::List(list) => list.elts.iter().all(|item| is_inert(item, bound)),
        Expr::Tuple(tuple) => tuple.elts.iter().all(|item| is_inert(item, bound)),
        Expr::UnaryOp(unary) => is_number(&unary.operand),
        Expr::JoinedStr(joined) => joined.values.iter().all(|part| match part {
            Expr::FormattedValue(part) => {
                part.format_spec.is_none() && is_inert(&part.value, bound)
            }
            part => is_inert(part, bound),
        }),
        _ => false,
    }
}

fn is_number(value: &Expr) -> bool {
    matches!(value, Expr::Constant(constant)
        if matches!(constant.value, Constant::Int(_) | Constant::Float(_)))
}

fn is_float(value: &Expr) -> bool {
    matches!(value, Expr::Constant(constant) if matches!(constant.value, Constant::Float(_)))
}

fn is_parameter(parameters: &Arguments, name: &str) -> bool {
    parameters
        .posonlyargs
        .iter()
        .chain(&parameters.args)
        .chain(&parameters.kwonlyargs)
        .map(|parameter| &parameter.def)
        .chain(parameters.vararg.as_deref())
        .chain(parameters.kwarg.as_deref())
        .any(|parameter| parameter.arg.as_str() == name)
}

/// Whether the statement is a plain `name = value`.
fn assigns(statement: &Stmt, name: &str) -> bool {
    match statement {
        Stmt::Assign(assign) => assign.targets.iter().any(|target| names(target, name)),
        Stmt::AnnAssign(assign) => assign.value.is_some() && names(&assign.target, name),
        _ => false,
    }
}

/// Two numbers or two strings, one of which can stand for the other in an
/// operation. A float cannot stand for an int: `"x" * 2.5` raises.
fn same_kind_constants(old: &Expr, new: &Expr) -> bool {
    (is_number(old) && is_number(new) && (is_float(old) || !is_float(new)))
        || matches!((old, new), (Expr::Constant(old), Expr::Constant(new))
            if matches!((&old.value, &new.value), (Constant::Str(_), Constant::Str(_))))
}
