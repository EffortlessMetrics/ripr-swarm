//! #21902: an owner that returns a workspace type with a hand-written
//! `PartialEq` is compared by that `eq`, not by value. An `eq` that takes the
//! old and the new value for one (`matches!(self, Tier::Silver) ==
//! matches!(o, Tier::Silver)` for `Gold` and `Bronze`) passes the exact pin on
//! both versions, so the comparison confirms nothing about the change.
//!
//! The reading asks two questions. [`ReturnedEquality::establish`]: can the
//! `eq` be read as telling the two versions' values apart? A small evaluator
//! (`eq_reading`) runs the usual spellings of `eq` on the two values. Only
//! when it cannot say so does [`ReturnedEquality::decides`] look at an
//! assertion: one that compares the type by `==` is withheld, one that reads
//! the value another way (`matches!`, a primitive field, its `Debug` text) is
//! not touched.

mod eq_reading;
mod known_values;

use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::analysis::syntax::{
    parse_clean_expression, parse_clean_source_file, parse_clean_source_file_memoized,
};
use crate::domain::{Probe, ProbeFamily};
use eq_reading::{Definition, HandwrittenEq, last_segment, peeled};
use known_values::KnownValues;
use ra_ap_syntax::{
    AstNode, SyntaxNode, TextRange,
    ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasName},
};

/// The owner returns `subject`, whose hand-written `eq` may take the values
/// of the two versions for one.
pub(in crate::analysis) struct ReturnedEquality<'a> {
    subject: HandwrittenEq,
    /// The `impl` was found. Without it the type may have no `==` at all, so
    /// only an operand that spells the type shows that one runs.
    implemented: bool,
    /// Both versions of an owner that can be run on literal arguments.
    known: Option<KnownValues>,
    index: &'a RustIndex,
}

impl<'a> ReturnedEquality<'a> {
    /// `None` when no type the owner returns has a hand-written `eq`, or when
    /// every such `eq` reads as telling the changed value from the old one. A
    /// type its own file declares without deriving `PartialEq` has one too: a
    /// macro, an alias or a renamed trait may write it where no `impl
    /// PartialEq for` that type is spelled.
    pub(in crate::analysis) fn establish(
        probe: &Probe,
        owner: &FunctionSummary,
        old_line: Option<&str>,
        index: &'a RustIndex,
    ) -> Option<Self> {
        if !matches!(
            probe.family,
            ProbeFamily::ReturnValue
                | ProbeFamily::MatchArm
                | ProbeFamily::Predicate
                | ProbeFamily::FieldConstruction
                | ProbeFamily::ErrorPath
        ) {
            return None;
        }
        let after = Returns::read(&owner.body, &owner.name)?;
        let candidates = handwritten_eqs(index);
        let self_type = super::impl_self_type_name(&owner.id.0);
        for name in named_types(&after.declared, self_type.as_deref()) {
            let eqs: Vec<&FunctionSummary> = candidates
                .iter()
                .filter(|(self_ty, _)| *self_ty == name)
                .map(|(_, function)| *function)
                .collect();
            let implemented = !eqs.is_empty();
            let definition = if implemented {
                definition(&name, owner, index)
            } else {
                underived(&own_declarations(&name, owner, index))
            };
            let Some(definition) = definition else {
                continue;
            };
            let subject = HandwrittenEq::new(
                name,
                definition,
                // An `eq` that is not found is one body that does not read.
                eqs.iter()
                    .map(|function| function.body.as_str())
                    .chain((!implemented).then_some("")),
                &|field| candidates.iter().any(|(name, _)| name == field),
                index
                    .functions()
                    .iter()
                    .all(|function| function.name != "discriminant"),
            );
            let reading = Reading {
                subject: &subject,
                self_type: self_type.as_deref(),
            };
            if reading.may_agree(probe, owner, old_line, &after) {
                let known = before(probe, owner, old_line).and_then(|before| {
                    KnownValues::read(&subject, &owner.name, self_type.as_deref(), &before, &after)
                });
                return Some(Self {
                    subject,
                    implemented,
                    known,
                    index,
                });
            }
        }
        None
    }

