//! Keep erased method signatures out of TypeScript test execution evidence.

use super::TypeScriptTest;
use oxc_ast::ast::{CallExpression, Function, TSMethodSignature};
use oxc_ast_visit::Visit;
use oxc_span::Span;
use oxc_syntax::scope::ScopeFlags;

/// Text readers see a call in the method declaration inside the type
/// of an expression. Keep the original registration for evidence and file
/// matching. Only the reach view and observed expressions need masking.
pub(super) fn filter(
    test: &mut TypeScriptTest,
    call: &CallExpression<'_>,
    referenced: Option<&Function<'_>>,
) {
    let mut methods = Methods::default();
    let (start, prefix) = if let Some(function) = referenced {
        // Named tests append the callback definition after the registration
        // and a newline. Its assertions still use source-file offsets.
        methods.visit_function(function, ScopeFlags::Function);
        (function.span.start, call.span.size() as usize + 1)
    } else {
        methods.visit_call_expression(call);
        (call.span.start, 0)
    };
    if methods.0.is_empty() {
        return;
    }
    let reach = test
        .reach_body_text
        .get_or_insert_with(|| test.body_text.clone());
    methods.mask(reach, start, prefix);
    for assertion in &mut test.assertions {
        if let (Some(expression), Some(offset)) =
            (&mut assertion.observed_expression, assertion.observed_start)
        {
            methods.mask(expression, offset, 0);
        }
    }
}

#[derive(Default)]
struct Methods(Vec<Span>);

impl<'a> Visit<'a> for Methods {
    fn visit_ts_method_signature(&mut self, method: &TSMethodSignature<'a>) {
        // Spans are disjoint and in source order. A nested signature is
        // already covered by the outer one.
        self.0.push(method.span);
    }
}

impl Methods {
    fn mask(&self, text: &mut String, offset: u32, prefix: usize) {
        let first = self.0.partition_point(|method| method.start < offset);
        for method in &self.0[first..] {
            let start = prefix + (method.start - offset) as usize;
            let end = prefix + (method.end - offset) as usize;
            if end > text.len() {
                break;
            }
            let Some(signature) = text.get(start..end) else {
                continue;
            };
            // A previous reach filter or a transparent callee rewrite may
            // already have removed the signature at these parser offsets.
            if !signature.contains(')') {
                continue;
            }
            let blank: String = signature
                .bytes()
                .map(|b| match b {
                    b'\n' | b'\r' => char::from(b),
                    _ => ' ',
                })
                .collect();
            text.replace_range(start..end, &blank);
        }
    }
}
