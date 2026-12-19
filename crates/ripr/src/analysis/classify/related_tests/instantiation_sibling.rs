//! Sibling inherent impls on other instantiations of one generic type (#17959).
//!
//! `impl Conn<Open> { fn cost(&self) }` beside `impl Conn<Closed> { fn cost(&self) }`
//! share a type name and a method name. The receiver reading types a call's
//! receiver by the type's name alone and drops its generic arguments, so
//! `Conn { state: Closed, .. }.cost(100)` would be credited to the
//! `Conn<Open>` owner although the other impl runs.
//!
//! Two inherent impls of one type may define the same method only for
//! instantiations that do not overlap, so a sibling whose self type is
//! written with other arguments is positive evidence that the generic
//! arguments select the method. With such a sibling indexed, a receiver
//! names the owner only when its instantiation is written in the workspace
//! and equals the owner's impl header:
//!
//! - a `let` annotation spelled as the owner's self type (`let c: Conn<Open>`);
//! - a tuple or record literal of the type whose field declared as a type
//!   parameter holds a suffixed numeric literal of the owner's argument
//!   (`W(1u8)` for `impl W<u8>`) or, in the owner's own file, the one unit
//!   struct of that name (`Conn { state: Open, .. }` for `impl Conn<Open>`);
//! - a path call whose every indexed candidate declares the owner's self
//!   type as its return type: one free function (`fn opened() -> Conn<Open>`)
//!   or the type's associated functions of that name (`Conn::fresh()` with
//!   `-> Self` inside `impl Conn<Open>`, or `-> Self` anywhere under a
//!   turbofish spelled as the owner's arguments, `Conn::<Open>::make()`).
//!
//! Anything else (a method-call chain, an unsuffixed literal, a parameter,
//! an inferred annotation) leaves the instantiation unread and the relation
//! stays name-only. An owner whose impl header declares generic parameters
//! (`impl<T> W<Vec<T>>`) has no single spelling to compare and is not
//! gated. This reading only refuses.

use super::{FunctionContainer, FunctionSummary, RustIndex, compact_impl_type_name};
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasArgList, HasGenericArgs, HasGenericParams, HasName},
};
use std::path::Path;

/// The owner's impl header and the declaration of its generic type, built
/// only when a sibling instantiation defines the owner's method.
pub(super) struct InstantiationGate<'a> {
    index: &'a RustIndex,
    /// The owner's self type without whitespace (`Conn<Open>`).
    own: String,
    base: String,
    /// One entry per type parameter, in declaration order: the owner's
    /// argument for it and the field declared with exactly that parameter.
    selectors: Vec<Selector>,
}

struct Selector {
    argument: String,
    field: Option<FieldKey>,
    /// The argument is the one unit struct of its name in the owner's file,
    /// and the test is written in that file.
    unit_struct: bool,
}

enum FieldKey {
    Named(String),
    Position(usize),
}