    /// Whether `assertion` compares the returned type by its own `==`.
    pub(in crate::analysis) fn decides(&self, test_body: &str, assertion: &str) -> bool {
        let Some(ast::Expr::MacroExpr(call)) =
            parse_clean_expression(assertion.trim().trim_end_matches(';'))
        else {
            return false;
        };
        let Some(call) = call.macro_call() else {
            return false;
        };
        let name = call.path().and_then(|path| last_segment(&path));
        let Some(arguments) = call
            .token_tree()
            .map(|tree| tree.syntax().text().to_string())
            .and_then(|tree| {
                let inner = tree.get(1..tree.len().checked_sub(1)?)?.to_string();
                parse_clean_expression(&format!("arguments({inner})"))
            })
            .and_then(|parsed| match parsed {
                ast::Expr::CallExpr(call) => call.arg_list(),
                _ => None,
            })
        else {
            return false;
        };
        let mut arguments = arguments.args();
        let locals = Locals::read(test_body);
        match name.as_deref() {
            Some("assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne") => arguments
                .next()
                .zip(arguments.next())
                .is_some_and(|(left, right)| self.compares(&left, &right, &locals)),
            Some("assert" | "debug_assert") => arguments.next().is_some_and(|condition| {
                condition
                    .syntax()
                    .descendants()
                    .filter_map(ast::BinExpr::cast)
                    .filter(|comparison| {
                        matches!(
                            comparison.op_kind(),
                            Some(ast::BinaryOp::CmpOp(ast::CmpOp::Eq { .. }))
                        )
                    })
                    .filter_map(|comparison| comparison.lhs().zip(comparison.rhs()))
                    .any(|(left, right)| self.compares(&left, &right, &locals))
            }),
            _ => false,
        }
    }

    /// One side that is the type decides; so do two sides whose type is not
    /// read when the type is known to have an `==`. A side of another type
    /// means another `==`. Two known values that `eq` tells apart in one version
    /// and not in the other show the change.
    fn compares(&self, left: &ast::Expr, right: &ast::Expr, locals: &Locals) -> bool {
        if self
            .known
            .as_ref()
            .is_some_and(|known| known.tell_versions_apart(&self.subject, left, right, locals))
        {
            return false;
        }
        match (self.side(left, locals), self.side(right, locals)) {
            (Side::Subject, _) | (_, Side::Subject) => true,
            (Side::Other, _) | (_, Side::Other) => false,
            (Side::Unread, Side::Unread) => self.implemented,
        }
    }

    fn side(&self, operand: &ast::Expr, locals: &Locals) -> Side {
        let operand = peeled(operand);
        if self.subject.builds(&operand, None) {
            return Side::Subject;
        }
        let all = |parts: Vec<ast::Expr>| {
            let sides: Vec<Side> = parts.iter().map(|part| self.side(part, locals)).collect();
            if sides.contains(&Side::Subject) {
                Side::Subject
            } else if !sides.is_empty() && sides.iter().all(|side| *side == Side::Other) {
                Side::Other
            } else {
                Side::Unread
            }
        };
        match &operand {
            ast::Expr::PathExpr(path) => match locals.value(path) {
                Some((value, earlier)) => self.side(&value, &earlier),
                None => Side::Unread,
            },
            ast::Expr::Literal(_) | ast::Expr::CastExpr(_) => Side::Other,
            ast::Expr::TupleExpr(tuple) => all(tuple.fields().collect()),
            ast::Expr::ArrayExpr(array) => all(array.exprs().collect()),
            ast::Expr::CallExpr(call) => {
                let wraps = matches!(call.expr(), Some(ast::Expr::PathExpr(path))
                if path.path().and_then(|path| last_segment(&path)).is_some_and(|name| {
                    name.starts_with(|first: char| first.is_ascii_uppercase())
                }));
                match call.arg_list() {
                    Some(arguments) if wraps => all(arguments.args().collect()),
                    _ => Side::Unread,
                }
            }
            ast::Expr::RecordExpr(record) => all(record
                .record_expr_field_list()
                .into_iter()
                .flat_map(|fields| fields.fields())
                .filter_map(|field| field.expr())
                .collect()),
            ast::Expr::MacroExpr(invocation) => {
                let call = invocation.macro_call();
                let name = call
                    .as_ref()
                    .and_then(|call| call.path())
                    .and_then(|path| last_segment(&path));
                if name.as_deref() == Some("format") {
                    Side::Other
                } else if names(invocation.syntax(), self.subject.name()) {
                    Side::Subject
                } else {
                    Side::Unread
                }
            }
            ast::Expr::FieldExpr(field) => {
                let name = field.name_ref().map(|name| name.text().to_string());
                if name.is_some_and(|name| self.subject.compares_field_by_value(&name)) {
                    Side::Other
                } else {
                    Side::Unread
                }
            }
            ast::Expr::MethodCallExpr(call) => self.method_side(call, locals),
            _ => Side::Unread,
        }
    }

