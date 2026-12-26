//! A one-line edit inside an expression Python never evaluates for the
//! inputs the strong related tests pass (#17965).
//!
//! Two expression shapes hide an edit from a happy-path test:
//!
//! - a fallback the input never needs: `d.pop(key, 3)`, `d.setdefault(key, 3)`
//!   and `d.get(key, 3)` with the key present, `next(iter(xs), 3)`,
//!   `max(xs, default=3)` and `min(xs, default=3)` with a non-empty `xs`;
//! - the element of a comprehension or generator that yields none:
//!   `[x * 3 for x in xs]` over an empty `xs`, or
//!   `[x * 3 for x in xs if x > 3]` when the filter rejects every element.
//!
//! The value of the enclosing expression is then the same before and after
//! the edit, so a strong exact-value assertion passes on both.
//!
//! The rule reads `return <expr>` and `<name> = <expr>` lines whose text is
//! the same outside that one expression. It only withholds, and only when
//! every strong related call spells the collection as a display (or a string)
//! at the call, the changed line is the first to mention it, and nothing else
//! on the line mentions it. A fallback must be a scalar literal on both
//! sides, because Python evaluates a call's arguments even when the callee
//! ignores them. Anything else leaves the verdict to the other rules. The
//! caller also checks that every path to the owner is a direct call.

use super::PythonOwner;
use super::arm_activation::builtin_names_intact;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{
    PARAMETRIZE_ROW_MARKER, PythonOwnerCallValues, literal_value, literals_equal,
    strong_owner_call_values,
};
use super::call_variant::{PythonCallVariantEvidence, key_present, spellings};
use super::constant_arithmetic::{literal, run, statement_expression};
use super::discriminators::python_string_literal_value;
use super::related_tests::PythonRelatedCandidate;
use super::source_utils::text_for_range;
use super::term_activation::code_mention_count;
use crate::domain::OwnerKind;
use rustpython_parser::Tok;
use rustpython_parser::ast::{self, Constant, Expr, Ranged};

/// What decides whether Python evaluates the edited part.
#[derive(Clone, Debug)]
enum Guard {
    /// The fallback of `<param>.get|pop|setdefault(<key>, <fallback>)`.
    MissingKey { param: String, key: String },
    /// The default of `next(..)`, `max(..)` or `min(..)`: used only when the
    /// source yields nothing.
    Exhausted(Source),
    /// A comprehension or generator element: evaluated only for an element
    /// the source yields.
    Element(Source),
}

/// The iterable an expression draws from.
#[derive(Clone, Debug)]
struct Source {
    param: String,
    /// The elements are the parameter's own (`sorted(xs)`), not pairs or
    /// dict values, so a filter can be read on them.
    own_elements: bool,
    /// The loop variable and filters of a comprehension over the parameter.
    filter: Option<Filter>,
    /// Builtins the reading takes at their usual meaning.
    builtins: Vec<&'static str>,
}

#[derive(Clone, Debug)]
struct Filter {
    /// The loop variable, when it is one plain name.
    target: Option<String>,
    conditions: Vec<Expr>,
    text: String,
}

/// One expression of a line whose edited part Python may skip.
struct Site<'a> {
    /// The text the edit may change; the rest of the line must not differ.
    edited: std::ops::Range<usize>,
    /// The expression as shown in the finding.
    shown: std::ops::Range<usize>,
    guard: Guard,
    /// The comprehension itself, for a [`Guard::Element`] site.
    comprehension: Option<Comprehension<'a>>,
}

#[derive(Clone, Copy)]
struct Comprehension<'a> {
    kind: std::mem::Discriminant<Expr>,
    elements: [Option<&'a Expr>; 2],
    generators: &'a [ast::Comprehension],
}

