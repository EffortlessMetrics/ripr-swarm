//! Reads the CommonJS whole-export gate need not refuse (RIPR-SPEC-0243
//! rule 19, #20506): a function's own `arguments` object, the exports value
//! handed to a call, and text that is no code.

use oxc_ast::ast::{
    Argument, BinaryExpression, BinaryOperator, CallExpression, Expression, Function,
    IdentifierReference, NewExpression, Program, RegExpLiteral, ReturnStatement, SwitchCase,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// Byte ranges the gate may read as blank.
///
/// - Every `arguments` reference inside a non-arrow function. There the name
///   is that function's own arguments object, not the CommonJS wrapper's,
///   whose slots hold `require` and `module`. A reference at module level,
///   or inside arrows that only module level encloses, is the wrapper's and
///   is not returned. None is returned when the file names `callee` or
///   `caller` anywhere: in sloppy code `arguments.callee.caller.arguments`
///   walks from a function back to the wrapper's arguments.
/// - Every `module.exports` passed whole as a call argument
///   (`populate(module.exports, codes)`). The callee receives the exported
///   value, which it can decorate but cannot swap for another: only a write
///   to `module.exports` does that, and it needs the `module` object.
/// - The text of an error or console message, of a value compared with `===`
///   and its like, of a `case`, and of a returned value. `arguments`,
///   `module` or `require` is a word there and reaches nothing. The parser
///   gives where each literal starts and ends, so none can hide code. A key
///   (`f['arguments']`) and an argument of any other call stay visible, as
///   does a returned `eval`, and all of them where the file names `caller`:
///   only that property leads from a function to the one that called it.
/// - A regular expression (`/\\u005f|module/`), which spells no name (#23409).
pub(super) fn gate_exempt_ranges(program: &Program<'_>) -> Vec<std::ops::Range<usize>> {
    let source = program.source_text;
    let mut finder = Finder {
        source,
        own_arguments: !["callee", "caller"]
            .iter()
            .any(|word| source.contains(word)),
        text_is_inert: !source.contains("caller"),
        function_depth: 0,
        ranges: Vec::new(),
    };
    finder.visit_program(program);
    finder.ranges
}

struct Finder<'s> {
    source: &'s str,
    own_arguments: bool,
    text_is_inert: bool,
    function_depth: usize,
    ranges: Vec<std::ops::Range<usize>>,
}

impl Finder<'_> {
    /// Blanks what `expression` spells out itself: its literals, and those
    /// it joins or picks between.
    fn text(&mut self, expression: &Expression<'_>) {
        match expression {
            Expression::StringLiteral(literal) => self.words(literal.span),
            Expression::TemplateLiteral(template) => {
                for quasi in &template.quasis {
                    self.words(quasi.span);
                }
            }
            Expression::BinaryExpression(sum) if sum.operator == BinaryOperator::Addition => {
                self.text(&sum.left);
                self.text(&sum.right);
            }
            Expression::ConditionalExpression(choice) => {
                self.text(&choice.consequent);
                self.text(&choice.alternate);
            }
            Expression::ParenthesizedExpression(inner) => self.text(&inner.expression),
            _ => {}
        }
    }

    fn words(&mut self, span: oxc_span::Span) {
        if self.text_is_inert {
            self.ranges.push(span.start as usize..span.end as usize);
        }
    }

    fn message(&mut self, callee: &Expression<'_>, arguments: &[Argument<'_>]) {
        let takes_a_message = match callee {
            Expression::Identifier(id) => id.name.ends_with("Error"),
            Expression::StaticMemberExpression(member) => {
                matches!(&member.object, Expression::Identifier(id) if id.name == "console")
            }
            _ => false,
        };
        if takes_a_message {
            for argument in arguments.iter().filter_map(Argument::as_expression) {
                self.text(argument);
            }
        }
    }
}

impl<'a> Visit<'a> for Finder<'_> {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.function_depth += 1;
        walk::walk_function(self, function, flags);
        self.function_depth -= 1;
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        if self.own_arguments && self.function_depth > 0 && id.name == "arguments" {
            self.ranges
                .push(id.span.start as usize..id.span.end as usize);
        }
    }

    fn visit_reg_exp_literal(&mut self, pattern: &RegExpLiteral<'a>) {
        self.ranges
            .push(pattern.span.start as usize..pattern.span.end as usize);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        for argument in &call.arguments {
            if let Argument::StaticMemberExpression(member) = argument
                && super::is_module_exports(member)
            {
                self.ranges
                    .push(member.span.start as usize..member.span.end as usize);
            }
        }
        self.message(&call.callee, &call.arguments);
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.message(&new.callee, &new.arguments);
        walk::walk_new_expression(self, new);
    }

    fn visit_binary_expression(&mut self, binary: &BinaryExpression<'a>) {
        if binary.operator.is_equality() {
            self.text(&binary.left);
            self.text(&binary.right);
        }
        walk::walk_binary_expression(self, binary);
    }

    fn visit_switch_case(&mut self, case: &SwitchCase<'a>) {
        if let Some(test) = &case.test {
            self.text(test);
        }
        walk::walk_switch_case(self, case);
    }

    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if let Some(value) = &statement.argument {
            let from = self.ranges.len();
            self.text(value);
            // The value can become a key: `globalThis[name()]`.
            let source = self.source;
            let mut at = 0;
            self.ranges.retain(|range| {
                at += 1;
                at <= from || !source[range.clone()].contains("eval")
            });
        }
        walk::walk_return_statement(self, statement);
    }
}
