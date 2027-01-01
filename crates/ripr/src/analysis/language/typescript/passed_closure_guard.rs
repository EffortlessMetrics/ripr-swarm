//! A changed line inside a closure the owner only hands on (#18457).
//!
//! `const add = (x) => { sum = sum + x }; each(xs, add)` or
//! `matchPattern(pattern, v, (key, value) => { ... })`: the closure's body
//! runs only if the callee invokes it, which nothing in the owner or its
//! tests establishes. A test calling the owner and asserting its result can
//! then pass without the changed line ever running (ts-pattern `P.set`'s
//! `selector`: Stryker NoCoverage, read `exposed`). Such a line keeps no
//! `exposed` reading; [`changed_line_in_passed_closure`] names the closure.
//!
//! The same holds for a closure or an inner `function` whose name nothing in
//! its declaring function mentions outside its own body (#22908): no call of
//! the owner can run it.
//!
//! Kept as before (no answer): a line whose innermost enclosing function is
//! the owner itself, an immediately invoked or locally called closure, a
//! returned or stored closure (the caller may call it), and a closure handed
//! to a callee that always invokes it synchronously or on settlement
//! ([`INVOKING_MEMBER_CALLEES`], `new Promise(executor)`). Anything the reader
//! cannot parse or place answers nothing, so the earlier reading stands.
//!
//! Known limits (they withhold credit, never add it): the reader does not
//! follow the callee, so a same-file helper that always calls its argument
//! (`each(xs, add)` below) or a bare imported iterator (`map(xs, f)` from
//! lodash) still demotes; the finding says ripr did not establish the call.
//! A computed or call-result callee (`fns[0](cb)`) has no name to show, so
//! it answers nothing.
//! `catch` and `then`'s rejection handler stay on the invoking list, so an
//! edit in them keeps the earlier reading as before this rule.

use std::path::Path;

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, BindingPattern, CallExpression, Expression, Function,
    FunctionType, IdentifierReference, NewExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use super::parse::parse_on_worker;
use super::source_type_for;

/// Member callees that run a function argument they receive when the call
/// itself runs (array iteration on a non-empty receiver, `Array.from`'s map
/// function, promise reactions once the promise settles), with the argument
/// positions they run. An edit in such a callback is no more dormant than
/// any other line of the owner, so it keeps the earlier reading. Any other
/// position (`thisArg` in `xs.map(f, cb)`, `reduce`'s initial value) is an
/// ordinary argument the callee need not call.
const INVOKING_MEMBER_CALLEES: &[(&str, &[usize])] = &[
    ("map", &[0]),
    ("forEach", &[0]),
    ("filter", &[0]),
    ("reduce", &[0]),
    ("reduceRight", &[0]),
    ("some", &[0]),
    ("every", &[0]),
    ("find", &[0]),
    ("findIndex", &[0]),
    ("findLast", &[0]),
    ("findLastIndex", &[0]),
    ("flatMap", &[0]),
    ("from", &[1]),
    ("sort", &[0]),
    ("toSorted", &[0]),
    ("then", &[0, 1]),
    ("catch", &[0]),
    ("finally", &[0]),
    ("replace", &[1]),
    ("replaceAll", &[1]),
];

/// The closure the changed line sits in and the call it is handed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PassedClosure {
    /// `selector` for a named local, `a callback` for an inline argument.
    pub(crate) closure: String,
    /// The callee text it is passed to (`matchPattern`), or `None` when
    /// nothing uses the closure at all (#22908).
    pub(crate) callee: Option<String>,
}

