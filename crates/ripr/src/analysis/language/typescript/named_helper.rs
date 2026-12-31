//! A named same-file helper function, however a test file writes it.
//!
//! `function check(n, want) { .. }`, `const check = (n, want) => { .. };`,
//! `const check = (n, want) => expect(..);` and
//! `const check = function (n, want) { .. };` run the same code when a test
//! calls `check(9, 3)`. The two helper passes (RIPR-SPEC-0243 decision 19 and
//! rule 19) read all four through this one view and apply their own conditions
//! to it (#21528).

use oxc_ast::ast::{
    BindingPattern, Expression, FormalParameters, FunctionBody, Statement, VariableDeclarationKind,
};

pub(super) struct NamedHelper<'p, 'a> {
    pub(super) name: &'p str,
    /// Where the declaration writes the name.
    pub(super) name_start: usize,
    pub(super) params: &'p FormalParameters<'a>,
    pub(super) body: &'p FunctionBody<'a>,
    /// The one-line arrow form: the body is the returned expression.
    pub(super) returns_body: bool,
    /// The byte span of the whole declaration.
    pub(super) declaration: std::ops::Range<usize>,
}

/// The helper `statement` declares. An async function, a generator, a function
/// that types its `this`, a `let`, an exported helper and a declaration that
/// binds several names give `None`.
pub(super) fn named_helper<'p, 'a>(statement: &'p Statement<'a>) -> Option<NamedHelper<'p, 'a>> {
    match statement {
        Statement::FunctionDeclaration(function) => {
            if function.r#async
                || function.generator
                || function.declare
                || function.this_param.is_some()
            {
                return None;
            }
            let id = function.id.as_ref()?;
            Some(NamedHelper {
                name: id.name.as_str(),
                name_start: id.span.start as usize,
                params: &function.params,
                body: function.body.as_deref()?,
                returns_body: false,
                declaration: function.span.start as usize..function.span.end as usize,
            })
        }
        Statement::VariableDeclaration(declaration) => {
            let [declarator] = declaration.declarations.as_slice() else {
                return None;
            };
            if declaration.kind != VariableDeclarationKind::Const || declaration.declare {
                return None;
            }
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let (params, body, returns_body) = match declarator.init.as_ref()? {
                Expression::ArrowFunctionExpression(arrow) if !arrow.r#async => {
                    (&arrow.params, &arrow.body, arrow.expression)
                }
                Expression::FunctionExpression(function)
                    if !function.r#async
                        && !function.generator
                        && function.id.is_none()
                        && function.this_param.is_none() =>
                {
                    (&function.params, function.body.as_ref()?, false)
                }
                _ => return None,
            };
            Some(NamedHelper {
                name: id.name.as_str(),
                name_start: id.span.start as usize,
                params,
                body,
                returns_body,
                declaration: declaration.span.start as usize..declaration.span.end as usize,
            })
        }
        _ => None,
    }
}

/// Whether `source` may declare a helper at all, so a file without one is not
/// parsed a second time.
pub(super) fn may_declare_helper(source: &str) -> bool {
    source.contains("function ")
        || source.contains("function(")
        || source
            .lines()
            .any(|line| line.starts_with("const ") && line.contains("=>"))
}
