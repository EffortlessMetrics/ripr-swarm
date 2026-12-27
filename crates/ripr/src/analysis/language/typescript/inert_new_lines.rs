//! Added lines that do nothing by themselves (#21212).
//!
//! A new function or component arrives as many added lines, and some of them
//! hold no behavior a test could notice: a type, the line that opens a wrapped
//! statement, and the static markup inside an element whose first line is added
//! too. Each one repeated the finding of its neighbor. A static line inside a
//! new element stays covered by the finding on the element's first line.
//!
//! Only a line with no removed counterpart is read here, so a changed line
//! keeps its finding. The reader fails closed: a file that does not parse, and
//! any token it does not place, keep the finding.

use super::parse::parse_on_worker;
use super::source_type_for;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;
use std::path::Path;

/// The 1-based lines of `new_lines` that hold no behavior of their own.
/// `new_lines` are the added lines that replaced nothing, and `old_code` the
/// lines that stood in the old version too, indented or not.
pub(crate) fn inert_new_lines(
    file: &Path,
    source: &str,
    new_lines: BTreeSet<usize>,
    old_code: BTreeSet<usize>,
    file_has_decorators: bool,
) -> BTreeSet<usize> {
    if new_lines.is_empty() {
        return BTreeSet::new();
    }
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return BTreeSet::new();
        }
        let mut reader = InertSpans {
            line_starts: std::iter::once(0)
                .chain(source.match_indices('\n').map(|(at, _)| at + 1))
                .collect(),
            new_lines: &new_lines,
            old_code: &old_code,
            // Decorator metadata makes a type a runtime value.
            erases_types: !file_has_decorators,
            root_line: None,
            spans: Vec::new(),
            kept_lines: BTreeSet::new(),
        };
        reader.visit_program(&parsed.program);
        let comments = parsed.program.comments.iter();
        reader.spans.extend(comments.map(|comment| comment.span));
        reader.inert_lines(source)
    })
    .unwrap_or_default()
}

struct InertSpans<'n> {
    line_starts: Vec<usize>,
    new_lines: &'n BTreeSet<usize>,
    old_code: &'n BTreeSet<usize>,
    erases_types: bool,
    /// First line of the new element whose static parts are being read.
    root_line: Option<usize>,
    spans: Vec<Span>,
    kept_lines: BTreeSet<usize>,
}

impl InertSpans<'_> {
    fn line(&self, at: u32) -> usize {
        self.line_starts
            .partition_point(|start| *start <= at as usize)
    }

    fn erase_type(&mut self, span: Span) {
        if self.erases_types {
            self.spans.push(span);
        }
    }

    /// A default value that spans lines keeps every line of its signature, the
    /// closing one too: the rule for new signatures cannot tell it from the
    /// parameters around it (`new_declaration_tests`,
    /// `wrapped_signature_with_a_wrapped_default_value_keeps_probes`).
    fn keep_line_after_wrapped_default(&mut self, parameters: &FormalParameters<'_>) {
        let wrapped = parameters.items.iter().any(|parameter| {
            parameter
                .initializer
                .as_ref()
                .is_some_and(|value| self.line(value.span().start) < self.line(value.span().end))
        });
        if wrapped {
            self.kept_lines.insert(self.line(parameters.span.end));
        }
    }

    /// Static markup below the first line of its new element.
    fn static_markup(&mut self, span: Span) {
        if self
            .root_line
            .is_some_and(|root| self.line(span.start) > root)
        {
            self.spans.push(span);
        }
    }

    /// The closing bracket of an opening tag, from the end of its last part.
    /// Its own line counts, not the line the last part ends on.
    fn static_markup_tail(&mut self, last: u32, end: u32) {
        if self.root_line.is_some_and(|root| self.line(end) > root) {
            self.spans.push(Span::new(last, end));
        }
    }

    /// Reads an element or fragment. The outermost one is a root when its
    /// first line is new; markup inside an unchanged element is read on its
    /// own, so an added child keeps its finding.
    fn markup(&mut self, span: Span, read: impl FnOnce(&mut Self)) {
        let outer = self.root_line;
        if outer.is_none() && self.new_lines.contains(&self.line(span.start)) {
            self.root_line = Some(self.line(span.start));
        }
        read(self);
        self.root_line = outer;
    }

    fn inert_lines(self, source: &str) -> BTreeSet<usize> {
        let mut text = source.as_bytes().to_vec();
        for span in &self.spans {
            if let Some(bytes) = text.get_mut(span.start as usize..span.end as usize) {
                for byte in bytes.iter_mut().filter(|byte| **byte != b'\n') {
                    *byte = b' ';
                }
            }
        }
        let text = String::from_utf8_lossy(&text);
        let lines: Vec<&str> = text.lines().collect();
        // An opening line stands for the code it opens. When that code is
        // old, the new line moved it under a condition or into a call, and no
        // other added line reports the change. One old line anywhere in the
        // block is enough.
        let opens_new_code = |index: usize| {
            lines
                .iter()
                .enumerate()
                .skip(index + 1)
                .find(|(_, rest)| !is_brackets(rest))
                .is_some_and(|(next, _)| self.new_lines.contains(&(next + 1)))
                && !block_lines(&lines, index).any(|line| self.old_code.contains(&line))
        };
        lines
            .iter()
            .enumerate()
            .filter(|(index, _)| self.new_lines.contains(&(index + 1)))
            .filter(|(index, _)| !self.kept_lines.contains(&(index + 1)))
            .filter(|(index, rest)| {
                is_brackets(rest) || (opens_next_line(rest) && opens_new_code(*index))
            })
            .map(|(index, _)| index + 1)
            .collect()
    }
}