/// `Some` when the innermost function enclosing the last non-blank character
/// of `changed_line` (1-based) in `source` is a closure nested inside the
/// owner span (`owner_lines`, 1-based inclusive) that the owner only passes
/// as an argument to calls outside [`INVOKING_MEMBER_CALLEES`], or that
/// nothing in the owner uses.
pub(crate) fn changed_line_in_passed_closure(
    file: &Path,
    source: &str,
    owner_lines: (usize, usize),
    changed_line: usize,
    line_text: &str,
) -> Option<PassedClosure> {
    if changed_line <= owner_lines.0 || changed_line > owner_lines.1 {
        return None;
    }
    let line_start: usize = source
        .split_inclusive('\n')
        .take(changed_line - 1)
        .map(str::len)
        .sum();
    let line = source.get(line_start..)?.lines().next()?;
    let trimmed = line.trim_end();
    // The file on disk must hold the analyzed line, or the offsets below
    // would place another revision's text.
    if trimmed.trim_start().is_empty() || trimmed.trim() != line_text.trim() {
        return None;
    }
    let target = u32::try_from(line_start + trimmed.len() - 1).ok()?;
    let owner_start = u32::try_from(
        source
            .split_inclusive('\n')
            .take(owner_lines.0 - 1)
            .map(str::len)
            .sum::<usize>(),
    )
    .ok()?;
    let owned_source = source.to_string();
    parse_on_worker(file, &owned_source, move |file, source, allocator| {
        let ret = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if ret.panicked || !ret.errors.is_empty() {
            return None;
        }
        let mut finder = Finder {
            source,
            target,
            owner_start,
            innermost: None,
            locals: Vec::new(),
        };
        finder.visit_program(&ret.program);
        let (span, position) = finder.innermost?;
        // The closure must open on an earlier line: a line that opens it
        // (`apply(base - 1, (k) => {`) also holds code that runs in the
        // enclosing function.
        if span.start < owner_start || line_of(source, span.start) + 1 >= changed_line {
            return None;
        }
        // The closure must sit inside a function of the owner. The owner's
        // own body handed to a wrapper (`export const run = wrap((p) => {`)
        // is the owner itself, however it is formatted.
        let mut scope = ScopeFinder {
            closure: span,
            scope: ret.program.span,
        };
        scope.visit_program(&ret.program);
        if scope.scope == ret.program.span || scope.scope.start < owner_start {
            return None;
        }
        match position {
            Position::Argument(callee) => Some(PassedClosure {
                closure: "a callback".to_string(),
                callee: Some(callee),
            }),
            Position::Local(name) => {
                let uses = LocalUses::collect(&ret.program, &name, span, source);
                (!uses.other && uses.called.is_none()).then(|| PassedClosure {
                    closure: format!("the closure `{name}`"),
                    callee: uses.passed_to,
                })
            }
            Position::Declared(name) => LocalUses::collect(&ret.program, &name, span, source)
                .none()
                .then(|| PassedClosure {
                    closure: format!("the inner function `{name}`"),
                    callee: None,
                }),
            Position::Other => None,
        }
    })
    .ok()
    .flatten()
}

fn line_of(source: &str, offset: u32) -> usize {
    source
        .get(..offset as usize)
        .map_or(0, |prefix| prefix.matches('\n').count())
}

#[derive(Debug, Clone)]
enum Position {
    /// Passed inline as an argument to a call that need not invoke it.
    Argument(String),
    /// The initializer of a `const`/`let` local of this name.
    Local(String),
    /// A function declaration of this name.
    Declared(String),
    /// Anything else: the owner itself, an object property, a returned or
    /// directly invoked function, or an argument of an invoking callee.
    Other,
}

struct Finder<'s> {
    source: &'s str,
    target: u32,
    owner_start: u32,
    innermost: Option<(oxc_span::Span, Position)>,
    /// Function spans already given a position by their parent.
    locals: Vec<(oxc_span::Span, Position)>,
}

impl Finder<'_> {
    fn contains(&self, span: oxc_span::Span) -> bool {
        span.start <= self.target && self.target < span.end
    }

    fn record(&mut self, span: oxc_span::Span) {
        if !self.contains(span) || span.start < self.owner_start {
            return;
        }
        let position = self
            .locals
            .iter()
            .find(|(known, _)| *known == span)
            .map_or(Position::Other, |(_, position)| position.clone());
        let narrower = self
            .innermost
            .as_ref()
            .is_none_or(|(seen, _)| span.end - span.start < seen.end - seen.start);
        if narrower {
            self.innermost = Some((span, position));
        }
    }

    fn callee_text(&self, callee: &Expression<'_>) -> Option<String> {
        callee_display(self.source, callee)
    }
}

/// Longest callee text shown whole; longer ones show their last member.
const CALLEE_DISPLAY_LIMIT: usize = 60;

/// The callee as the finding names it: its source text with whitespace
/// collapsed, or, for a chained or long member callee
/// (`xs.filter((x) => {...}).tap`), only its last member (`.tap`).
fn callee_display(source: &str, callee: &Expression<'_>) -> Option<String> {
    let span = callee.span();
    let text = source.get(span.start as usize..span.end as usize)?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.len() <= CALLEE_DISPLAY_LIMIT && !text.contains(['(', '{', '[']) {
        return Some(text);
    }
    match callee.without_parentheses() {
        Expression::StaticMemberExpression(member) => {
            Some(format!(".{}", member.property.name.as_str()))
        }
        _ => None,
    }
}

fn function_span(expression: &Expression<'_>) -> Option<oxc_span::Span> {
    match expression.without_parentheses() {
        Expression::ArrowFunctionExpression(arrow) => Some(arrow.span),
        Expression::FunctionExpression(func) if !func.generator => Some(func.span),
        _ => None,
    }
}

/// Whether `callee` always runs the argument at `index` (0-based).
fn invokes_argument(callee: &Expression<'_>, index: usize) -> bool {
    match callee.without_parentheses() {
        Expression::StaticMemberExpression(member) => {
            INVOKING_MEMBER_CALLEES.iter().any(|(name, positions)| {
                *name == member.property.name.as_str() && positions.contains(&index)
            })
        }
        _ => false,
    }
}

