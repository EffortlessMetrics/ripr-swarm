//! Where a test-body local's initializer ends, and which call arguments carry
//! only redundant parentheses.
//!
//! The local-binding readers (`const r = owner(2); expect(r).toBe(0)`) cut the
//! initializer at the first `;` or newline. That cut is exact for the common
//! one-line statement, but it drops a continuation on the next line
//! (`const r = owner(2)\n  * 0;` is `owner(2) * 0`, which no edit of `owner`
//! can change) and it truncates an argument list Prettier wraps over several
//! lines. [`initializer_end`] keeps the cheap cut for a visibly complete
//! `const` and otherwise asks the TypeScript parser for the declarator's
//! exact initializer span. When the parser cannot confirm the span, the
//! initializer is unreadable and the caller credits nothing from it.
//!
//! [`without_redundant_parentheses`] reads `owner((2))` the way the runtime
//! does, as `owner(2)`. A parenthesized comma expression (`owner((9, 2))`)
//! keeps its text: its value is its last operand, which no argument reader
//! evaluates.

use super::{TypeScriptTest, parse::parse_on_worker, source_type_for};
use oxc_allocator::Allocator;
use oxc_ast::ast::{BindingPattern, Expression, VariableDeclarator};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

/// Where the initializer that starts at `value_start` ends, for the local
/// whose name token starts at `name_start`. `Some(end)` is an offset into
/// the test body. A missing declaration or a possible replacement of a
/// mutable result makes the initializer unreadable.
pub(super) fn initializer_end(
    test: &TypeScriptTest,
    name_start: usize,
    value_start: usize,
    mutable: bool,
) -> Option<usize> {
    // A line cut can establish the extent of a call, but only the syntax
    // tree can exclude destructuring and loop writes to a mutable result.
    if mutable {
        return parsed_initializer_end(test, name_start);
    }
    let body = test.body_text.as_str();
    let line_end = body
        .get(value_start..)?
        .find([';', '\n'])
        .map_or(body.len(), |offset| value_start + offset);
    if line_cut_is_complete(body, value_start, line_end) {
        return Some(line_end);
    }
    parsed_initializer_end(test, name_start)
}

/// `true` when the one-line cut provably holds the whole initializer: its
/// brackets and quotes balance, it does not open a comment, it does not end on
/// an operator that needs a right operand, and the next code after a newline
/// cannot continue the expression. Counting ignores strings, so a bracket
/// inside a string only sends the statement to the parser, which is exact.
fn line_cut_is_complete(body: &str, value_start: usize, line_end: usize) -> bool {
    let Some(text) = body.get(value_start..line_end) else {
        return false;
    };
    let count = |ch: char| text.chars().filter(|c| *c == ch).count();
    let balanced = count('(') == count(')')
        && count('[') == count(']')
        && count('{') == count('}')
        && ['"', '\'', '`'].iter().all(|quote| count(*quote) % 2 == 0)
        && !text.contains("/*")
        && !text.contains("//");
    if !balanced {
        return false;
    }
    let ends_on_operator = text
        .trim_end()
        .chars()
        .next_back()
        .is_some_and(|ch| "+-*/%&|^<>=!?:,.~".contains(ch));
    if ends_on_operator {
        return false;
    }
    if body.as_bytes().get(line_end) != Some(&b'\n') {
        return true;
    }
    !next_code_may_continue(&body[line_end..])
}

/// `true` when the first non-blank text of `rest` may continue the previous
/// line's expression. JavaScript inserts no semicolon before a line that
/// starts with a binary or member operator, a call or index bracket, or a
/// template, and a TypeScript `as`/`satisfies` also binds to the line above.
/// A leading `/` may be a comment or a division, so the parser decides.
fn next_code_may_continue(rest: &str) -> bool {
    let next = rest.trim_start();
    let Some(first) = next.chars().next() else {
        return false;
    };
    if "+-*/%&|^<>=!?:,.([`".contains(first) {
        return true;
    }
    ["as", "satisfies", "instanceof", "in"].iter().any(|word| {
        next.strip_prefix(word).is_some_and(|after| {
            after
                .chars()
                .next()
                .is_none_or(|ch| !oxc_syntax::identifier::is_identifier_part(ch))
        })
    })
}