/// The 1-based lines of the block that is open at the end of `lines[index]`,
/// or the next line with code when that line opens no bracket. A bracket in a
/// string can end the block early, never outside the file.
fn block_lines<'t>(lines: &'t [&str], index: usize) -> impl Iterator<Item = usize> + 't {
    let step = |depth: usize, text: &str| {
        text.chars().fold(depth, |depth, ch| match ch {
            '{' | '(' | '[' => depth + 1,
            '}' | ')' | ']' => depth.saturating_sub(1),
            _ => depth,
        })
    };
    let mut depth = lines.get(index).map_or(0, |line| step(0, line));
    let bracketed = depth > 0;
    let mut done = false;
    lines
        .iter()
        .enumerate()
        .skip(index + 1)
        .take_while(move |(_, line)| {
            if done {
                return false;
            }
            if bracketed {
                // The line that closes the block may hold code of its own.
                depth = step(depth, line);
                done = depth == 0;
                !done || !is_brackets(line)
            } else {
                done = !is_brackets(line);
                true
            }
        })
        .map(|(line, _)| line + 1)
}

/// Whether what is left of a line is only punctuation. An empty pair such as
/// `[]` is a value.
fn is_brackets(text: &str) -> bool {
    let kept: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    kept.chars().all(|ch| "{}()[];,".contains(ch))
        && !["{}", "[]"].iter().any(|pair| kept.contains(pair))
}

/// Whether what is left of a line only opens a construct whose content sits on
/// the next lines: `return (`, `const total =`, `} else {`, `}) => {`.
fn opens_next_line(text: &str) -> bool {
    let text = text.trim();
    if matches!(
        text,
        "return (" | "if (" | "} else if (" | "} else {" | "const {" | "let {"
    ) {
        return true;
    }
    if let Some(name) = ["const ", "let "]
        .iter()
        .find_map(|keyword| text.strip_prefix(keyword))
        .and_then(|rest| rest.strip_suffix('='))
    {
        return name
            .trim()
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'));
    }
    // The body of an arrow must start here and hold nothing yet: `() => [],`
    // is a whole value.
    text.rsplit_once("=>").is_some_and(|(before, body)| {
        is_brackets(before)
            && body
                .chars()
                .all(|ch| ch.is_whitespace() || "{([".contains(ch))
    })
}

