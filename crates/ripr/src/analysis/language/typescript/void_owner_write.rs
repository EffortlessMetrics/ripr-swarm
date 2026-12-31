//! An exact check of a call sees nothing of a field that the called function
//! writes and never returns (#23392).
//!
//! ```ts
//! clear(): void {
//!   for (const task of this.waiting) {
//!     task.gone = true;            // changed
//!   }
//! }
//!
//! expect(run((q) => { q.clear(); })).toEqual({ size: 0 });
//! ```
//!
//! A changed `x.field = ..` reads like a field of the returned value, so an
//! exact check whose text calls the function counted as its witness. When the
//! function returns nothing, the check can only see the field where the test
//! file names it.

use super::*;
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentExpression, AssignmentOperator, Class, Function,
    ReturnStatement, YieldExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// The changed write of a function that hands nothing back.
pub(super) struct VoidOwnerWrite {
    field: String,
}

impl VoidOwnerWrite {
    /// `None` unless the changed line is one plain write to a field of an
    /// object that is neither `this` nor a parameter, and the owner returns no
    /// value.
    pub(super) fn read(line_text: &str, owner: &TypeScriptOwner) -> Option<Self> {
        if owner.method_kind != TypeScriptMethodKind::Ordinary {
            return None;
        }
        let (root, field) = parse_on_worker(&owner.file, line_text, |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            written_field(&parsed)
        })
        .ok()
        .flatten()?;
        // The test holds what it hands over, and may read it in its own way.
        if owner.params.contains(&root) {
            return None;
        }
        let source = owner.source_text.as_deref()?;
        // A function as written, or a class member inside a class.
        let returns_nothing =
            [("", ""), ("class Owner { ", " }")]
                .iter()
                .find_map(|(before, after)| {
                    let wrapped = format!("{before}{source}{after}");
                    parse_on_worker(&owner.file, &wrapped, |file, text, allocator| {
                        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
                        if parsed.panicked || !parsed.errors.is_empty() {
                            return None;
                        }
                        let mut returned = Returned::default();
                        returned.visit_program(&parsed.program);
                        returned.nothing
                    })
                    .ok()
                    .flatten()
                })?;
        returns_nothing.then_some(Self { field })
    }

    /// Whether `test` may see the field: its file names it, or holds text of
    /// whole values.
    pub(super) fn may_be_seen_by(
        &self,
        test: &TypeScriptTest,
        workspace_root: Option<&Path>,
    ) -> bool {
        let source = workspace_root.and_then(|root| read_source_text(&root.join(&test.file)));
        source.is_none_or(|source| {
            // An expected value from another file may hold the field.
            let imported = test.assertions.iter().any(|assertion| {
                assertion
                    .expected_value_or_variant
                    .iter()
                    .chain(&assertion.dynamic_expected_text)
                    .any(|expected| {
                        test.imports_in_file
                            .iter()
                            .any(|import| names(expected, &import.local))
                    })
            });
            imported || names(&source, &self.field) || source.contains("napshot")
        })
    }
}

fn names(text: &str, name: &str) -> bool {
    text.split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$')))
        .any(|word| word == name)
}

/// `x` and `field` of `x.field = value;` or `x.y.field = value;`.
fn written_field(parsed: &oxc_parser::ParserReturn<'_>) -> Option<(String, String)> {
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
        return None;
    };
    let Expression::AssignmentExpression(assignment) = &statement.expression else {
        return None;
    };
    let assignment: &AssignmentExpression<'_> = assignment;
    if assignment.operator != AssignmentOperator::Assign {
        return None;
    }
    let member = assignment.left.as_member_expression()?;
    let field = member.static_property_name()?.to_string();
    let mut object = member.object().get_inner_expression();
    while let Some(outer) = object.as_member_expression() {
        object = outer.object().get_inner_expression();
    }
    let Expression::Identifier(root) = object else {
        return None;
    };
    Some((root.name.to_string(), field))
}

/// Whether the outermost function returns nothing.
#[derive(Default)]
struct Returned {
    nothing: Option<bool>,
}

impl Returned {
    fn note_value(&mut self) {
        self.nothing = Some(false);
    }
}

impl<'a> Visit<'a> for Returned {
    fn visit_function(&mut self, function: &Function<'a>, _: ScopeFlags) {
        if self.nothing.is_none() {
            self.nothing = Some(!function.generator);
            if let Some(body) = &function.body {
                walk::walk_function_body(self, body);
            }
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if self.nothing.is_none() {
            self.nothing = Some(!arrow.expression);
            walk::walk_function_body(self, &arrow.body);
        }
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if self.nothing.is_none() {
            walk::walk_class(self, class);
        }
    }

    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if statement.argument.is_some() {
            self.note_value();
        }
    }

    fn visit_yield_expression(&mut self, _: &YieldExpression<'a>) {
        self.note_value();
    }
}