/// Parsed ends kept per thread, keyed by the body's hash and the name offset:
/// the relation and oracle passes ask about the same local once per owner and
/// assertion, and a test that wraps `render(\n  <App />\n)` would otherwise be
/// reparsed on every ask.
const PARSED_END_MEMO_LIMIT: usize = 4096;

thread_local! {
    static PARSED_END_MEMO: std::cell::RefCell<std::collections::HashMap<(u64, usize), Option<usize>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn parsed_initializer_end(test: &TypeScriptTest, name_start: usize) -> Option<usize> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&test.file, &test.body_text).hash(&mut hasher);
    let key = (hasher.finish(), name_start);
    if let Some(end) = PARSED_END_MEMO.with(|memo| memo.borrow().get(&key).copied()) {
        return end;
    }
    let end = parse_initializer_end(test, name_start);
    PARSED_END_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.len() >= PARSED_END_MEMO_LIMIT {
            memo.clear();
        }
        memo.insert(key, end);
    });
    end
}

/// The end of the initializer of the declarator whose binding name starts at
/// `name_start`, read from a clean parse of the whole body.
fn parse_initializer_end(test: &TypeScriptTest, name_start: usize) -> Option<usize> {
    let name_start = u32::try_from(name_start).ok()?;
    parse_on_worker(&test.file, &test.body_text, move |file, body, allocator| {
        let parsed = Parser::new(allocator, body, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut finder = DeclaratorEnd {
            name_start,
            value: None,
            direct_eval: false,
            other_bindings: std::collections::HashSet::new(),
        };
        finder.visit_program(&parsed.program);
        let (name, end, mutable) = finder.value?;
        if mutable
            && (finder.direct_eval
                || finder.other_bindings.contains(name)
                || super::module_entries::reassigned_names(&parsed.program.body).contains(name))
        {
            return None;
        }
        usize::try_from(end).ok()
    })
    .ok()?
}

struct DeclaratorEnd<'a> {
    name_start: u32,
    value: Option<(&'a str, u32, bool)>,
    direct_eval: bool,
    other_bindings: std::collections::HashSet<&'a str>,
}

impl<'a> Visit<'a> for DeclaratorEnd<'a> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &declarator.id
            && id.span.start == self.name_start
        {
            let mutable = declarator.kind != oxc_ast::ast::VariableDeclarationKind::Const;
            self.value = declarator
                .init
                .as_ref()
                .map(|init| (id.name.as_str(), init.span().end, mutable));
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
        if id.span.start != self.name_start {
            self.other_bindings.insert(id.name.as_str());
        }
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        // Direct eval can replace a local without a write in this tree.
        self.direct_eval |= !call.optional
            && matches!(
                call.callee.get_inner_expression(),
                Expression::Identifier(id) if id.name == "eval"
            );
        walk::walk_call_expression(self, call);
    }
}

/// `argument` without the parentheses that only group it: `(2)` and `((b))`
/// read as `2` and `b`. Anything else keeps its text, including a
/// parenthesized comma expression and text the parser does not read as one
/// expression (`(a) + (b)`).
pub(super) fn without_redundant_parentheses(argument: String) -> String {
    let trimmed = argument.trim();
    if !(trimmed.starts_with('(') && trimmed.ends_with(')')) {
        return argument;
    }
    let allocator = Allocator::default();
    let Ok(parsed) = Parser::new(&allocator, trimmed, SourceType::ts()).parse_expression() else {
        return argument;
    };
    let mut inner = &parsed;
    while let Expression::ParenthesizedExpression(group) = inner {
        if matches!(group.expression, Expression::SequenceExpression(_)) {
            break;
        }
        inner = &group.expression;
    }
    if std::ptr::eq(inner, &parsed) {
        return argument;
    }
    let span = inner.span();
    trimmed
        .get(span.start as usize..span.end as usize)
        .map_or(argument.clone(), |text| text.trim().to_string())
}
