//! Whether a changed line belongs to a function nested inside the owner, and
//! whether a tested call is shown to run it (#20152).
//!
//! `return a;` inside `s.split(',').filter(Boolean).map(() => { ... })` is the
//! callback's return, not the owner's: nothing makes it run on every call, and
//! on `pick('', '')` it never runs at all. Readers that look for "the body" at
//! the first `{` take the callback's brace for the owner's, so every rule that
//! credits a return as running unconditionally asks this module instead.
//!
//! The evaluator here is deliberately small. It follows a call chain from a
//! parameter or a literal through `.split("..")`, `.filter(..)`, `.map(..)`
//! and order-only methods, on the literal arguments of a tested call. Anything
//! else is unknown, which is neither "runs" nor "never runs".

use std::path::Path;

use oxc_ast::ast::{
    Argument, ArrayExpressionElement, ArrowFunctionExpression, BindingIdentifier, CallExpression,
    Expression, FormalParameters, Function, FunctionBody, IdentifierReference, ReturnStatement,
    Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use super::parse::parse_on_worker;
use super::source_type_for;

/// Owner text is a declaration, a class member or an object-literal member.
const WRAPPERS: [(&str, &str); 3] = [("", ""), ("class __ripr_owner__ { ", " }"), ("({ ", " })")];

/// Array methods that call their first argument once per element.
const PER_ELEMENT: &[&str] = &[
    "map",
    "flatMap",
    "forEach",
    "filter",
    "some",
    "every",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
];

/// The function nested in the owner that holds the changed line. Nesting
/// deeper than one level is read at the outermost nested function: if that one
/// never runs, nothing inside it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NestedCallback {
    /// The array method the function is handed to; `None` for any other use.
    method: Option<String>,
    /// The receiver of that method, when the reader can follow it.
    chain: Option<Chain>,
    /// `reduce` was given an initial value.
    has_initial: bool,
    /// The method call is the owner's whole returned expression.
    whole_return: bool,
    /// The function is invoked where it is written, as the owner's whole
    /// returned expression (`return (() => ..)()`).
    invoked_in_place: bool,
    /// The function is synchronous, declares no parameter named like one of
    /// the owner's, and returns before doing anything else.
    plain: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Chain {
    root: Root,
    steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Root {
    /// The owner parameter at this argument position, bound and read once.
    Parameter(usize, String),
    Literal(Value),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Split(String),
    /// `.filter(Boolean)`.
    Truthy,
    /// `.filter(anything else)` or `.flatMap(..)`: keeps an empty array empty.
    Narrow,
    Map,
    /// `.sort`, `.toSorted`, `.reverse`, `.toReversed`, `.slice()`.
    Reorder,
}

/// A string, or an array as the truthiness of each element where known.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Text(String),
    Items(Vec<Option<bool>>),
}

impl NestedCallback {
    /// Whether a call with these written arguments runs the function:
    /// `Some(false)` only when its receiver is shown too short.
    pub(crate) fn runs(&self, file: &Path, arguments: &[String]) -> Option<bool> {
        if self.invoked_in_place {
            return Some(true);
        }
        let method = self.method.as_deref()?;
        let chain = self.chain.as_ref()?;
        let mut value = match &chain.root {
            Root::Literal(value) => value.clone(),
            Root::Parameter(position, _) => literal_argument(file, arguments.get(*position)?)?,
        };
        for step in &chain.steps {
            value = step.apply(value)?;
        }
        let Value::Items(items) = value else {
            return None;
        };
        let needed = match method {
            "sort" | "toSorted" => 2,
            "reduce" | "reduceRight" if !self.has_initial => 2,
            _ => 1,
        };
        Some(items.len() >= needed)
    }

    /// Whether a call with these arguments is shown to run the function and
    /// hand what it returns to the owner's result, so an exact assertion on
    /// that call can observe the returned expression.
    pub(crate) fn returns_to_owner(&self, file: &Path, arguments: &[String]) -> bool {
        let reaches_result = self.invoked_in_place
            || (self.whole_return
                && matches!(
                    self.method.as_deref(),
                    Some("map" | "flatMap" | "reduce" | "reduceRight")
                ));
        reaches_result && self.plain && self.runs(file, arguments) == Some(true)
    }

    /// Whether the owner returns `.map(<function>)` itself, so an empty result
    /// means the function never ran.
    pub(crate) fn empty_result_means_unrun(&self) -> bool {
        self.whole_return && self.method.as_deref() == Some("map")
    }
}

impl Step {
    fn apply(&self, value: Value) -> Option<Value> {
        match (self, value) {
            (Step::Split(separator), Value::Text(text)) => {
                let items = if separator.is_empty() {
                    text.chars().map(|_| Some(true)).collect()
                } else {
                    text.split(separator.as_str())
                        .map(|piece| Some(!piece.is_empty()))
                        .collect()
                };
                Some(Value::Items(items))
            }
            (Step::Split(_), Value::Items(_)) | (_, Value::Text(_)) => None,
            (Step::Truthy, Value::Items(items)) => {
                let kept: Option<Vec<bool>> = items.into_iter().collect();
                Some(Value::Items(
                    kept?
                        .into_iter()
                        .filter(|truthy| *truthy)
                        .map(Some)
                        .collect(),
                ))
            }
            (Step::Narrow, Value::Items(items)) => items.is_empty().then_some(Value::Items(items)),
            (Step::Map, Value::Items(items)) => Some(Value::Items(vec![None; items.len()])),
            (Step::Reorder, Value::Items(items)) => Some(Value::Items(items)),
        }
    }
}

/// The value of a string or array literal expression.
fn literal_value(expression: &Expression<'_>) -> Option<Value> {
    match expression.without_parentheses() {
        Expression::StringLiteral(text) => Some(Value::Text(text.value.to_string())),
        Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
            let quasi = template.quasis.first()?;
            Some(Value::Text(quasi.value.cooked.as_ref()?.to_string()))
        }
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .map(element_truthiness)
            .collect::<Option<Vec<_>>>()
            .map(Value::Items),
        _ => None,
    }
}