impl<'a> InstantiationGate<'a> {
    /// `None` when no other indexed inherent method of `owner`'s name is
    /// defined on the same named type under generic arguments written
    /// differently from the owner's impl header: nothing then needs the
    /// receiver's arguments, and the name-typed reading is unchanged.
    pub(super) fn for_owner(
        owner: &FunctionSummary,
        index: &'a RustIndex,
        test_file: &Path,
    ) -> Option<Self> {
        if !owner.item.has_self_param {
            return None;
        }
        let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
            return None;
        };
        let own = without_whitespace(self_ty);
        if !own.contains('<') {
            return None;
        }
        let base = compact_impl_type_name(self_ty)?;
        let functions = index.functions();
        let unraw = owner.name.strip_prefix("r#").unwrap_or(&owner.name);
        let sibling = index
            .call_identity_memos
            .function_positions_named(index, unraw)
            .iter()
            .filter_map(|&position| functions.get(position))
            .any(|function| {
                function.item.has_self_param
                    && !(function.file == owner.file && function.start_line == owner.start_line)
                    && matches!(&function.item.container,
                    FunctionContainer::Inherent { self_ty: other }
                        if compact_impl_type_name(other).as_deref() == Some(base.as_str())
                            && without_whitespace(other) != own)
            });
        if !sibling {
            return None;
        }
        let tree = index
            .source_syntax
            .get(index, &owner.file)
            .and_then(|syntax| syntax.tree());
        // `impl<T> W<Vec<T>>` covers many instantiations: no one spelling
        // names the owner, so its receivers keep the name-typed reading.
        if tree.as_ref().is_some_and(|tree| {
            tree.syntax()
                .descendants()
                .filter_map(ast::Impl::cast)
                .any(|block| {
                    block.trait_().is_none()
                        && block.generic_param_list().is_some()
                        && block.self_ty().is_some_and(|ty| {
                            without_whitespace(&ty.syntax().text().to_string()) == own
                        })
                })
        }) {
            return None;
        }
        // An unread declaration leaves no selector: only an annotation or a
        // declared return type spelled as the owner's self type then names
        // the instantiation.
        let selectors = tree
            .and_then(|tree| selectors(&tree, &own, &base, test_file == owner.file.as_path()))
            .unwrap_or_default();
        Some(Self {
            index,
            own,
            base,
            selectors,
        })
    }

    /// Whether the receiver of the call at `node` is written in the test as
    /// the owner's instantiation. `scope` anchors a call parsed out of an
    /// assertion macro in the statement list that holds the macro.
    pub(super) fn admits(&self, node: &SyntaxNode, scope: Option<&SyntaxNode>) -> bool {
        let receiver = if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            call.receiver()
        } else {
            ast::CallExpr::cast(node.clone())
                .and_then(|call| call.arg_list())
                .and_then(|arguments| arguments.args().next())
        };
        let Some(receiver) = receiver.and_then(plain_operand) else {
            return false;
        };
        let ast::Expr::PathExpr(path) = &receiver else {
            return self.value_is_owner_instantiation(&receiver);
        };
        let name = path.syntax().text().to_string();
        let Some(binding) = visible_let(name.trim(), scope.unwrap_or(node)) else {
            return false;
        };
        let Some(ast::Pat::IdentPat(_)) = binding.pat() else {
            return false;
        };
        match binding.ty() {
            Some(annotation) => {
                without_whitespace(&annotation.syntax().text().to_string()) == self.own
            }
            None => binding
                .initializer()
                .and_then(plain_operand)
                .is_some_and(|value| self.value_is_owner_instantiation(&value)),
        }
    }

    fn value_is_owner_instantiation(&self, value: &ast::Expr) -> bool {
        self.literal_is_owner_instantiation(value) || self.call_returns_owner_instantiation(value)
    }

    /// A path call whose every indexed candidate declares the owner's self
    /// type as its return type.
    fn call_returns_owner_instantiation(&self, value: &ast::Expr) -> bool {
        let ast::Expr::CallExpr(call) = value else {
            return false;
        };
        let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
            return false;
        };
        let Some(path) = callee.path() else {
            return false;
        };
        let mut segments = Vec::new();
        for segment in path.segments() {
            let Some(name) = segment.name_ref() else {
                return false;
            };
            let arguments = segment
                .generic_arg_list()
                .map(|list| without_whitespace(&list.syntax().text().to_string()));
            segments.push((name.text().to_string(), arguments));
        }
        let functions = self.index.functions();
        let named = |name: &str| {
            self.index
                .call_identity_memos
                .function_positions_named(self.index, name.strip_prefix("r#").unwrap_or(name))
                .iter()
                .filter_map(|&position| functions.get(position))
        };
        match segments.as_slice() {
            [(name, None)] => {
                let mut declared = named(name);
                let (Some(function), None) = (declared.next(), declared.next()) else {
                    return false;
                };
                function.item.container == FunctionContainer::Free
                    && !function.item.has_self_param
                    && declared_return(function, self.index).as_deref() == Some(self.own.as_str())
            }
            [(ty, turbofish), (name, None)] if *ty == self.base => {
                // `Conn::<Open>` spells the instantiation `Self` names.
                let spelled = turbofish.as_ref().is_some_and(|arguments| {
                    format!("{}{}", self.base, arguments.trim_start_matches("::")) == self.own
                });
                let mut candidates = named(name)
                    .filter(|function| {
                        matches!(&function.item.container,
                            FunctionContainer::Inherent { self_ty }
                                if compact_impl_type_name(self_ty).as_deref()
                                    == Some(self.base.as_str()))
                    })
                    .peekable();
                candidates.peek().is_some()
                    && candidates.all(|function| {
                        let FunctionContainer::Inherent { self_ty } = &function.item.container
                        else {
                            return false;
                        };
                        !function.item.has_self_param
                            && declared_return(function, self.index).is_some_and(|returned| {
                                returned == self.own
                                    || (returned == "Self"
                                        && (spelled || without_whitespace(self_ty) == self.own))
                            })
                    })
            }
            _ => false,
        }
    }

    fn literal_is_owner_instantiation(&self, value: &ast::Expr) -> bool {
        if self.selectors.is_empty() {
            return false;
        }
        let field_value = |key: &FieldKey| -> Option<ast::Expr> {
            match (value, key) {
                (ast::Expr::CallExpr(call), FieldKey::Position(at)) => {
                    let ast::Expr::PathExpr(callee) = call.expr()? else {
                        return None;
                    };
                    (callee.syntax().text().to_string().trim() == self.base)
                        .then(|| call.arg_list()?.args().nth(*at))
                        .flatten()
                }
                (ast::Expr::RecordExpr(record), FieldKey::Named(name)) => {
                    let path = record.path()?.syntax().text().to_string();
                    if path.trim() != self.base {
                        return None;
                    }
                    let list = record.record_expr_field_list()?;
                    // `..base` may carry a value of another instantiation.
                    if list.spread().is_some() || list.dotdot_token().is_some() {
                        return None;
                    }
                    list.fields()
                        .find(|field| {
                            field
                                .name_ref()
                                .is_some_and(|field_name| field_name.text() == name.as_str())
                        })
                        // The shorthand `Conn { state }` holds a binding
                        // this reading does not type.
                        .and_then(|field| field.expr())
                }
                _ => None,
            }
        };
        self.selectors.iter().all(|selector| {
            selector
                .field
                .as_ref()
                .and_then(field_value)
                .and_then(plain_value)
                .is_some_and(|value| value_has_type(&value, selector))
        })
    }
}