/// Evidence that no strong related call evaluates the edited part of the
/// line, or None when one may or the line is not a shape the rule reads.
pub(super) fn python_unevaluated_expression_evidence(
    old_line: &str,
    new_line: &str,
    line: usize,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonCallVariantEvidence> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) || owner.term_facts.calls_own_name()
    {
        return None;
    }
    // A line that also changes its block changes which code runs around it.
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old_line.get(..indent(old_line)) != new_line.get(..indent(new_line)) {
        return None;
    }
    let (old_text, new_text) = (old_line.trim(), new_line.trim());
    // A walrus, `yield` or `await` changes how the owner compiles even where
    // it never runs.
    for text in [old_text, new_text] {
        if spellings(text)?.iter().any(|(tok, _)| {
            matches!(
                tok,
                Tok::ColonEqual | Tok::Yield | Tok::Await | Tok::Async | Tok::Semi
            )
        }) {
            return None;
        }
    }
    let (_, old_expr, _) = statement_expression(old_text)?;
    let (_, new_expr, _) = statement_expression(new_text)?;
    let (mut old_sites, mut new_sites) = (Vec::new(), Vec::new());
    sites(&old_expr, old_text, &mut old_sites);
    sites(&new_expr, new_text, &mut new_sites);
    let (old_site, new_site) = new_sites.iter().find_map(|new_site| {
        old_sites
            .iter()
            .find(|old_site| only_edit(old_site, old_text, new_site, new_text))
            .map(|old_site| (old_site, new_site))
    })?;
    let (param, builtins) = match &new_site.guard {
        Guard::MissingKey { param, .. } => (param, [].as_slice()),
        Guard::Exhausted(source) | Guard::Element(source) => {
            (&source.param, source.builtins.as_slice())
        }
    };
    let holds_argument = |name: &str| owner.term_facts.first_mention_line(name) == Some(line);
    if !owner
        .parameters
        .iter()
        .any(|parameter| &parameter.name == param)
        || !holds_argument(param)
        || evaluated_mentions(new_site, new_text, param) != 1
        || !(builtins.is_empty()
            || owner_source.is_some_and(|source| builtin_names_intact(owner, source, builtins)))
    {
        return None;
    }
    let rows = strong_owner_call_values(owner, related_candidates, focus)?;
    if rows.is_empty() {
        return None;
    }
    let scalar = |row: &PythonOwnerCallValues, name: &str| -> Option<String> {
        (owner.term_facts.is_stable_parameter(name) || holds_argument(name))
            .then(|| row.values.get(name).cloned())
            .flatten()
    };
    for row in &rows {
        // The test body may change a parametrized collection before the call.
        if row.text.contains(PARAMETRIZE_ROW_MARKER) {
            return None;
        }
        let skipped = match &new_site.guard {
            Guard::MissingKey { param, key } => {
                let key = if literal_value(key).is_some() {
                    key.clone()
                } else {
                    scalar(row, key)?
                };
                key_present(row.dict_keys.get(param)?, &key)?
            }
            Guard::Exhausted(source) => yields(source, row, &scalar)?,
            Guard::Element(source) => {
                let elements = elements_of(row, param)?;
                // An edited filter is read by the boundary rule; only an
                // empty source makes both versions skip it here.
                elements.is_empty()
                    || (old_site.same_generators(old_text, new_site, new_text)
                        && !yields(source, row, &scalar)?)
            }
        };
        if !skipped {
            return None;
        }
    }
    Some(PythonCallVariantEvidence {
        old_call: old_text.get(old_site.shown.clone())?.to_string(),
        new_call: new_text.get(new_site.shown.clone())?.to_string(),
        discriminator: discriminator(&new_site.guard),
    })
}

