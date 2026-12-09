//! Written selector and call bindings from one admitted file. A receiver or
//! imported package identity does not establish the implementation of a method.
use super::{
    parser::Limit,
    scope::{Enclosing, Kind, Owner, ScopeFacts},
};
use std::ops::Range;
use tree_sitter::Node;

pub(super) const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum State {
    PackageSelector,
    SamePackageFunction,
    LocalReceiver,
    FunctionOrMethodValue,
    SelectorValue,
    DynamicReceiver,
    Unresolved,
    Unsupported,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Origin {
    Import {
        path: String,
        declaration: Range<usize>,
    },
    Declaration {
        file: Option<String>,
        span: Range<usize>,
        kind: Kind,
    },
}

/// All spans refer to the current file unless Origin names a sibling file.
/// A standalone selector is a value access and does not establish a call.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Fact {
    pub(super) expression: Range<usize>,
    pub(super) callee: Range<usize>,
    pub(super) receiver: Option<Range<usize>>,
    pub(super) member: Option<Range<usize>>,
    /// Written call/conversion syntax. Only the state records what was bound.
    pub(super) call_syntax: bool,
    pub(super) state: State,
    pub(super) origin: Option<Origin>,
}

pub(super) fn collect<'a>(
    source: &str,
    root: Node<'_>,
    scopes: &'a ScopeFacts<'a>,
    enclosing: impl Fn(&str) -> Enclosing<'a>,
    other_kind: impl Fn(&str, &Range<usize>) -> Option<Kind>,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<Fact>, Limit> {
    let resolve = |node: Node<'_>| match scopes.owner_at(node.byte_range(), &enclosing) {
        Owner::Declared(binding) => Some(Origin::Declaration {
            file: None,
            span: binding.declaration.clone(),
            kind: binding.kind,
        }),
        Owner::Enclosing(Enclosing::OtherFile { path, declaration }) => {
            other_kind(path, &declaration).map(|kind| Origin::Declaration {
                file: Some(path.to_owned()),
                span: declaration,
                kind,
            })
        }
        Owner::Enclosing(Enclosing::Import { path, declaration }) => Some(Origin::Import {
            path: path.to_owned(),
            declaration,
        }),
        _ => None,
    };
    let mut facts = Vec::new();
    let mut reference_bytes = 0;
    let mut cursor = root.walk();
    loop {
        if cancelled() {
            return Err(Limit::Cancelled);
        }
        let node = cursor.node();
        let callee = match node.kind() {
            "call_expression" => node.child_by_field_name("function"),
            // The Go grammar represents a single-argument generic call using
            // conversion syntax. Only the registered declaration resolves it.
            "type_conversion_expression" => node.child_by_field_name("type"),
            "selector_expression" if !used_as_callee(node) => Some(node),
            _ => None,
        };
        if let Some(callee) = callee {
            let mut fact = classify(source, root, node, callee, &resolve);
            if node.has_error() || node.is_missing() {
                fact.state = State::Unresolved;
                fact.origin = None;
            }
            reference_bytes += match &fact.origin {
                Some(Origin::Import { path, .. }) => path.len(),
                Some(Origin::Declaration {
                    file: Some(path), ..
                }) => path.len(),
                _ => 0,
            };
            if facts.len() >= super::parser::MAX_REGIONS
                || reference_bytes > super::parser::MAX_BYTES
            {
                return Err(Limit::Regions);
            }
            facts.push(fact);
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(facts);
            }
        }
    }
}

fn only_expression(node: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    let mut children = node
        .named_children(&mut cursor)
        .filter(|n| n.kind() != "comment");
    let child = children.next()?;
    children.next().is_none().then_some(child)
}

fn unparenthesized(mut node: Node<'_>) -> Node<'_> {
    while node.kind() == "parenthesized_expression" {
        let Some(child) = only_expression(node) else {
            break;
        };
        node = child;
    }
    node
}

fn used_as_callee(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        if parent.kind() == "parenthesized_expression" {
            node = parent;
            continue;
        }
        return parent.kind() == "call_expression"
            && parent.child_by_field_name("function") == Some(node);
    }
    false
}