/// Parentheses and borrows keep the receiver's instantiation.
fn plain_operand(mut expression: ast::Expr) -> Option<ast::Expr> {
    for _ in 0..32 {
        expression = match &expression {
            ast::Expr::ParenExpr(inner) => inner.expr()?,
            ast::Expr::RefExpr(inner) => inner.expr()?,
            _ => return Some(expression),
        };
    }
    None
}

/// Parentheses keep a field value's type; a borrow does not.
fn plain_value(mut expression: ast::Expr) -> Option<ast::Expr> {
    for _ in 0..32 {
        expression = match &expression {
            ast::Expr::ParenExpr(inner) => inner.expr()?,
            _ => return Some(expression),
        };
    }
    None
}

const NUMERIC_TYPES: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

/// A suffixed numeric literal of the selector's primitive argument, or a
/// path that spells its unit struct.
fn value_has_type(value: &ast::Expr, selector: &Selector) -> bool {
    let argument = selector.argument.as_str();
    let text = value.syntax().text().to_string();
    let text = text.trim();
    match value {
        ast::Expr::Literal(_) => {
            NUMERIC_TYPES.contains(&argument)
                && text.strip_suffix(argument).is_some_and(|digits| {
                    digits.starts_with(|ch: char| ch.is_ascii_digit())
                        // `0x1f32` is a hex integer, not an `f32`.
                        && digits
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || byte == b'_' || byte == b'.')
                })
        }
        ast::Expr::PathExpr(_) => selector.unit_struct && text == argument,
        _ => false,
    }
}

/// The declared return type of a synchronous function without generic
/// parameters of its own, whitespace removed.
fn declared_return(function: &FunctionSummary, index: &RustIndex) -> Option<String> {
    if !function.item.has_body
        || crate::analysis::classify::function_declaration_is_async(function, index) != Some(false)
    {
        return None;
    }
    let parse = index.source_syntax.parse_fragment(&function.body)?;
    let tree = parse.tree();
    let mut declarations = tree.syntax().children().filter_map(ast::Fn::cast);
    let (Some(declared), None) = (declarations.next(), declarations.next()) else {
        return None;
    };
    // A type parameter of the function could be spelled like an argument.
    if declared.generic_param_list().is_some() {
        return None;
    }
    let returned = declared.ret_type()?.ty()?;
    Some(without_whitespace(&returned.syntax().text().to_string()))
}

/// Whether `name` is declared once in `tree`, as a unit struct, and no
/// `use` brings another item of that name into a module of the file.
fn sole_unit_struct(tree: &ast::SourceFile, name: &str) -> bool {
    if NUMERIC_TYPES.contains(&name) {
        return false;
    }
    let mut declared = tree
        .syntax()
        .descendants()
        .filter_map(ast::Name::cast)
        .filter(|declared| declared.text() == name);
    let (Some(declaration), None) = (declared.next(), declared.next()) else {
        return false;
    };
    let unit = declaration
        .syntax()
        .parent()
        .and_then(ast::Struct::cast)
        .is_some_and(|item| item.field_list().is_none() && item.semicolon_token().is_some());
    unit && !tree
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .any(|import| {
            import
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|last| last.text() == name)
        })
}

