//! Where a test-body local's initializer ends, and which call arguments carry
//! only redundant parentheses.
//!
//! A local initializer witnesses an assertion only when the binding
//! survives unchanged. Parse the whole test once to find the exact end
//! of each initializer, other bindings of the same name and writes that
//! can replace the result (#19354). This treats a wrapped call like its
//! single-line spelling, while preserving a continuation such as
//! `const r = pick(2)\n  * 0` as part of the observed expression.
//!
//! [`without_redundant_parentheses`] reads `owner((2))` the way the runtime
//! does, as `owner(2)`. A parenthesized comma expression (`owner((9, 2))`)
//! keeps its text: its value is its last operand, which no argument reader
//! evaluates.

use super::{TypeScriptTest, parse::parse_on_worker, source_type_for};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Argument, BindingPattern, Expression, VariableDeclarator};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(super) struct LocalInitializer {
    pub(super) end: usize,
    /// Relative offsets of a sole direct `expect` and its local argument.
    pub(super) observer: Option<(usize, usize)>,
}

type InitializersByOffset = HashMap<usize, LocalInitializer>;

struct CachedBody {
    file: std::path::PathBuf,
    source: String,
    ends: InitializersByOffset,
}

thread_local! {
    static PARSED_BODIES: std::cell::RefCell<HashMap<u64, CachedBody>> =
        std::cell::RefCell::new(HashMap::new());
}

/// The name offset binds the caller's declaration to the initializer
/// in the parsed test. No match means the caller must withhold credit.
pub(super) fn initializer(test: &TypeScriptTest, name_start: usize) -> Option<LocalInitializer> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&test.file, &test.body_text).hash(&mut hasher);
    let key = hasher.finish();
    let cached = PARSED_BODIES.with(|memo| {
        let memo = memo.borrow();
        let body = memo.get(&key)?;
        (body.file == test.file && body.source == test.body_text)
            .then(|| body.ends.get(&name_start).copied())
    });
    if let Some(end) = cached {
        return end;
    }
    let ends = parse_on_worker(&test.file, &test.body_text, |file, body, allocator| {
        let parsed = Parser::new(allocator, body, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut finder = Initializers::default();
        finder.visit_program(&parsed.program);
        let writes = super::module_entries::reassigned_names(&parsed.program.body);
        let mut ends = InitializersByOffset::new();
        for (name, start, end, mutable) in finder.values {
            if finder.duplicates.contains(name)
                || writes.contains(name)
                || (mutable && finder.direct_eval)
            {
                continue;
            }
            let observer = finder
                .direct_observation
                .filter(|(observed, _, _)| finder.expect_count == 1 && *observed == name)
                .map(|(_, call, arg)| (call, arg));
            ends.insert(start, LocalInitializer { end, observer });
        }
        Some(ends)
    })
    .ok()??;
    let result = ends.get(&name_start).copied();
    // Cap retained source to 4 MiB per thread. Large tests still use
    // the same proof without retaining their text.
    if test.body_text.len() <= 16 * 1024 {
        PARSED_BODIES.with(|memo| {
            let mut memo = memo.borrow_mut();
            if memo.len() >= 256 {
                memo.clear();
            }
            memo.insert(
                key,
                CachedBody {
                    file: test.file.clone(),
                    source: test.body_text.clone(),
                    ends,
                },
            );
        });
    }
    result
}

#[derive(Default)]
struct Initializers<'a> {
    values: Vec<(&'a str, usize, usize, bool)>,
    bindings: HashSet<&'a str>,
    duplicates: HashSet<&'a str>,
    direct_eval: bool,
    expect_count: usize,
    direct_observation: Option<(&'a str, usize, usize)>,
}

impl<'a> Visit<'a> for Initializers<'a> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &declarator.id
            && let Some(init) = &declarator.init
        {
            let mutable = declarator.kind != oxc_ast::ast::VariableDeclarationKind::Const;
            self.values.push((
                id.name.as_str(),
                id.span.start as usize,
                init.span().end as usize,
                mutable,
            ));
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
        // Includes parameters, catch bindings, destructuring and escaped
        // identifiers, even where the source never spells `const name`.
        if !self.bindings.insert(id.name.as_str()) {
            self.duplicates.insert(id.name.as_str());
        }
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        // Keep the actual read, even when comments or a line break
        // separate the argument from the start of the assertion.
        if matches!(&call.callee, Expression::Identifier(id) if id.name == "expect") {
            self.expect_count += 1;
            if let [Argument::Identifier(id)] = call.arguments.as_slice()
                && !call.optional
            {
                self.direct_observation = Some((
                    id.name.as_str(),
                    call.span.start as usize,
                    id.span.start as usize,
                ));
            }
        }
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

/// A TypeScript assertion erases at runtime. Only the literal supplies
/// the value. A type assertion cannot turn a string or a call into a number.
fn asserted_integer(argument: &Argument<'_>, source: &str) -> Option<i64> {
    let Expression::TSAsExpression(assertion) = argument.as_expression()?.without_parentheses()
    else {
        return None;
    };
    if !matches!(
        assertion.type_annotation,
        oxc_ast::ast::TSType::TSNumberKeyword(_)
    ) {
        return None;
    }
    decimal_integer(&assertion.expression, source)
}

fn decimal_integer(expression: &Expression<'_>, source: &str) -> Option<i64> {
    let Expression::NumericLiteral(number) = expression.without_parentheses() else {
        return None;
    };
    super::boundary_input::integer_literal(number.span.source_text(source))
        .filter(|value| super::boundary_input::is_safe_number_integer(*value))
}

/// Read through grouping or a call's single numeric input.
/// A comma expression can run the owner and return a different value.
/// A continuation can transform it. Parse the entire initializer first.
pub(super) fn normalized_call(test: &TypeScriptTest, value: &str) -> Option<String> {
    let value = value.trim();
    let grouped = value.starts_with('(');
    let numeric_input = value.contains("number")
        && (value.contains("as") || (value.contains('<') && value.contains('\n')));
    if !value.ends_with(')') || !(grouped || numeric_input) {
        return None;
    }
    parse_on_worker(&test.file, value, move |file, source, allocator| {
        let expression = Parser::new(allocator, source, source_type_for(file))
            .parse_expression()
            .ok()?;
        if expression.span().end as usize != source.len() {
            return None;
        }
        let Expression::CallExpression(call) = expression.without_parentheses() else {
            return None;
        };
        if call.optional {
            return None;
        }
        let Expression::Identifier(name) = call.callee.without_parentheses() else {
            return None;
        };
        let name = name.span.source_text(source);
        let suffix = if let Some(types) = &call.type_arguments {
            // Erase only the types of a direct call. The bounded scan and
            // the parser must agree on where its value arguments start.
            let text = call.span.source_text(source);
            let args = source
                .get(types.span.end as usize..call.span.end as usize)?
                .trim_start();
            if super::related_tests::split_number_prefix(text, name, args) {
                let [argument] = call.arguments.as_slice() else {
                    return None;
                };
                let value = decimal_integer(argument.as_expression()?, source)
                    .or_else(|| asserted_integer(argument, source))?;
                return Some(format!("{name}({value})"));
            }
            let list = super::related_tests::same_line_generic_arguments(text, name)?;
            if list.len() != args.len() {
                return None;
            }
            args
        } else {
            source.get(call.callee.span().end as usize..call.span.end as usize)?
        };
        if let [argument] = call.arguments.as_slice()
            && let Some(value) = asserted_integer(argument, source)
        {
            return Some(format!("{name}({value})"));
        }
        grouped.then(|| format!("{name}{suffix}"))
    })
    .ok()?
}