    /// `unwrap` and its like hand the value on; a workspace getter is read by
    /// its declared return type.
    fn method_side(&self, call: &ast::MethodCallExpr, locals: &Locals) -> Side {
        let Some((name, receiver)) = call.name_ref().zip(call.receiver()) else {
            return Side::Unread;
        };
        let name = name.text().to_string();
        match name.as_str() {
            "unwrap" | "expect" | "clone" | "as_ref" | "unwrap_err" | "expect_err" | "ok"
            | "err" => return self.side(&receiver, locals),
            "len" | "count" | "to_string" | "is_empty" | "is_some" | "is_none" | "is_ok"
            | "is_err" => return Side::Other,
            _ => {}
        }
        let mut getters = self
            .index
            .functions()
            .iter()
            .filter(|function| function.name == name)
            .peekable();
        let other = getters.peek().is_some()
            && getters.all(|getter| {
                Returns::read(&getter.body, &getter.name).is_some_and(|returns| {
                    let self_type = super::impl_self_type_name(&getter.id.0);
                    named_types(&returns.declared, self_type.as_deref())
                        .iter()
                        .all(|name| {
                            name.starts_with(|first: char| first.is_ascii_lowercase())
                                || matches!(name.as_str(), "String" | "Option" | "Vec")
                        })
                })
            });
        if other { Side::Other } else { Side::Unread }
    }
}

/// The plain `let NAME = value;` statements of a test.
struct Locals(Vec<(String, ast::Expr)>);

impl Locals {
    fn read(body: &str) -> Self {
        let lets = parse_clean_source_file_memoized(body)
            .into_iter()
            .flat_map(|parse| {
                parse
                    .tree()
                    .syntax()
                    .descendants()
                    .filter_map(ast::LetStmt::cast)
                    .collect::<Vec<_>>()
            })
            .filter_map(|bound| {
                let ast::Pat::IdentPat(name) = bound.pat()? else {
                    return None;
                };
                Some((name.name()?.text().to_string(), bound.initializer()?))
            })
            .collect();
        Self(lets)
    }

    /// The one value `path` names, with the names bound before it. A name
    /// bound twice is not read.
    fn value(&self, path: &ast::PathExpr) -> Option<(ast::Expr, Self)> {
        let name = path.syntax().text().to_string();
        let mut bound = self
            .0
            .iter()
            .enumerate()
            .filter(|(_, (each, _))| *each == name);
        let (at, (_, value)) = bound.next()?;
        bound.next().is_none().then(|| {
            (
                value.clone(),
                Self(self.0.iter().take(at).cloned().collect()),
            )
        })
    }
}

/// What one side of a comparison is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// The type with the hand-written `eq`, bare or in a std wrapper.
    Subject,
    /// Another type.
    Other,
    Unread,
}

/// The declared return type of a function and every expression it returns, in
/// source order.
struct Returns {
    function: ast::Fn,
    declared: ast::Type,
    values: Vec<ast::Expr>,
}