/// One array element: its truthiness when written as a primitive literal.
/// A spread or a hole refuses, because either changes how many calls run.
fn element_truthiness(element: &ArrayExpressionElement<'_>) -> Option<Option<bool>> {
    match element {
        ArrayExpressionElement::SpreadElement(_) | ArrayExpressionElement::Elision(_) => None,
        ArrayExpressionElement::StringLiteral(text) => Some(Some(!text.value.is_empty())),
        ArrayExpressionElement::NumericLiteral(number) => Some(Some(number.value != 0.0)),
        ArrayExpressionElement::BooleanLiteral(flag) => Some(Some(flag.value)),
        ArrayExpressionElement::NullLiteral(_) => Some(Some(false)),
        _ => Some(None),
    }
}

fn literal_argument(file: &Path, argument: &str) -> Option<Value> {
    let wrapped = format!("({argument});");
    parse_on_worker(file, &wrapped, |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        match parsed.program.body.first()? {
            Statement::ExpressionStatement(statement) => literal_value(&statement.expression),
            _ => None,
        }
    })
    .ok()
    .flatten()
}

/// `Some` when the 0-based `changed` line of the owner's source starts inside
/// a function nested in the owner and ends inside that function's body.
/// `None` for the owner's own lines and for source this reader cannot parse.
pub(crate) fn changed_line_callback(
    file: &Path,
    owner_source: &str,
    changed: usize,
    params: &[String],
) -> Option<NestedCallback> {
    let line_start: usize = owner_source
        .split_inclusive('\n')
        .take(changed)
        .map(str::len)
        .sum();
    let line = owner_source.get(line_start..)?.lines().next()?;
    let first = line_start + line.len() - line.trim_start().len();
    let significant = line.trim_end().trim_end_matches([',', ';']).trim_end();
    let last = line_start + significant.len().checked_sub(1)?;
    if last < first {
        return None;
    }
    for (prefix, suffix) in WRAPPERS {
        let wrapped = format!("{prefix}{owner_source}{suffix}");
        let first = u32::try_from(first + prefix.len()).ok()?;
        let last = u32::try_from(last + prefix.len()).ok()?;
        let params = params.to_vec();
        let found = parse_on_worker(file, &wrapped, move |file, text, allocator| {
            let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut functions = Functions::default();
            functions.visit_program(&parsed.program);
            Some(read(
                &parsed.program,
                &functions.spans,
                first,
                last,
                &params,
            ))
        });
        if let Ok(Some(found)) = found {
            return found;
        }
    }
    None
}