fn classify(
    source: &str,
    root: Node<'_>,
    expression: Node<'_>,
    callee: Node<'_>,
    resolve: &impl Fn(Node<'_>) -> Option<Origin>,
) -> Fact {
    let call_syntax = expression.kind() != "selector_expression";
    let mut fact = Fact {
        expression: expression.byte_range(),
        callee: callee.byte_range(),
        receiver: None,
        member: None,
        call_syntax,
        state: State::Unsupported,
        origin: None,
    };
    let callee = unparenthesized(callee);
    match callee.kind() {
        "identifier" | "type_identifier" => {
            fact.origin = resolve(callee);
            fact.state = identifier_state(fact.origin.as_ref());
        }
        "index_expression" | "generic_type" => {
            let Some(base) = callee
                .child_by_field_name("operand")
                .or_else(|| callee.child_by_field_name("type"))
            else {
                return fact;
            };
            if matches!(base.kind(), "identifier" | "type_identifier") {
                fact.origin = resolve(base);
                fact.state = identifier_state(fact.origin.as_ref());
            } else if matches!(base.kind(), "selector_expression" | "qualified_type") {
                let qualifier = base
                    .child_by_field_name("operand")
                    .or_else(|| base.child_by_field_name("package"));
                fact.receiver = qualifier.map(|q| q.byte_range());
                fact.member = base
                    .child_by_field_name("field")
                    .or_else(|| base.child_by_field_name("name"))
                    .map(|n| n.byte_range());
                fact.origin = qualifier.and_then(resolve);
                // A registered package alone cannot distinguish a generic
                // function/type from indexing a collection of function values.
                fact.state = State::Unresolved;
            }
        }
        "selector_expression" => {
            let (Some(base), Some(member)) = (
                callee.child_by_field_name("operand"),
                callee.child_by_field_name("field"),
            ) else {
                fact.state = State::Unresolved;
                return fact;
            };
            fact.receiver = Some(base.byte_range());
            fact.member = Some(member.byte_range());
            let base = unparenthesized(base);
            if base.kind() == "identifier" {
                fact.origin = resolve(base);
                fact.state = match &fact.origin {
                    Some(Origin::Import { path, .. }) if path == "reflect" => {
                        State::DynamicReceiver
                    }
                    Some(Origin::Import { .. }) => State::PackageSelector,
                    Some(Origin::Declaration {
                        kind: Kind::Type | Kind::TypeParameter,
                        ..
                    }) => State::FunctionOrMethodValue,
                    Some(Origin::Declaration { .. }) if !call_syntax => State::SelectorValue,
                    Some(Origin::Declaration {
                        kind: Kind::Receiver,
                        ..
                    }) => State::LocalReceiver,
                    Some(Origin::Declaration {
                        file: None,
                        span,
                        kind: Kind::Short,
                        ..
                    }) if inferred_composite(root, span, resolve, source) => State::LocalReceiver,
                    Some(Origin::Declaration {
                        file: None, span, ..
                    }) if declared_struct(root, span, resolve) => State::LocalReceiver,
                    Some(Origin::Declaration { .. }) => State::DynamicReceiver,
                    None => State::Unresolved,
                };
            } else if let Some(origin) = composite_type(base, resolve, source) {
                fact.origin = Some(origin);
                fact.state = if call_syntax {
                    State::LocalReceiver
                } else {
                    State::SelectorValue
                };
            } else {
                fact.state = State::DynamicReceiver;
            }
        }
        "func_literal" => fact.state = State::FunctionOrMethodValue,
        "call_expression" => fact.state = State::DynamicReceiver,
        _ => {}
    }
    fact
}

fn identifier_state(origin: Option<&Origin>) -> State {
    match origin {
        Some(Origin::Declaration {
            kind: Kind::Function,
            ..
        }) => State::SamePackageFunction,
        Some(Origin::Declaration {
            kind: Kind::Type | Kind::TypeParameter | Kind::Const,
            ..
        }) => State::Unsupported,
        Some(Origin::Declaration { .. }) => State::FunctionOrMethodValue,
        _ => State::Unresolved,
    }
}

/// Local parameters/variables with a named struct type can prove a concrete
/// receiver binding. A same-spelled interface, alias or imported type cannot.
fn declared_struct(
    root: Node<'_>,
    span: &Range<usize>,
    resolve: &impl Fn(Node<'_>) -> Option<Origin>,
) -> bool {
    let Some(decl) = root
        .named_descendant_for_byte_range(span.start, span.end)
        .and_then(|n| n.parent())
    else {
        return false;
    };
    let Some(mut ty) = decl.child_by_field_name("type") else {
        return false;
    };
    if ty.kind() == "pointer_type" {
        let Some(inner) = only_expression(ty) else {
            return false;
        };
        ty = inner;
    }
    let Some(Origin::Declaration {
        file: None,
        span: type_span,
        kind: Kind::Type,
    }) = resolve(ty)
    else {
        return false;
    };
    root.named_descendant_for_byte_range(type_span.start, type_span.end)
        .and_then(|name| name.parent())
        .filter(|spec| spec.kind() == "type_spec")
        .and_then(|spec| spec.child_by_field_name("type"))
        .is_some_and(|n| n.kind() == "struct_type")
}

/// For a short declaration, only its own single composite initializer proves
/// that the declared variable's static type is concrete. Assignment to an
/// explicitly declared interface variable cannot provide that evidence.
fn inferred_composite(
    root: Node<'_>,
    span: &Range<usize>,
    resolve: &impl Fn(Node<'_>) -> Option<Origin>,
    source: &str,
) -> bool {
    let Some(name) = root.named_descendant_for_byte_range(span.start, span.end) else {
        return false;
    };
    let Some(list) = name.parent() else {
        return false;
    };
    let Some(decl) = list.parent() else {
        return false;
    };
    decl.kind() == "short_var_declaration"
        && decl.child_by_field_name("left") == Some(list)
        && only_expression(list) == Some(name)
        && decl
            .child_by_field_name("right")
            .and_then(only_expression)
            .and_then(|rhs| composite_type(rhs, resolve, source))
            .is_some()
}

fn composite_type(
    node: Node<'_>,
    resolve: &impl Fn(Node<'_>) -> Option<Origin>,
    source: &str,
) -> Option<Origin> {
    let mut literal = unparenthesized(node);
    if literal.kind() == "unary_expression" {
        let op = literal.child_by_field_name("operator")?;
        if source.get(op.byte_range())? != "&" {
            return None;
        }
        literal = unparenthesized(literal.child_by_field_name("operand")?);
    }
    if literal.kind() != "composite_literal" {
        return None;
    }
    let ty = literal.child_by_field_name("type")?;
    if ty.kind() != "type_identifier" {
        return None;
    }
    let origin = resolve(ty)?;
    matches!(
        origin,
        Origin::Declaration {
            kind: Kind::Type,
            ..
        }
    )
    .then_some(origin)
}

#[cfg(test)]
mod tests;