/// The input that makes Python evaluate the edited part.
fn discriminator(guard: &Guard) -> String {
    let filter = |source: &Source| {
        source
            .filter
            .as_ref()
            .filter(|filter| !filter.conditions.is_empty())
            .map(|filter| filter.text.clone())
    };
    match guard {
        Guard::MissingKey { param, key } if literal_value(key).is_some() => {
            format!("`{param}` without the key {key}")
        }
        Guard::MissingKey { param, key } => format!("a `{key}` that `{param}` does not hold"),
        Guard::Exhausted(source) => match filter(source) {
            Some(text) => format!("`{}` with no element that passes `{text}`", source.param),
            None => format!("an empty `{}`", source.param),
        },
        Guard::Element(source) => match filter(source) {
            Some(text) => format!("`{}` holding an element that passes `{text}`", source.param),
            None => format!("`{}` holding at least one element", source.param),
        },
    }
}

impl Site<'_> {
    /// Whether two comprehension sites loop and filter alike.
    fn same_generators(&self, text: &str, other: &Site<'_>, other_text: &str) -> bool {
        let (Some(left), Some(right)) = (self.comprehension, other.comprehension) else {
            return false;
        };
        left.generators.len() == right.generators.len()
            && left.generators.iter().zip(right.generators).all(|(a, b)| {
                same_code(&a.target, text, &b.target, other_text)
                    && same_code(&a.iter, text, &b.iter, other_text)
                    && a.ifs.len() == b.ifs.len()
                    && a.ifs
                        .iter()
                        .zip(&b.ifs)
                        .all(|(a, b)| same_code(a, text, b, other_text))
            })
    }
}

/// Whether the lines are the same outside the two sites' edited parts, and
/// those parts are read by the same guard on both sides.
fn only_edit(old: &Site<'_>, old_text: &str, new: &Site<'_>, new_text: &str) -> bool {
    if old_text.get(..old.edited.start) != new_text.get(..new.edited.start)
        || old_text.get(old.edited.end..) != new_text.get(new.edited.end..)
    {
        return false;
    }
    match (old.comprehension, new.comprehension) {
        (None, None) => {
            // Equal text outside the fallback makes the guard the same. Two
            // spellings of one value are not a change an input could reveal.
            let (Some(old), Some(new)) = (
                old_text.get(old.edited.clone()),
                new_text.get(new.edited.clone()),
            ) else {
                return false;
            };
            fallbacks_differ(old, new)
        }
        (Some(old_shape), Some(new_shape)) => {
            let (Some(old_first), Some(new_first)) =
                (old_shape.generators.first(), new_shape.generators.first())
            else {
                return false;
            };
            let same_elements = old_shape
                .elements
                .iter()
                .zip(&new_shape.elements)
                .all(|(a, b)| match (a, b) {
                    (Some(a), Some(b)) => same_code(a, old_text, b, new_text),
                    (None, None) => true,
                    _ => false,
                });
            old_shape.kind == new_shape.kind
                && same_code(&old_first.iter, old_text, &new_first.iter, new_text)
                // A filter edit has its own rule (`boundary.rs`), which names
                // the element at the changed bound.
                && !same_elements
        }
        _ => false,
    }
}

/// Whether two scalar literals are different values. A string, `None` and a
/// number never equal one another; two numbers must be read as unequal.
fn fallbacks_differ(old: &str, new: &str) -> bool {
    let read = |text: &str| literal_value(text).unwrap_or_else(|| text.to_string());
    let kind = |text: &str| {
        if text == "None" {
            0
        } else if text.ends_with(['"', '\'']) {
            1
        } else {
            2
        }
    };
    kind(old) != kind(new) || literals_equal(&read(old), &read(new)) == Some(false)
}

