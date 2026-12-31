//! Whether a name is a parameter of a function nested in the owner (#23009).

use std::path::Path;

use oxc_ast::ast::{
    ArrowFunctionExpression, CallExpression, Expression, FormalParameters, Function,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use super::super::{parse, source_type_for};

/// What an owner that is no statement by itself, such as a method, is read in.
const CLASS_HEAD: &str = "class Owner {\n";

/// Whether `name` at byte `offset` of the owner's `source` is bound by the
/// parameter list of a function inside the owner. `false` for the owner's own
/// parameter, for a source that does not parse, and for a function passed
/// straight to a call (`items.filter((n) => n > 3)`), whose argument may well
/// come from an argument of the owner.
pub(super) fn reads_inner_parameter(file: &Path, source: &str, name: &str, offset: usize) -> bool {
    if !may_be_listed_before(source, name, offset) {
        return false;
    }
    let wrapped = format!("{CLASS_HEAD}{source}\n}}");
    [(source, offset), (&wrapped, offset + CLASS_HEAD.len())]
        .into_iter()
        .find_map(|(text, offset)| binding_in(file, text, name, offset))
        .unwrap_or(false)
}

/// Whether the owner's body lists `name` before `offset` the way a parameter
/// list would. Without that there is nothing to parse for: most compared
/// names are the owner's own parameters.
fn may_be_listed_before(source: &str, name: &str, offset: usize) -> bool {
    let Some(before) = source.get(..offset) else {
        return false;
    };
    let body = [before.find('{'), before.find("=>")]
        .into_iter()
        .flatten()
        .min();
    body.is_some_and(|start| {
        let body = &before[start..];
        body.match_indices(name).any(|(at, _)| {
            let after = body[at + name.len()..].trim_start();
            body[..at]
                .trim_end()
                .ends_with(['(', ',', '{', '[', ':', '.', '/'])
                && (after.starts_with([',', ')', ':', '}', ']', '?', '/'])
                    || after.starts_with('=') && !after.starts_with("=="))
                || after.starts_with("=>")
        })
    })
}

/// `None` when `text` does not parse.
fn binding_in(file: &Path, text: &str, name: &str, offset: usize) -> Option<bool> {
    let name = name.to_string();
    let offset = u32::try_from(offset).ok()?;
    parse::parse_on_worker(file, text, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        let mut finder = InnermostBinding {
            name: &name,
            offset,
            depth: 0,
            passed: Vec::new(),
            inner: false,
        };
        finder.visit_program(&parsed.program);
        Some(finder.inner)
    })
    .ok()
    .flatten()
}

struct InnermostBinding<'n> {
    name: &'n str,
    offset: u32,
    /// How many functions around `offset` were entered.
    depth: usize,
    /// The functions passed straight to a call.
    passed: Vec<Span>,
    /// Whether the innermost function that binds `name` is inside the owner.
    inner: bool,
}

impl InnermostBinding<'_> {
    /// Enters a function around `offset`; `false` for any other.
    fn enter(&mut self, span: Span, params: &FormalParameters<'_>) -> bool {
        if self.offset < span.start || span.end <= self.offset {
            return false;
        }
        self.depth += 1;
        let binds = params
            .items
            .iter()
            .map(|param| &param.pattern)
            .chain(params.rest.iter().map(|rest| &rest.rest.argument))
            .flat_map(|pattern| pattern.get_binding_identifiers())
            .any(|bound| bound.name == self.name);
        if binds {
            self.inner = self.depth > 1 && !self.passed.contains(&span);
        }
        true
    }
}

impl<'a> Visit<'a> for InnermostBinding<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.passed.extend(
            call.arguments
                .iter()
                .filter_map(|argument| argument.as_expression())
                .map(Expression::without_parentheses)
                .filter(|argument| argument.is_function())
                .map(GetSpan::span),
        );
        walk::walk_call_expression(self, call);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if self.enter(function.span, &function.params) {
            walk::walk_function(self, function, flags);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if self.enter(arrow.span, &arrow.params) {
            walk::walk_arrow_function_expression(self, arrow);
        }
    }
}

#[cfg(test)]
mod tests;