impl Returns {
    fn read(body: &str, name: &str) -> Option<Self> {
        let parse = parse_clean_source_file(body)?;
        let mut items = parse
            .tree()
            .syntax()
            .children()
            .filter_map(ast::Item::cast)
            .collect::<Vec<_>>()
            .into_iter();
        let (Some(ast::Item::Fn(function)), None) = (items.next(), items.next()) else {
            return None;
        };
        if function.name()?.text() != name {
            return None;
        }
        let declared = function.ret_type()?.ty()?;
        let block = function.body()?;
        let mut pending: Vec<ast::Expr> = block
            .syntax()
            .descendants()
            .filter_map(ast::ReturnExpr::cast)
            .filter(|returned| nearest_body(returned.syntax()) == Some(block.syntax().clone()))
            .filter_map(|returned| returned.expr())
            .collect();
        pending.extend(block.tail_expr());
        let mut values = Vec::new();
        while let Some(expression) = pending.pop() {
            match &expression {
                ast::Expr::ReturnExpr(_) => {}
                ast::Expr::ParenExpr(inner) => pending.extend(inner.expr()),
                ast::Expr::BlockExpr(block) if block.modifier().is_none() => {
                    pending.extend(block.tail_expr());
                }
                ast::Expr::IfExpr(conditional) => {
                    pending.extend(conditional.then_branch().and_then(|then| then.tail_expr()));
                    pending.extend(match conditional.else_branch() {
                        Some(ast::ElseBranch::Block(block)) => Some(ast::Expr::BlockExpr(block)),
                        Some(ast::ElseBranch::IfExpr(next)) => Some(ast::Expr::IfExpr(next)),
                        None => None,
                    });
                }
                ast::Expr::MatchExpr(selection) => pending.extend(
                    selection
                        .match_arm_list()
                        .into_iter()
                        .flat_map(|list| list.arms())
                        .filter_map(|arm| arm.expr()),
                ),
                ast::Expr::MacroExpr(call) if diverges(call) => {}
                _ => values.push(expression),
            }
        }
        values.sort_by_key(|value| value.syntax().text_range().start());
        Some(Self {
            function,
            declared,
            values,
        })
    }
}

/// The owner with its one changed line put back.
fn before(probe: &Probe, owner: &FunctionSummary, old_line: Option<&str>) -> Option<Returns> {
    let at = probe.location.line.checked_sub(owner.start_line)?;
    Returns::read(&with_line(&owner.body, at, old_line?)?, &owner.name)
}

/// How the returned values of the two versions compare under `subject`.
struct Reading<'s> {
    subject: &'s HandwrittenEq,
    self_type: Option<&'s str>,
}

