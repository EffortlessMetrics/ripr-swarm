//! Direct registration calls on the lexical parameter of an admitted test or
//! callback. Parent indices refer to earlier rows; None denotes the top-level test.
use super::super::{
    parser::Limit,
    scope::{Enclosing, Kind, Owner, ScopeFacts},
};
use super::{meaningful_children, parameter_name, pointee};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use tree_sitter::Node;

mod spelling;

const MAX_SUBJECTS: usize = 128;
const MAX_DEPTH: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub(in super::super) enum Tree {
    Registered {
        rows: Vec<Registration>,
        // A helper or unrecognized callback can register children even when
        // no direct registration could be retained for this particular parent.
        opaque: BTreeSet<Parent>,
    },
    Limited(TreeLimit),
}

#[derive(Debug, PartialEq, Eq)]
pub(in super::super) enum TreeLimit {
    Depth,
    Subjects,
    ReceiverMayChange,
}

#[derive(Debug, PartialEq, Eq)]
pub(in super::super) struct Registration {
    pub(in super::super) parent: Option<usize>,
    pub(in super::super) call: Range<usize>,
    pub(in super::super) receiver: Range<usize>,
    pub(in super::super) callback: Range<usize>,
    // A computed expression's exact span is its stable, source-bound placeholder.
    pub(in super::super) name: Range<usize>,
    pub(in super::super) literal: bool,
    pub(in super::super) component: Result<String, SelectorLimit>,
    // Nearest exact parent route; None is the owning top-level declaration.
    pub(in super::super) retrieval_parent: Option<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub(in super::super) enum SelectorLimit {
    Computed,
    UnsupportedLiteral,
    Empty,
    Slash,
    NumberedSuffix,
    Duplicate,
    MayRepeat,
    UnknownSibling,
    Parent,
}

impl SelectorLimit {
    pub(in super::super) fn description(&self) -> &'static str {
        match self {
            Self::Computed => "computed_name",
            Self::UnsupportedLiteral => "unsupported_literal",
            Self::Empty => "empty_name",
            Self::Slash => "slash_in_name",
            Self::NumberedSuffix => "numbered_suffix",
            Self::Duplicate => "duplicate_name",
            Self::MayRepeat => "may_repeat",
            Self::UnknownSibling => "unresolved_sibling",
            Self::Parent => "unresolved_parent",
        }
    }
}

type Parent = Option<usize>;