fn same_code(left: &Expr, left_text: &str, right: &Expr, right_text: &str) -> bool {
    let tokens = |expr: &Expr, text: &str| spellings(&text_for_range(text, expr.range()));
    match (tokens(left, left_text), tokens(right, right_text)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// How often the line mentions `param` where Python evaluates it, reading a
/// comprehension's element, filters and inner loops as skipped.
fn evaluated_mentions(site: &Site<'_>, text: &str, param: &str) -> usize {
    let whole = code_mention_count(text, param);
    let Some(first) = site
        .comprehension
        .and_then(|shape| shape.generators.first())
    else {
        return whole;
    };
    let inside = |range: std::ops::Range<usize>| {
        text.get(range)
            .map_or(0, |part| code_mention_count(part, param))
    };
    whole - inside(site.edited.clone()).min(whole) + inside(byte_range(&first.iter))
}

fn byte_range(node: &impl Ranged) -> std::ops::Range<usize> {
    usize::from(node.start())..usize::from(node.end())
}

/// The literals one call passes for `param`: a display's elements, a dict's
/// keys or a string's characters. None when the call does not spell them.
fn elements_of(row: &PythonOwnerCallValues, param: &str) -> Option<Vec<String>> {
    if let Some(elements) = row.elements.get(param) {
        return Some(elements.clone());
    }
    if let Some(keys) = row.dict_keys.get(param) {
        return Some(keys.clone());
    }
    let value = row.values.get(param)?;
    if !value.starts_with(['"', '\'']) {
        return None;
    }
    let text = python_string_literal_value(value)?;
    text.chars()
        .map(|ch| {
            (matches!(ch, ' '..='~') && !matches!(ch, '\\' | '"')).then(|| format!("\"{ch}\""))
        })
        .collect()
}

/// Whether the source yields an element for this call. None when an element
/// or a filter cannot be read.
fn yields(
    source: &Source,
    row: &PythonOwnerCallValues,
    scalar: &dyn Fn(&PythonOwnerCallValues, &str) -> Option<String>,
) -> Option<bool> {
    let elements = elements_of(row, &source.param)?;
    let conditions = source
        .filter
        .as_ref()
        .filter(|filter| !filter.conditions.is_empty());
    let Some(filter) = conditions else {
        return Some(!elements.is_empty());
    };
    if elements.is_empty() {
        return Some(false);
    }
    let target = filter.target.as_ref().filter(|_| source.own_elements)?;
    let mut names = Vec::new();
    for condition in &filter.conditions {
        readable_names(condition, &mut names)?;
    }
    let mut outer = Vec::new();
    for name in names.iter().filter(|name| *name != target) {
        outer.push((name.clone(), literal(&scalar(row, name)?)?));
    }
    let mut unread = false;
    for element in &elements {
        let mut bindings = outer.clone();
        bindings.push((target.clone(), literal(element)?));
        let verdicts: Vec<Option<bool>> = filter
            .conditions
            .iter()
            .map(|condition| run(condition, &bindings).map(|value| value.truthy()))
            .collect();
        if verdicts.iter().all(|verdict| *verdict == Some(true)) {
            return Some(true);
        }
        unread |= !verdicts.contains(&Some(false));
    }
    (!unread).then_some(false)
}

/// The names a filter reads, when it holds only literals, names, comparisons
/// and operators; a call or an attribute may do anything.
fn readable_names(expr: &Expr, names: &mut Vec<String>) -> Option<()> {
    match expr {
        Expr::Constant(_) => Some(()),
        Expr::Name(name) => {
            names.push(name.id.to_string());
            Some(())
        }
        Expr::UnaryOp(unary) => readable_names(&unary.operand, names),
        Expr::BinOp(binary) => {
            readable_names(&binary.left, names)?;
            readable_names(&binary.right, names)
        }
        Expr::BoolOp(bool_op) => bool_op
            .values
            .iter()
            .try_for_each(|value| readable_names(value, names)),
        Expr::Compare(compare) => {
            readable_names(&compare.left, names)?;
            compare
                .comparators
                .iter()
                .try_for_each(|value| readable_names(value, names))
        }
        _ => None,
    }
}

/// The sites of an expression, outermost first. A lambda body and a
/// comprehension's inside have their own scope and are not read.
fn sites<'a>(expr: &'a Expr, text: &str, found: &mut Vec<Site<'a>>) {
    let mut each = |children: &mut dyn Iterator<Item = &'a Expr>| {
        for child in children {
            sites(child, text, found);
        }
    };
    match expr {
        Expr::Call(call) => {
            each(
                &mut std::iter::once(call.func.as_ref())
                    .chain(&call.args)
                    .chain(call.keywords.iter().map(|keyword| &keyword.value)),
            );
            if let Some((fallback, guard)) = fallback_call(call, text) {
                found.push(Site {
                    edited: byte_range(fallback),
                    shown: byte_range(expr),
                    guard,
                    comprehension: None,
                });
            }
        }
        Expr::ListComp(_) | Expr::SetComp(_) | Expr::DictComp(_) | Expr::GeneratorExp(_) => {
            if let Some((shape, source)) =
                comprehension(expr).and_then(|shape| Some((shape, loop_source(&shape, text)?)))
            {
                found.push(Site {
                    edited: byte_range(expr),
                    shown: byte_range(expr),
                    guard: Guard::Element(source),
                    comprehension: Some(shape),
                });
            }
        }
        Expr::BoolOp(node) => each(&mut node.values.iter()),
        Expr::BinOp(node) => each(&mut [node.left.as_ref(), node.right.as_ref()].into_iter()),
        Expr::UnaryOp(node) => each(&mut std::iter::once(node.operand.as_ref())),
        Expr::IfExp(node) => {
            each(&mut [node.test.as_ref(), node.body.as_ref(), node.orelse.as_ref()].into_iter())
        }
        Expr::Compare(node) => {
            each(&mut std::iter::once(node.left.as_ref()).chain(&node.comparators));
        }
        Expr::Attribute(node) => each(&mut std::iter::once(node.value.as_ref())),
        Expr::Subscript(node) => {
            each(&mut [node.value.as_ref(), node.slice.as_ref()].into_iter());
        }
        Expr::Starred(node) => each(&mut std::iter::once(node.value.as_ref())),
        Expr::Tuple(node) => each(&mut node.elts.iter()),
        Expr::List(node) => each(&mut node.elts.iter()),
        Expr::Set(node) => each(&mut node.elts.iter()),
        Expr::Dict(node) => each(&mut node.keys.iter().flatten().chain(&node.values)),
        _ => {}
    }
}