impl Reading<'_> {
    fn may_agree(
        &self,
        probe: &Probe,
        owner: &FunctionSummary,
        old_line: Option<&str>,
        after: &Returns,
    ) -> bool {
        if self.subject.separates_every_value() {
            return false;
        }
        let ty = &after.declared;
        let Some(at) = probe.location.line.checked_sub(owner.start_line) else {
            return true;
        };
        let any_open = || after.values.iter().any(|value| self.open(value, ty));
        let before = before(probe, owner, old_line)
            .filter(|before| before.values.len() == after.values.len());
        let changed: Option<Vec<(&ast::Expr, &ast::Expr)>> = before.as_ref().map(|before| {
            before
                .values
                .iter()
                .zip(&after.values)
                .filter(|(old, new)| old.syntax().text() != new.syntax().text())
                .collect()
        });
        if let Some(changed) = changed.as_ref().filter(|changed| !changed.is_empty()) {
            return !changed.iter().all(|(old, new)| self.apart(old, new, ty));
        }
        let agree = |left: &ast::Expr, right: &ast::Expr| {
            left.syntax().text() != right.syntax().text() && !self.apart(left, right, ty)
        };
        match probe.family {
            // A changed condition swaps the value of its own branch for one
            // of the values after it.
            ProbeFamily::Predicate => match branch_of(&after.function, probe, &owner.body, at) {
                Some(then) => {
                    let inside =
                        |value: &&ast::Expr| then.contains_range(value.syntax().text_range());
                    let later =
                        |value: &&ast::Expr| value.syntax().text_range().start() >= then.end();
                    let mut taken = after.values.iter().filter(inside).peekable();
                    if taken.peek().is_none() {
                        return any_open();
                    }
                    taken.any(|value| {
                        after
                            .values
                            .iter()
                            .filter(later)
                            .any(|other| agree(value, other))
                    })
                }
                None => any_open() || self.some_agree(after, &agree),
            },
            ProbeFamily::MatchArm => any_open() || self.some_agree(after, &agree),
            // The old text of a returned value is not at hand: any place for
            // the type on the changed line may be what changed.
            _ if changed.is_none() => {
                any_open()
                    || after.values.iter().any(|value| {
                        covers_line(value.syntax().text_range(), &owner.body, at)
                            && self.holds(value, ty)
                    })
            }
            _ => any_open(),
        }
    }

    fn some_agree(&self, after: &Returns, agree: &dyn Fn(&ast::Expr, &ast::Expr) -> bool) -> bool {
        after.values.iter().enumerate().any(|(at, value)| {
            after
                .values
                .iter()
                .skip(at + 1)
                .any(|other| agree(value, other))
        })
    }

    fn is_subject(&self, ty: &ast::Type) -> bool {
        let ast::Type::PathType(path) = ty else {
            return false;
        };
        path.path()
            .and_then(|path| last_segment(&path))
            .is_some_and(|name| {
                name == self.subject.name()
                    || name == "Self" && self.self_type == Some(self.subject.name())
            })
    }

    fn mentions(&self, ty: &ast::Type) -> bool {
        named_types(ty, self.self_type)
            .iter()
            .any(|name| name == self.subject.name())
    }

    /// Whether two differing values of type `ty` compare as different. A part
    /// that does not hold the subject keeps the reading it has elsewhere.
    fn apart(&self, left: &ast::Expr, right: &ast::Expr, ty: &ast::Type) -> bool {
        if !self.mentions(ty) {
            return true;
        }
        if self.is_subject(ty) {
            return self.subject.separates(left, right, self.self_type);
        }
        let (left, right) = (peeled(left), peeled(right));
        if let (ast::Type::TupleType(ty), ast::Expr::TupleExpr(left), ast::Expr::TupleExpr(right)) =
            (ty, &left, &right)
        {
            return ty.fields().zip(left.fields().zip(right.fields())).any(
                |(ty, (left, right))| {
                    left.syntax().text() != right.syntax().text() && self.apart(&left, &right, &ty)
                },
            );
        }
        match (std_constructor(&left), std_constructor(&right)) {
            (Some((left, _)), Some((right, _))) if left != right => true,
            (Some((name, Some(left))), Some((_, Some(right)))) => {
                constructor_argument(ty, &name).is_some_and(|ty| self.apart(&left, &right, &ty))
            }
            _ => false,
        }
    }

    /// Whether `value` holds a place for the subject.
    fn holds(&self, value: &ast::Expr, ty: &ast::Type) -> bool {
        self.any_place(value, ty, &|_| true)
    }

    /// Whether `value` holds the subject as something other than one closed
    /// value, so a change before it may reach it.
    fn open(&self, value: &ast::Expr, ty: &ast::Type) -> bool {
        self.any_place(value, ty, &|value| {
            self.subject.unit_variant(value, self.self_type).is_none()
        })
    }

    fn any_place(
        &self,
        value: &ast::Expr,
        ty: &ast::Type,
        test: &dyn Fn(&ast::Expr) -> bool,
    ) -> bool {
        if !self.mentions(ty) {
            return false;
        }
        let value = peeled(value);
        if self.is_subject(ty) {
            return test(&value);
        }
        if let (ast::Type::TupleType(ty), ast::Expr::TupleExpr(value)) = (ty, &value) {
            return ty
                .fields()
                .zip(value.fields())
                .any(|(ty, value)| self.any_place(&value, &ty, test));
        }
        match std_constructor(&value) {
            Some((_, None)) => false,
            Some((name, Some(inner))) => {
                constructor_argument(ty, &name).is_none_or(|ty| self.any_place(&inner, &ty, test))
            }
            None => true,
        }
    }
}