impl<'a> Visit<'a> for Finder<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        for (index, argument) in call.arguments.iter().enumerate() {
            if let Some(span) = argument.as_expression().and_then(function_span)
                && self.contains(span)
            {
                let invoking = invokes_argument(&call.callee, index);
                let position = match (invoking, self.callee_text(&call.callee)) {
                    (false, Some(callee)) => Position::Argument(callee),
                    _ => Position::Other,
                };
                self.locals.push((span, position));
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        // `new Promise(executor)` runs the executor at once; any other
        // constructor need not call what it is handed.
        let promise = matches!(
            new.callee.without_parentheses(),
            Expression::Identifier(id) if id.name == "Promise"
        );
        for argument in &new.arguments {
            if let Some(span) = argument.as_expression().and_then(function_span)
                && self.contains(span)
            {
                let position = match (promise, self.callee_text(&new.callee)) {
                    (false, Some(callee)) => Position::Argument(format!("new {callee}")),
                    _ => Position::Other,
                };
                self.locals.push((span, position));
            }
        }
        walk::walk_new_expression(self, new);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(init)) =
            (&declarator.id, declarator.init.as_ref())
            && let Some(span) = function_span(init)
            && self.contains(span)
        {
            self.locals
                .push((span, Position::Local(id.name.as_str().to_string())));
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.record(arrow.span);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_function(&mut self, func: &Function<'a>, flags: ScopeFlags) {
        if func.r#type == FunctionType::FunctionDeclaration
            && let Some(id) = &func.id
            && self.contains(func.span)
        {
            self.locals
                .push((func.span, Position::Declared(id.name.as_str().to_string())));
        }
        self.record(func.span);
        walk::walk_function(self, func, flags);
    }
}

/// How the enclosing scope uses a closure-bound local.
#[derive(Default)]
struct LocalUses {
    /// The callee of a call the local is passed to (the first one).
    passed_to: Option<String>,
    /// The local is called directly (`name(...)`).
    called: Option<()>,
    /// Any other use: returned, stored, aliased, read, or passed to an
    /// invoking callee.
    other: bool,
}

impl LocalUses {
    fn none(&self) -> bool {
        !self.other && self.called.is_none() && self.passed_to.is_none()
    }

    /// Uses of `name` inside the function that declares the closure (the
    /// narrowest function span around `closure`; the whole file when there is
    /// none), outside the closure itself. A same-named binding elsewhere in
    /// that function only adds uses, which can only keep the earlier reading.
    fn collect(
        program: &oxc_ast::ast::Program<'_>,
        name: &str,
        closure: oxc_span::Span,
        source: &str,
    ) -> Self {
        let mut scope = ScopeFinder {
            closure,
            scope: program.span,
        };
        scope.visit_program(program);
        let mut collector = UseCollector {
            name,
            closure,
            scope: scope.scope,
            source,
            uses: LocalUses::default(),
            handled: Vec::new(),
        };
        collector.visit_program(program);
        collector.uses
    }
}

/// The narrowest function span strictly around a closure.
struct ScopeFinder {
    closure: oxc_span::Span,
    scope: oxc_span::Span,
}

impl ScopeFinder {
    fn consider(&mut self, span: oxc_span::Span) {
        if span != self.closure
            && span.start <= self.closure.start
            && self.closure.end <= span.end
            && span.end - span.start < self.scope.end - self.scope.start
        {
            self.scope = span;
        }
    }
}

impl<'a> Visit<'a> for ScopeFinder {
    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.consider(arrow.span);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_function(&mut self, func: &Function<'a>, flags: ScopeFlags) {
        self.consider(func.span);
        walk::walk_function(self, func, flags);
    }
}

struct UseCollector<'n, 's> {
    name: &'n str,
    closure: oxc_span::Span,
    /// Only uses inside this span count.
    scope: oxc_span::Span,
    source: &'s str,
    uses: LocalUses,
    /// Reference spans already classified by their parent call.
    handled: Vec<oxc_span::Span>,
}

impl UseCollector<'_, '_> {
    fn in_scope(&self, span: oxc_span::Span) -> bool {
        self.scope.start <= span.start && span.end <= self.scope.end
    }

    fn in_closure(&self, span: oxc_span::Span) -> bool {
        self.closure.start <= span.start && span.end <= self.closure.end
    }
}

impl<'a> Visit<'a> for UseCollector<'_, '_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // A call inside the closure's own body runs only when it already does.
        if !self.in_scope(call.span) || self.in_closure(call.span) {
            walk::walk_call_expression(self, call);
            return;
        }
        if let Expression::Identifier(callee) = call.callee.without_parentheses()
            && callee.name == self.name
        {
            self.uses.called = Some(());
            self.handled.push(callee.span);
        }
        for (index, argument) in call.arguments.iter().enumerate() {
            if let Argument::Identifier(reference) = argument
                && reference.name == self.name
            {
                self.handled.push(reference.span);
                if invokes_argument(&call.callee, index) {
                    self.uses.other = true;
                } else if self.uses.passed_to.is_none() {
                    self.uses.passed_to = callee_display(self.source, &call.callee);
                    if self.uses.passed_to.is_none() {
                        self.uses.other = true;
                    }
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, reference: &IdentifierReference<'a>) {
        if reference.name == self.name
            && self.in_scope(reference.span)
            && !self.handled.contains(&reference.span)
            && !self.in_closure(reference.span)
        {
            self.uses.other = true;
        }
    }
}