/// The scalar-literal fallback of a call that may ignore it, and what
/// decides whether it does.
fn fallback_call<'a>(call: &'a ast::ExprCall, text: &str) -> Option<(&'a Expr, Guard)> {
    if let Expr::Attribute(attribute) = call.func.as_ref() {
        let Expr::Name(receiver) = attribute.value.as_ref() else {
            return None;
        };
        let [key, fallback] = call.args.as_slice() else {
            return None;
        };
        if !call.keywords.is_empty()
            || !matches!(attribute.attr.as_str(), "get" | "pop" | "setdefault")
            || !is_scalar_literal(fallback)
        {
            return None;
        }
        let key = match key {
            Expr::Constant(constant)
                if matches!(constant.value, Constant::Str(_) | Constant::Int(_)) =>
            {
                text_for_range(text, constant.range())
            }
            Expr::Name(name) => name.id.to_string(),
            _ => return None,
        };
        return Some((
            fallback,
            Guard::MissingKey {
                param: receiver.id.to_string(),
                key,
            },
        ));
    }
    let Expr::Name(function) = call.func.as_ref() else {
        return None;
    };
    let (function, iterable, fallback) = match (function.id.as_str(), call.args.as_slice()) {
        ("next", [iterable, fallback]) if call.keywords.is_empty() => {
            // `next` takes an iterator; a list itself raises.
            if !matches!(iterable, Expr::Call(_) | Expr::GeneratorExp(_)) {
                return None;
            }
            ("next", iterable, fallback)
        }
        (name @ ("max" | "min"), [iterable]) => {
            let fallback = call.keywords.iter().find(|keyword| {
                keyword
                    .arg
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "default")
            })?;
            let name = if name == "max" { "max" } else { "min" };
            (name, iterable, &fallback.value)
        }
        _ => return None,
    };
    if !is_scalar_literal(fallback) {
        return None;
    }
    let mut source = match comprehension(iterable) {
        Some(shape) => {
            // An inner loop may yield nothing for an element that passes.
            if shape.generators.len() != 1 {
                return None;
            }
            loop_source(&shape, text)?
        }
        None => iterable_source(iterable)?,
    };
    source.builtins.push(function);
    Some((fallback, Guard::Exhausted(source)))
}