pub(super) fn collect(
    body: Node<'_>,
    receiver: Node<'_>,
    source: &str,
    scopes: &ScopeFacts<'_>,
    testing_t: impl Fn(Node<'_>) -> bool,
    cancelled: &impl Fn() -> bool,
) -> Result<Option<Tree>, Limit> {
    let mut rows: Vec<Registration> = Vec::new();
    let mut bindings = BTreeMap::from([(receiver.start_byte(), (None, 0))]);
    let mut opaque = BTreeSet::new();
    let mut uncertain_names = BTreeSet::new();
    let mut names = BTreeMap::new();
    // Independently track repeated evaluation and unowned closures. A call
    // on a captured outer parameter has the outer registration as its parent.
    let mut pending = vec![(body, false, false)];
    while let Some((node, repeated, unowned)) = pending.pop() {
        if cancelled() {
            return Err(Limit::Cancelled);
        }
        let repeated = repeated
            || matches!(
                node.kind(),
                "for_statement" | "go_statement" | "defer_statement" | "goto_statement"
            );
        let unowned = unowned || node.kind() == "func_literal";
        if node.kind() == "goto_statement" {
            // A backward branch may repeat an otherwise straight-line call.
            opaque.extend(bindings.values().map(|(parent, _)| *parent));
        }
        if node.kind() == "identifier"
            && let Some((parent, _, _)) = receiver_binding(node, scopes, &bindings)
        {
            if possibly_rebound(node) {
                return Ok(Some(Tree::Limited(TreeLimit::ReceiverMayChange)));
            }
            if may_register_elsewhere(node, source, unowned) {
                opaque.insert(parent);
            }
        }
        if !unowned
            && node.kind() == "call_expression"
            && let Some((receiver, callback_args)) = direct_run(node, source)
            && let Some((parent, depth, declaration)) =
                receiver_binding(receiver, scopes, &bindings)
        {
            let Some((name, callback, parameters, child_body)) =
                callback(callback_args, &testing_t)
            else {
                opaque.insert(parent);
                extend(&mut pending, node, repeated, unowned);
                continue;
            };
            if rows.len() == MAX_SUBJECTS {
                return Ok(Some(Tree::Limited(TreeLimit::Subjects)));
            }
            if depth == MAX_DEPTH {
                return Ok(Some(Tree::Limited(TreeLimit::Depth)));
            }
            let literal = matches!(
                name.kind(),
                "raw_string_literal" | "interpreted_string_literal"
            );
            let component = if literal {
                spelling::component(&source[name.byte_range()])
            } else {
                Err(SelectorLimit::Computed)
            };
            match &component {
                Ok(text) => *names.entry((parent, text.clone())).or_insert(0usize) += 1,
                Err(
                    SelectorLimit::Computed
                    | SelectorLimit::UnsupportedLiteral
                    | SelectorLimit::Slash,
                ) => {
                    uncertain_names.insert(parent);
                }
                _ => {}
            }
            let index = rows.len();
            rows.push(Registration {
                parent,
                call: node.byte_range(),
                receiver: declaration,
                callback: callback.byte_range(),
                name: name.byte_range(),
                literal,
                component: component.and_then(|text| {
                    if repeated {
                        Err(SelectorLimit::MayRepeat)
                    } else {
                        Ok(text)
                    }
                }),
                retrieval_parent: parent,
            });
            if let Some(param) = parameter_name(parameters) {
                bindings.insert(param.start_byte(), (Some(index), depth + 1));
            }
            pending.push((child_body, repeated, false));
            pending.push((name, repeated, false));
            continue;
        }
        extend(&mut pending, node, repeated, unowned);
    }
    if rows.is_empty() && opaque.is_empty() {
        return Ok(None);
    }
    uncertain_names.extend(opaque.iter().copied());
    reconcile_siblings(&mut rows, &names, &uncertain_names);
    Ok(Some(Tree::Registered { rows, opaque }))
}

fn reconcile_siblings(
    rows: &mut [Registration],
    names: &BTreeMap<(Parent, String), usize>,
    opaque: &BTreeSet<Parent>,
) {
    for i in 0..rows.len() {
        let parent = rows[i].parent;
        if let Some(parent) = parent
            && rows[parent].component.is_err()
        {
            rows[i].retrieval_parent = rows[parent].retrieval_parent;
            if rows[i].component.is_ok() {
                rows[i].component = Err(SelectorLimit::Parent);
            }
        } else if let Ok(name) = &rows[i].component {
            if names
                .get(&(parent, name.clone()))
                .is_some_and(|count| *count > 1)
            {
                rows[i].component = Err(SelectorLimit::Duplicate);
            } else if opaque.contains(&parent) {
                rows[i].component = Err(SelectorLimit::UnknownSibling);
            }
        }
    }
}

fn receiver_binding(
    node: Node<'_>,
    scopes: &ScopeFacts<'_>,
    bindings: &BTreeMap<usize, (Parent, usize)>,
) -> Option<(Parent, usize, Range<usize>)> {
    let Owner::Declared(binding) = scopes.owner_at(node.byte_range(), |_| Enclosing::Absent) else {
        return None;
    };
    let &(parent, depth) = bindings.get(&binding.declaration.start)?;
    (binding.kind == Kind::Parameter).then(|| (parent, depth, binding.declaration.clone()))
}

fn may_register_elsewhere(node: Node<'_>, source: &str, unowned: bool) -> bool {
    // Passing the receiver to an opaque helper, taking its Run method value
    // or capturing it in an unowned closure can reserve a runtime sibling name.
    let Some(s) = node.parent().filter(|s| {
        s.kind() == "selector_expression" && s.child_by_field_name("operand") == Some(node)
    }) else {
        return true;
    };
    s.child_by_field_name("field")
        .is_some_and(|f| &source[f.byte_range()] == "Run")
        && (unowned
            || !s.parent().is_some_and(|p| {
                p.kind() == "call_expression" && p.child_by_field_name("function") == Some(s)
            }))
}

fn direct_run<'a>(node: Node<'a>, source: &str) -> Option<(Node<'a>, Node<'a>)> {
    let function = node.child_by_field_name("function")?;
    let field = function.child_by_field_name("field")?;
    let operand = function.child_by_field_name("operand")?;
    (function.kind() == "selector_expression"
        && operand.kind() == "identifier"
        && &source[field.byte_range()] == "Run")
        .then_some((operand, node.child_by_field_name("arguments")?))
}

fn callback<'a>(
    args: Node<'a>,
    testing_t: &impl Fn(Node<'_>) -> bool,
) -> Option<(Node<'a>, Node<'a>, Node<'a>, Node<'a>)> {
    let mut args = meaningful_children(args);
    let name = args.next()?;
    let callback = args.next()?;
    if args.next().is_some()
        || callback.has_error()
        || callback.kind() != "func_literal"
        || callback.child_by_field_name("result").is_some_and(|r| {
            r.kind() != "parameter_list" || meaningful_children(r).next().is_some()
        })
    {
        return None;
    }
    let params = callback.child_by_field_name("parameters")?;
    let ty = pointee(params)?;
    (ty.kind() == "qualified_type" && testing_t(ty)).then_some((
        name,
        callback,
        params,
        callback.child_by_field_name("body")?,
    ))
}

fn extend<'a>(
    pending: &mut Vec<(Node<'a>, bool, bool)>,
    node: Node<'a>,
    repeated: bool,
    unowned: bool,
) {
    let start = pending.len();
    pending.extend(
        node.named_children(&mut node.walk())
            .map(|n| (n, repeated, unowned)),
    );
    pending[start..].reverse();
}

fn possibly_rebound(mut node: Node<'_>) -> bool {
    while let Some(p) = node.parent() {
        match p.kind() {
            "expression_list" | "parenthesized_expression" => {
                node = p;
            }
            "unary_expression" => match p.child_by_field_name("operator").map(|op| op.kind()) {
                Some("&") => return true,
                Some("*") => node = p,
                _ => return false,
            },
            "assignment_statement"
            | "short_var_declaration"
            | "range_clause"
            | "receive_statement" => return p.child_by_field_name("left") == Some(node),
            _ => return false,
        }
    }
    false
}