impl<'a> Visit<'a> for InertSpans<'_> {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if function.body.is_none() {
            self.erase_type(function.span);
        }
        self.keep_line_after_wrapped_default(&function.params);
        let markup = self.root_line.take();
        walk::walk_function(self, function, flags);
        self.root_line = markup;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.keep_line_after_wrapped_default(&arrow.params);
        let markup = self.root_line.take();
        walk::walk_arrow_function_expression(self, arrow);
        self.root_line = markup;
    }

    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        let is_type = match &export.declaration {
            Some(Declaration::FunctionDeclaration(function)) => function.body.is_none(),
            Some(
                Declaration::TSTypeAliasDeclaration(_) | Declaration::TSInterfaceDeclaration(_),
            ) => true,
            _ => false,
        };
        if is_type {
            self.erase_type(export.span);
        }
        walk::walk_export_named_declaration(self, export);
    }

    fn visit_ts_type_alias_declaration(&mut self, alias: &TSTypeAliasDeclaration<'a>) {
        self.erase_type(alias.span);
    }

    fn visit_ts_interface_declaration(&mut self, interface: &TSInterfaceDeclaration<'a>) {
        self.erase_type(interface.span);
    }

    fn visit_ts_type_annotation(&mut self, annotation: &TSTypeAnnotation<'a>) {
        self.erase_type(annotation.span);
    }

    fn visit_ts_type_parameter_declaration(&mut self, types: &TSTypeParameterDeclaration<'a>) {
        self.erase_type(types.span);
    }

    fn visit_ts_type_parameter_instantiation(&mut self, types: &TSTypeParameterInstantiation<'a>) {
        self.erase_type(types.span);
    }

    fn visit_ts_as_expression(&mut self, cast: &TSAsExpression<'a>) {
        self.erase_type(Span::new(cast.expression.span().end, cast.span.end));
        self.visit_expression(&cast.expression);
    }

    fn visit_ts_satisfies_expression(&mut self, cast: &TSSatisfiesExpression<'a>) {
        self.erase_type(Span::new(cast.expression.span().end, cast.span.end));
        self.visit_expression(&cast.expression);
    }

    fn visit_jsx_element(&mut self, element: &JSXElement<'a>) {
        self.markup(element.span, |reader| {
            walk::walk_jsx_element(reader, element);
        });
    }

    fn visit_jsx_fragment(&mut self, fragment: &JSXFragment<'a>) {
        self.markup(fragment.span, |reader| {
            reader.static_markup(fragment.opening_fragment.span);
            reader.static_markup(fragment.closing_fragment.span);
            walk::walk_jsx_fragment(reader, fragment);
        });
    }

    fn visit_jsx_opening_element(&mut self, opening: &JSXOpeningElement<'a>) {
        let name_end = opening
            .type_arguments
            .as_ref()
            .map_or_else(|| opening.name.span().end, |types| types.span.end);
        self.static_markup(Span::new(opening.span.start, name_end));
        // `>` or `/>`, which may close below the first line of the root.
        let last = opening
            .attributes
            .last()
            .map_or(name_end, |attribute| attribute.span().end);
        self.static_markup_tail(last, opening.span.end);
        walk::walk_jsx_opening_element(self, opening);
    }

    fn visit_jsx_closing_element(&mut self, closing: &JSXClosingElement<'a>) {
        self.static_markup(closing.span);
    }

    fn visit_jsx_text(&mut self, text: &JSXText<'a>) {
        // Text may start with the line break after the root's own line.
        self.static_markup_tail(text.span.start, text.span.end);
    }

    fn visit_jsx_attribute(&mut self, attribute: &JSXAttribute<'a>) {
        if matches!(
            attribute.value,
            None | Some(JSXAttributeValue::StringLiteral(_))
        ) {
            self.static_markup(attribute.span);
        }
        walk::walk_jsx_attribute(self, attribute);
    }

    fn visit_jsx_expression_container(&mut self, container: &JSXExpressionContainer<'a>) {
        if matches!(
            container.expression,
            JSXExpression::EmptyExpression(_) | JSXExpression::StringLiteral(_)
        ) {
            self.static_markup(container.span);
            return;
        }
        // Markup inside an expression renders on a condition of its own.
        let markup = self.root_line.take();
        walk::walk_jsx_expression_container(self, container);
        self.root_line = markup;
    }
}

#[cfg(test)]
mod tests;
