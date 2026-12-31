//! Functions that a test file hands to other code (#23655).
//!
//! ```js
//! import isBetween from '../src/plugin/isBetween';
//! dayjs.extend(isBetween);
//! it('..', () => { expect(dayjs(a).isBetween(b, c)).toBe(true); });
//! ```
//!
//! So do `app.use(auth)`, `createStore(reducer)` and `expect.extend({ toBeOdd })`.
//! No test calls the function by name, but what it is handed to runs it.
//! Which test notices a change is not read, so this only says that ripr cannot
//! tell. Code that may never run does not count: a function that is only given
//! a name, a skipped test, a hook after the tests, a test that checks nothing.

use super::{ASSERTS, callee_chain, never_runs, test_body_kind};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;

/// Roots of calls that look at a function or stand in for it.
const LOOKING: [&str; 11] = [
    "Object",
    "Reflect",
    "chai",
    "console",
    "expect",
    "expectTypeOf",
    "jest",
    "sinon",
    "should",
    "t",
    "vi",
];

/// The names that the code of `program` which runs by itself hands to a call.
pub(super) fn handed_over(program: &Program<'_>) -> BTreeSet<String> {
    let mut reader = Reader {
        source: program.source_text,
        handed: BTreeSet::new(),
        hidden: BTreeSet::new(),
        depth: 0,
    };
    reader.visit_program(program);
    let Reader { handed, hidden, .. } = reader;
    handed.difference(&hidden).cloned().collect()
}

struct Reader<'s> {
    source: &'s str,
    handed: BTreeSet<String>,
    /// Names that a function or block binds, which may hide an import.
    hidden: BTreeSet<String>,
    /// Functions and blocks around the code being read.
    depth: usize,
}

impl Reader<'_> {
    fn hand(&mut self, value: &Expression<'_>) {
        match value.get_inner_expression() {
            Expression::Identifier(name) => {
                self.handed.insert(name.name.to_string());
            }
            Expression::ArrayExpression(list) => {
                for value in list.elements.iter().filter_map(|it| it.as_expression()) {
                    self.hand(value);
                }
            }
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    if let ObjectPropertyKind::ObjectProperty(property) = property {
                        self.hand(&property.value);
                    }
                }
            }
            _ => {}
        }
    }

    fn hand_all(&mut self, arguments: &[Argument<'_>]) {
        for argument in arguments.iter().filter_map(Argument::as_expression) {
            self.hand(argument);
        }
    }

    /// Whether the text of a test holds something that checks.
    fn checks(&self, body: &Argument<'_>) -> bool {
        let span = body.span();
        let text = self.source.get(span.start as usize..span.end as usize);
        text.is_some_and(|text| {
            let text = text.to_ascii_lowercase();
            ASSERTS.iter().any(|word| text.contains(word))
        })
    }
}

/// Whether the call that `names` spells runs what it is handed.
fn runs(names: &[&str]) -> bool {
    match names {
        // `expect.extend({ toBeOdd })`, `chai.use(plugin)`
        ["extend", "expect"] | ["use", "chai"] => true,
        [.., root] if LOOKING.contains(root) || root.contains("assert") => false,
        // `it.each(rows)`, `afterEach(clean)`
        [
            ..,
            "it" | "test" | "describe" | "suite" | "specify" | "context",
        ] => false,
        ["after" | "afterEach" | "afterAll", ..] => false,
        // `fn.bind(x)` hands nothing on by itself; `x.then(fn)` does.
        _ => true,
    }
}

impl<'a> Visit<'a> for Reader<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let Some((names, _)) = callee_chain(&call.callee) else {
            self.hand_all(&call.arguments);
            walk::walk_call_expression(self, call);
            return;
        };
        if never_runs(&names, call)
            || matches!(names.first(), Some(name) if name.starts_with("after"))
        {
            return;
        }
        if runs(&names) {
            self.hand_all(&call.arguments);
        }
        let unchecked = |argument: &&Argument<'a>| {
            test_body_kind(&names, argument).is_some() && !self.checks(argument)
        };
        if call.arguments.iter().any(|it| unchecked(&it)) {
            return;
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.hand_all(&new.arguments);
        walk::walk_new_expression(self, new);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        // A declaration runs only where something calls it.
        if function.is_declaration() {
            return;
        }
        self.depth += 1;
        walk::walk_function(self, function, flags);
        self.depth -= 1;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.depth += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.depth -= 1;
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.depth += 1;
        walk::walk_block_statement(self, block);
        self.depth -= 1;
    }

    fn visit_variable_declarator(&mut self, variable: &VariableDeclarator<'a>) {
        let named = matches!(
            variable.init.as_ref().map(Expression::get_inner_expression),
            Some(Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
        );
        if named {
            self.visit_binding_pattern(&variable.id);
        } else {
            walk::walk_variable_declarator(self, variable);
        }
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        if self.depth > 0 {
            self.hidden.insert(name.name.to_string());
        }
    }

    fn visit_class(&mut self, _: &Class<'a>) {}
}
