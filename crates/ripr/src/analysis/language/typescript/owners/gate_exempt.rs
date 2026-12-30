//! Reads the CommonJS whole-export gate need not refuse (RIPR-SPEC-0243
//! rule 19, #20506): a function's own `arguments` object, the exports value
//! handed to a call, and a sentence in a string.

use oxc_ast::ast::{
    Argument, CallExpression, Function, IdentifierReference, Program, StringLiteral,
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
/// - Every quoted string that reads as a sentence ([`is_sentence`]), such as
///   fastify's `'Async function has too many arguments.'` (#22713).
pub(super) fn gate_exempt_ranges(program: &Program<'_>) -> Vec<std::ops::Range<usize>> {
    let source = program.source_text;
    let mut finder = Finder {
        own_arguments: !["callee", "caller"]
            .iter()
            .any(|word| source.contains(word)),
        function_depth: 0,
        ranges: Vec::new(),
    };
    finder.visit_program(program);
    finder.ranges
}

struct Finder {
    own_arguments: bool,
    function_depth: usize,
    ranges: Vec<std::ops::Range<usize>>,
}

impl<'a> Visit<'a> for Finder {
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

    fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
        if is_sentence(text.value.as_str()) {
            self.ranges
                .push(text.span.start as usize..text.span.end as usize);
        }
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
        walk::walk_call_expression(self, call);
    }
}

/// Two words or more, written with nothing but letters, digits, spaces and
/// sentence marks. No bracket, `=` or backtick means no code that writes or
/// calls anything, wherever the string ends up.
fn is_sentence(text: &str) -> bool {
    text.trim().contains(' ')
        && text
            .chars()
            .all(|ch| ch.is_alphanumeric() || " .,:;!?'\"%-".contains(ch))
}

#[cfg(test)]
mod tests {
    use super::is_sentence;

    #[test]
    fn a_sentence_holds_no_code() {
        for text in [
            "Async function has too many arguments. Use the 'done' argument.",
            "Cannot load the module %s",
        ] {
            assert!(is_sentence(text), "{text}");
        }
        for text in [
            "arguments",
            "module",
            " module ",
            "module.exports = x",
            "swap(module); x",
            "arguments[2] .exports",
            "a\nmodule",
        ] {
            assert!(!is_sentence(text), "{text}");
        }
    }
}