/// `Some(x)`, `Ok(x)`, `Err(x)` or `None`: its name and argument.
fn std_constructor(value: &ast::Expr) -> Option<(String, Option<ast::Expr>)> {
    match value {
        ast::Expr::PathExpr(path) => {
            let name = last_segment(&path.path()?)?;
            (name == "None").then_some((name, None))
        }
        ast::Expr::CallExpr(call) => {
            let ast::Expr::PathExpr(path) = call.expr()? else {
                return None;
            };
            let name = last_segment(&path.path()?)?;
            matches!(name.as_str(), "Some" | "Ok" | "Err")
                .then(|| call.arg_list()?.args().next())
                .flatten()
                .map(|argument| (name, Some(argument)))
        }
        _ => None,
    }
}

/// The type `ty` (`Option<T>`, `Result<T, E>`) gives the argument of `name`.
fn constructor_argument(ty: &ast::Type, name: &str) -> Option<ast::Type> {
    let ast::Type::PathType(path) = ty else {
        return None;
    };
    let mut arguments = path
        .path()?
        .segment()?
        .generic_arg_list()?
        .generic_args()
        .filter_map(|argument| match argument {
            ast::GenericArg::TypeArg(argument) => argument.ty(),
            _ => None,
        });
    arguments.nth(usize::from(name == "Err"))
}

/// Every type name in `ty`, with `Self` read as `self_type`.
fn named_types(ty: &ast::Type, self_type: Option<&str>) -> Vec<String> {
    ty.syntax()
        .descendants()
        .filter_map(ast::PathType::cast)
        .filter_map(|path| last_segment(&path.path()?))
        .map(|name| match self_type {
            Some(self_type) if name == "Self" => self_type.to_string(),
            _ => name,
        })
        .collect()
}

/// Every hand-written `eq` of a type with itself, by that type's name. An
/// `impl PartialEq<str> for Tier` is another comparison.
fn handwritten_eqs(index: &RustIndex) -> Vec<(String, &FunctionSummary)> {
    index
        .functions()
        .iter()
        .filter(|function| function.name == "eq")
        .filter_map(|function| {
            let rest = function.id.0.split("::impl ").nth(1)?;
            let (trait_ty, self_ty) = rest.rsplit_once("::")?.0.rsplit_once(" for ")?;
            let bare = |ty: &str| {
                let path = ty.split('<').next().unwrap_or("");
                path.rsplit("::").next().unwrap_or("").trim().to_string()
            };
            let name = bare(self_ty.trim_start_matches(['&', ' ']));
            let (_, rest) = trait_ty.split_once("PartialEq")?;
            let argument = bare(rest.trim().trim_start_matches('<'));
            let argument = argument.trim_end_matches('>').trim();
            (!name.is_empty() && (argument.is_empty() || argument == "Self" || argument == name))
                .then_some((name, function))
        })
        .collect()
}

/// The declaration of `name` the owner most likely returns: its own file's,
/// else the first in the workspace that does not derive `PartialEq`. `None`
/// for a derived one, and for a type the workspace does not declare.
fn definition(name: &str, owner: &FunctionSummary, index: &RustIndex) -> Option<Definition> {
    let mut found = own_declarations(name, owner, index);
    if found.is_empty() {
        found = workspace_declarations(name, index);
    }
    underived(&found)
}

/// The declarations of `name` in the owner's file: those of the owner's own
/// module when it has one, since a type of that name in another module
/// (`mod other { struct Money(..) }`) is another type.
fn own_declarations(name: &str, owner: &FunctionSummary, index: &RustIndex) -> Vec<ast::Adt> {
    let Some(facts) = index.files().get(&owner.file) else {
        return Vec::new();
    };
    let source = facts.data().source.as_ref();
    let mut found = declarations(name, source);
    if found.len() > 1
        && let Some(module) = module_of_owner(owner, source)
    {
        let beside = |adt: &ast::Adt| enclosing_module(adt.syntax()) == Some(module);
        if found.iter().any(beside) {
            found.retain(beside);
        }
    }
    found
}

/// The span of the nearest `mod` around an item, or of the file; `None` inside
/// a function.
fn enclosing_module(node: &SyntaxNode) -> Option<TextRange> {
    for ancestor in node.ancestors().skip(1) {
        if ast::Fn::can_cast(ancestor.kind()) {
            return None;
        }
        if ast::Module::can_cast(ancestor.kind()) || ast::SourceFile::can_cast(ancestor.kind()) {
            return Some(ancestor.text_range());
        }
    }
    None
}