fn is_scalar_literal(expr: &Expr) -> bool {
    let operand = match expr {
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub) => {
            return matches!(
                unary.operand.as_ref(),
                Expr::Constant(constant)
                    if matches!(constant.value, Constant::Int(_) | Constant::Float(_))
            );
        }
        other => other,
    };
    matches!(
        operand,
        Expr::Constant(constant) if matches!(
            constant.value,
            Constant::Int(_)
                | Constant::Float(_)
                | Constant::Bool(_)
                | Constant::Str(_)
                | Constant::None
        )
    )
}

fn comprehension(expr: &Expr) -> Option<Comprehension<'_>> {
    let (elements, generators) = match expr {
        Expr::ListComp(node) => ([Some(node.elt.as_ref()), None], &node.generators),
        Expr::SetComp(node) => ([Some(node.elt.as_ref()), None], &node.generators),
        Expr::GeneratorExp(node) => ([Some(node.elt.as_ref()), None], &node.generators),
        Expr::DictComp(node) => (
            [Some(node.key.as_ref()), Some(node.value.as_ref())],
            &node.generators,
        ),
        _ => return None,
    };
    Some(Comprehension {
        kind: std::mem::discriminant(expr),
        elements,
        generators,
    })
}

/// The source of a comprehension's first loop, with that loop's filters.
fn loop_source(shape: &Comprehension<'_>, text: &str) -> Option<Source> {
    let first = shape.generators.first()?;
    let mut source = iterable_source(&first.iter)?;
    source.filter = Some(Filter {
        target: match &first.target {
            Expr::Name(name) => Some(name.id.to_string()),
            _ => None,
        },
        conditions: first.ifs.clone(),
        text: first
            .ifs
            .iter()
            .map(|condition| format!("if {}", text_for_range(text, condition.range())))
            .collect::<Vec<_>>()
            .join(" "),
    });
    Some(source)
}

/// A parameter, or a view of one that is empty exactly when it is:
/// `iter(xs)`, `sorted(xs)`, `reversed(xs)`, `enumerate(xs)`, `d.keys()`,
/// `d.values()`, `d.items()`.
fn iterable_source(expr: &Expr) -> Option<Source> {
    match expr {
        Expr::Name(name) => Some(Source {
            param: name.id.to_string(),
            own_elements: true,
            filter: None,
            builtins: Vec::new(),
        }),
        Expr::Call(call) if call.keywords.is_empty() => {
            match (call.func.as_ref(), &call.args[..]) {
                (Expr::Name(function), [argument]) => {
                    let builtin = ["iter", "sorted", "reversed", "enumerate"]
                        .into_iter()
                        .find(|name| *name == function.id.as_str())?;
                    let mut source = iterable_source(argument)?;
                    source.own_elements &= builtin != "enumerate";
                    source.builtins.push(builtin);
                    Some(source)
                }
                (Expr::Attribute(attribute), []) => {
                    let Expr::Name(receiver) = attribute.value.as_ref() else {
                        return None;
                    };
                    let view = attribute.attr.as_str();
                    matches!(view, "keys" | "values" | "items").then(|| Source {
                        param: receiver.id.to_string(),
                        own_elements: view == "keys",
                        filter: None,
                        builtins: Vec::new(),
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}