/// The nearest `let` that binds `name` in a statement list around `call`
/// and ends before it. A closure, match arm, loop or condition between the
/// call and that list may bind the name instead, so any of them refuses.
pub(super) fn visible_let(name: &str, call: &SyntaxNode) -> Option<ast::LetStmt> {
    if name.is_empty() {
        return None;
    }
    let binds = |pattern: Option<ast::Pat>| {
        pattern.is_some_and(|pattern| {
            pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
        })
    };
    for ancestor in call.ancestors().skip(1) {
        if ast::ClosureExpr::can_cast(ancestor.kind())
            || ast::MatchArm::can_cast(ancestor.kind())
            || ast::ForExpr::can_cast(ancestor.kind())
            || ast::IfExpr::can_cast(ancestor.kind())
            || ast::WhileExpr::can_cast(ancestor.kind())
        {
            return None;
        }
        if let Some(list) = ast::StmtList::cast(ancestor.clone()) {
            let binding = list
                .syntax()
                .children()
                .filter_map(ast::LetStmt::cast)
                .filter(|binding| binding.syntax().text_range().end() <= call.text_range().start())
                .filter(|binding| binds(binding.pat()))
                .last();
            if binding.is_some() {
                return binding;
            }
        }
        if ast::Fn::can_cast(ancestor.kind()) {
            return None;
        }
    }
    None
}

/// The owner's argument for each type parameter of the one struct named
/// `base` in the owner's file, with the field declared as exactly that
/// parameter. `None` when the declaration is not read that way: no or
/// several structs of the name, a lifetime or const parameter, or an
/// argument count that differs from the parameter count.
fn selectors(
    tree: &ast::SourceFile,
    own: &str,
    base: &str,
    test_in_owner_file: bool,
) -> Option<Vec<Selector>> {
    let mut declarations = tree
        .syntax()
        .descendants()
        .filter_map(ast::Struct::cast)
        .filter(|declaration| declaration.name().is_some_and(|name| name.text() == base));
    let (Some(declaration), None) = (declarations.next(), declarations.next()) else {
        return None;
    };
    let mut parameters = Vec::new();
    for parameter in declaration.generic_param_list()?.generic_params() {
        let ast::GenericParam::TypeParam(parameter) = parameter else {
            return None;
        };
        parameters.push(parameter.name()?.text().to_string());
    }
    let arguments = top_level_arguments(own)?;
    if arguments.len() != parameters.len() {
        return None;
    }
    let field_of = |parameter: &str| -> Option<FieldKey> {
        match declaration.field_list()? {
            ast::FieldList::RecordFieldList(list) => list.fields().find_map(|field| {
                (field.ty()?.syntax().text().to_string().trim() == parameter)
                    .then(|| {
                        field
                            .name()
                            .map(|name| FieldKey::Named(name.text().to_string()))
                    })
                    .flatten()
            }),
            ast::FieldList::TupleFieldList(list) => {
                list.fields().enumerate().find_map(|(at, field)| {
                    (field.ty()?.syntax().text().to_string().trim() == parameter)
                        .then_some(FieldKey::Position(at))
                })
            }
        }
    };
    Some(
        parameters
            .iter()
            .zip(arguments)
            .map(|(parameter, argument)| Selector {
                unit_struct: test_in_owner_file && sole_unit_struct(tree, &argument),
                field: field_of(parameter),
                argument,
            })
            .collect(),
    )
}

/// The top-level generic arguments of a whitespace-free self type
/// (`Pair<u8,Vec<u16>>` gives `["u8", "Vec<u16>"]`).
fn top_level_arguments(own: &str) -> Option<Vec<String>> {
    let open = own.find('<')?;
    let inner = own.get(open + 1..)?.strip_suffix('>')?;
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (at, ch) in inner.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                arguments.push(inner.get(start..at)?.to_string());
                start = at + 1;
            }
            _ => {}
        }
    }
    arguments.push(inner.get(start..)?.to_string());
    arguments.retain(|argument| !argument.is_empty());
    (!arguments.is_empty()).then_some(arguments)
}

fn without_whitespace(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}