fn module_of_owner(owner: &FunctionSummary, source: &str) -> Option<TextRange> {
    let file = parse_clean_source_file_memoized(source)?.tree();
    let mut functions = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|name| name.text() == owner.name.as_str())
                && covers_line(
                    function.syntax().text_range(),
                    source,
                    owner.start_line.saturating_sub(1),
                )
        });
    let function = functions.next()?;
    functions
        .next()
        .is_none()
        .then(|| enclosing_module(function.syntax()))?
}

fn workspace_declarations(name: &str, index: &RustIndex) -> Vec<ast::Adt> {
    index
        .files()
        .values()
        .flat_map(|facts| declarations(name, facts.data().source.as_ref()))
        .collect()
}

/// #21796: whether every declaration of `name` in the workspace derives
/// `PartialEq` itself, so no `==` of it is written where ripr does not look.
pub(super) fn every_declaration_derives_equality(name: &str, index: &RustIndex) -> bool {
    let found = workspace_declarations(name, index);
    !found.is_empty() && found.iter().all(derives_equality)
}

fn declarations(name: &str, source: &str) -> Vec<ast::Adt> {
    if !source.contains(&format!("struct {name}")) && !source.contains(&format!("enum {name}")) {
        return Vec::new();
    }
    parse_clean_source_file_memoized(source)
        .map(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::Adt::cast)
                .filter(|adt| adt.name().is_some_and(|found| found.text() == name))
                .collect()
        })
        .unwrap_or_default()
}

fn underived(found: &[ast::Adt]) -> Option<Definition> {
    found
        .iter()
        .find(|adt| !derives_equality(adt))
        .map(Definition::read)
}

fn derives_equality(adt: &ast::Adt) -> bool {
    adt.attrs().any(|attribute| {
        let text = attribute.syntax().text().to_string();
        text.contains("derive") && names(attribute.syntax(), "PartialEq")
    })
}

fn names(node: &SyntaxNode, name: &str) -> bool {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| token.text() == name)
}

/// The body of the function, closure or `async` block a `return` leaves.
fn nearest_body(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors().find_map(|ancestor| {
        if let Some(function) = ast::Fn::cast(ancestor.clone()) {
            return function.body().map(|body| body.syntax().clone());
        }
        let deferred = ast::ClosureExpr::can_cast(ancestor.kind())
            || ast::BlockExpr::cast(ancestor.clone())
                .is_some_and(|block| block.modifier().is_some());
        deferred.then_some(ancestor)
    })
}

fn diverges(call: &ast::MacroExpr) -> bool {
    call.macro_call()
        .and_then(|call| last_segment(&call.path()?))
        .is_some_and(|name| {
            matches!(
                name.as_str(),
                "panic" | "unreachable" | "todo" | "unimplemented"
            )
        })
}

/// The branch the probe's condition selects.
fn branch_of(function: &ast::Fn, probe: &Probe, body: &str, line: usize) -> Option<TextRange> {
    let mut found = function
        .syntax()
        .descendants()
        .filter_map(ast::IfExpr::cast)
        .filter(|conditional| {
            conditional.condition().is_some_and(|condition| {
                covers_line(condition.syntax().text_range(), body, line)
                    && condition
                        .syntax()
                        .text()
                        .to_string()
                        .contains(probe.expression.trim())
            })
        })
        .filter_map(|conditional| Some(conditional.then_branch()?.syntax().text_range()));
    let only = found.next()?;
    found.next().is_none().then_some(only)
}

fn covers_line(range: TextRange, body: &str, line: usize) -> bool {
    let line_at = |offset: usize| {
        body.get(..offset)
            .map(|before| before.bytes().filter(|byte| *byte == b'\n').count())
    };
    line_at(range.start().into())
        .zip(line_at(range.end().into()))
        .is_some_and(|(first, last)| (first..=last).contains(&line))
}

fn with_line(body: &str, at: usize, old: &str) -> Option<String> {
    let mut lines: Vec<&str> = body.lines().collect();
    *lines.get_mut(at)? = old;
    Some(lines.join("\n"))
}