#[derive(Default)]
struct Functions {
    /// `(function span, body span)` in source order.
    spans: Vec<(oxc_span::Span, oxc_span::Span)>,
}

impl<'a> Visit<'a> for Functions {
    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.spans.push((arrow.span, arrow.body.span));
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_function(&mut self, func: &Function<'a>, flags: ScopeFlags) {
        if let Some(body) = &func.body {
            self.spans.push((func.span, body.span));
        }
        walk::walk_function(self, func, flags);
    }
}

fn read(
    program: &oxc_ast::ast::Program<'_>,
    functions: &[(oxc_span::Span, oxc_span::Span)],
    first: u32,
    last: u32,
    params: &[String],
) -> Option<NestedCallback> {
    // The first function in source order is the owner itself.
    let (owner, _) = *functions.first()?;
    let (nested, _) = *functions.iter().skip(1).find(|(span, body)| {
        owner.start <= span.start
            && span.end <= owner.end
            && span.start <= first
            && first < span.end
            && body.start <= last
            && last < body.end
    })?;
    let mut reader = Reader {
        owner,
        nested,
        params,
        returned: Vec::new(),
        found: NestedCallback {
            method: None,
            chain: None,
            has_initial: false,
            whole_return: false,
            invoked_in_place: false,
            plain: false,
        },
        references: Vec::new(),
        bindings: Vec::new(),
        positions: Vec::new(),
    };
    reader.visit_program(program);
    let mut found = reader.found;
    // A parameter receiver must be read only there, or an earlier statement
    // could push into it; and bound only as the parameter, or the receiver is
    // another value of that name.
    if let Some(Chain {
        root: Root::Parameter(_, name),
        ..
    }) = &found.chain
    {
        let outside = |names: &[(String, u32)]| {
            names
                .iter()
                .filter(|(other, _)| other == name)
                .filter(|(_, at)| !(nested.start <= *at && *at < nested.end))
                .count()
        };
        if outside(&reader.references) != 1 || outside(&reader.bindings) != 1 {
            found.chain = None;
        }
    }
    Some(found)
}

struct Reader<'p> {
    owner: oxc_span::Span,
    nested: oxc_span::Span,
    params: &'p [String],
    /// Spans of the owner's whole returned expressions, one per `return` of
    /// its own body, or its expression body.
    returned: Vec<oxc_span::Span>,
    found: NestedCallback,
    references: Vec<(String, u32)>,
    bindings: Vec<(String, u32)>,
    /// The owner's parameter names by argument position; `None` for a
    /// destructured or rest position.
    positions: Vec<Option<String>>,
}

impl Reader<'_> {
    fn is_whole_return(&self, span: oxc_span::Span) -> bool {
        matches!(self.returned.as_slice(), [only] if *only == span)
    }

    fn owner_body(&mut self, body: &FunctionBody<'_>, expression: bool) {
        match body.statements.as_slice() {
            [Statement::ExpressionStatement(statement)] if expression => {
                self.returned.push(without_wrappers(&statement.expression));
            }
            // A single top-level `return`: every call takes it.
            [Statement::ReturnStatement(statement)] => self.returned_by(statement),
            _ => {}
        }
    }

    fn returned_by(&mut self, statement: &ReturnStatement<'_>) {
        if let Some(argument) = &statement.argument {
            self.returned.push(without_wrappers(argument));
        }
    }

    fn owner_parameters(&mut self, params: &FormalParameters<'_>) {
        self.positions = params
            .items
            .iter()
            .map(|param| {
                param
                    .pattern
                    .get_binding_identifier()
                    .map(|id| id.name.to_string())
            })
            .collect();
    }

    fn read_nested(&mut self, params: &FormalParameters<'_>, body: &FunctionBody<'_>, sync: bool) {
        let shadows = params.items.iter().any(|param| {
            param
                .pattern
                .get_binding_identifiers()
                .iter()
                .any(|id| self.params.iter().any(|name| id.name == name.as_str()))
        }) || params.rest.is_some();
        let returns_first = matches!(body.statements.first(), Some(Statement::ReturnStatement(_)))
            || matches!(
                body.statements.as_slice(),
                [Statement::ExpressionStatement(_)]
            );
        self.found.plain = sync && !shadows && returns_first;
    }
}

fn without_wrappers(expression: &Expression<'_>) -> oxc_span::Span {
    expression.without_parentheses().span()
}

fn chain_of(expression: &Expression<'_>, params: &[Option<String>]) -> Option<Chain> {
    let expression = expression.without_parentheses();
    if let Some(value) = literal_value(expression) {
        return Some(Chain {
            root: Root::Literal(value),
            steps: Vec::new(),
        });
    }
    match expression {
        Expression::Identifier(id) => {
            let position = params
                .iter()
                .position(|name| name.as_deref() == Some(id.name.as_str()))?;
            Some(Chain {
                root: Root::Parameter(position, id.name.to_string()),
                steps: Vec::new(),
            })
        }
        Expression::CallExpression(call) => {
            let Expression::StaticMemberExpression(member) = call.callee.without_parentheses()
            else {
                return None;
            };
            let argument = call.arguments.first().and_then(Argument::as_expression);
            let step = match member.property.name.as_str() {
                "split" if call.arguments.len() == 1 => match argument? {
                    Expression::StringLiteral(text) => Step::Split(text.value.to_string()),
                    _ => return None,
                },
                "filter" => match argument? {
                    Expression::Identifier(id) if id.name == "Boolean" => Step::Truthy,
                    _ => Step::Narrow,
                },
                "flatMap" => Step::Narrow,
                "map" => Step::Map,
                "sort" | "toSorted" | "reverse" | "toReversed" => Step::Reorder,
                "slice" if call.arguments.is_empty() => Step::Reorder,
                _ => return None,
            };
            let mut chain = chain_of(&member.object, params)?;
            chain.steps.push(step);
            Some(chain)
        }
        _ => None,
    }
}

impl<'a> Visit<'a> for Reader<'_> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.references.push((id.name.to_string(), id.span.start));
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bindings.push((id.name.to_string(), id.span.start));
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if arrow.span == self.owner {
            self.owner_parameters(&arrow.params);
        }
        if arrow.span == self.owner && !arrow.r#async {
            self.owner_body(&arrow.body, arrow.expression);
        }
        if arrow.span == self.nested {
            self.read_nested(&arrow.params, &arrow.body, !arrow.r#async);
        }
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_function(&mut self, func: &Function<'a>, flags: ScopeFlags) {
        if func.span == self.owner {
            self.owner_parameters(&func.params);
        }
        if let Some(body) = &func.body {
            if func.span == self.owner && !func.r#async && !func.generator {
                self.owner_body(body, false);
            }
            if func.span == self.nested {
                self.read_nested(&func.params, body, !func.r#async && !func.generator);
            }
        }
        walk::walk_function(self, func, flags);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let is_nested =
            |expression: &Expression<'_>| expression.without_parentheses().span() == self.nested;
        if is_nested(&call.callee) && self.is_whole_return(call.span) {
            self.found.invoked_in_place = true;
        }
        if let Some(callback) = call.arguments.first().and_then(Argument::as_expression)
            && is_nested(callback)
            && let Expression::StaticMemberExpression(member) = call.callee.without_parentheses()
        {
            let method = member.property.name.as_str();
            if PER_ELEMENT.contains(&method)
                || matches!(method, "reduce" | "reduceRight" | "sort" | "toSorted")
            {
                self.found.method = Some(method.to_string());
                self.found.chain = chain_of(&member.object, &self.positions);
                self.found.has_initial = call.arguments.len() > 1;
                self.found.whole_return = self.is_whole_return(call.span);
            }
        }
        walk::walk_call_expression(self, call);
    }
}
