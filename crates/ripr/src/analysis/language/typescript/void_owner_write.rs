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
//! file names it, or where code that the module holds or loads reads it:
//! `expect((q.clear(), q.pending())).toBe(0)` with a `pending` that counts the
//! jobs that are not `gone`.

use super::setup_file_mocks::{join_normalized, module_file_candidates, parent_dir};
use super::then_handler_rejected::{is_external_package, module_loads};
use super::*;
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentExpression, AssignmentOperator, AssignmentTarget,
    AssignmentTargetProperty, BindingProperty, Class, Function, IdentifierReference,
    ObjectExpression, ObjectPropertyKind, PropertyKey, ReturnStatement, StaticMemberExpression,
    StringLiteral, YieldExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// The changed write of a function that hands nothing back.
pub(super) struct VoidOwnerWrite {
    field: String,
}

impl VoidOwnerWrite {
    /// `None` unless the changed line is one plain write to a field of an
    /// object that is neither `this` nor a parameter, the owner returns no
    /// value, and no code of its file, or of a module that file loads, reads
    /// the field.
    pub(super) fn read(
        line_text: &str,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<Self> {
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
        if !returns_nothing {
            return None;
        }
        (!loaded_code_reads(&owner.file, &field, alias_map, workspace_root?))
            .then_some(Self { field })
    }

    /// Whether `test` may see the field: its file names it, holds text of
    /// whole values, or loads another module of the workspace, which may read
    /// it.
    pub(super) fn may_be_seen_by(
        &self,
        test: &TypeScriptTest,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> bool {
        let loads_more = test.imports_in_file.iter().any(|import| {
            !matches!(
                import.source.as_str(),
                "vitest" | "@jest/globals" | "bun:test"
            ) && !is_external_package(&test.file, &import.source, alias_map, workspace_root)
                && !import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    alias_map,
                    workspace_root,
                )
        });
        if loads_more {
            return true;
        }
        let source = workspace_root.and_then(|root| read_source_text(&root.join(&test.file)));
        source.is_none_or(|source| names(&source, &self.field) || source.contains("napshot"))
    }
}

/// Whether the module `file`, or one it loads, directly or not, may read
/// `field`. A load that leads somewhere unknown counts as a reader.
fn loaded_code_reads(
    file: &Path,
    field: &str,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> bool {
    const MOST_MODULES: usize = 64;
    let mut seen = std::collections::BTreeSet::from([file.to_path_buf()]);
    let mut pending = vec![file.to_path_buf()];
    while let Some(file) = pending.pop() {
        let Some(source) = read_source_text(&root.join(&file)) else {
            return true;
        };
        if module_reads(&file, &source, field) {
            return true;
        }
        let Some(loads) = module_loads(&file, &source) else {
            return true;
        };
        if loads.opaque {
            return true;
        }
        for specifier in &loads.specifiers {
            if super::paths::is_relative_specifier(specifier) {
                let from = file.to_string_lossy().replace('\\', "/");
                let loaded = join_normalized(parent_dir(&from), specifier).and_then(|path| {
                    module_file_candidates(&path)
                        .into_iter()
                        .find(|candidate| root.join(candidate).is_file())
                });
                let Some(loaded) = loaded else {
                    return true;
                };
                if seen.insert(PathBuf::from(&loaded)) {
                    pending.push(PathBuf::from(loaded));
                }
            } else if !is_external_package(&file, specifier, alias_map, Some(root)) {
                return true;
            }
        }
        if seen.len() > MOST_MODULES {
            return true;
        }
    }
    false
}

/// Whether the code of one module reads `field`.
fn module_reads(file: &Path, source: &str, field: &str) -> bool {
    let name = field.to_string();
    let is_read = parse_on_worker(file, source, move |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return true;
        }
        let mut reads = FieldReads {
            field: &name,
            found: false,
        };
        reads.visit_program(&parsed.program);
        reads.found
    });
    !matches!(is_read, Ok(false))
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

/// Whether a module reads `field`, or hands on an object whole.
struct FieldReads<'f> {
    field: &'f str,
    found: bool,
}

impl FieldReads<'_> {
    fn note_key(&mut self, key: &PropertyKey<'_>) {
        self.found |= key.static_name().is_none_or(|name| name == self.field);
    }
}

impl<'a> Visit<'a> for FieldReads<'_> {
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.found |= member.property.name == self.field;
        walk::walk_static_member_expression(self, member);
    }

    /// `x.field = value` writes it.
    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if assignment.operator == AssignmentOperator::Assign
            && let AssignmentTarget::StaticMemberExpression(member) = &assignment.left
        {
            self.visit_expression(&member.object);
            self.visit_expression(&assignment.right);
        } else {
            walk::walk_assignment_expression(self, assignment);
        }
    }

    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        self.note_key(&property.key);
        walk::walk_binding_property(self, property);
    }

    fn visit_assignment_target_property(&mut self, property: &AssignmentTargetProperty<'a>) {
        match property {
            AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(property) => {
                self.found |= property.binding.name == self.field;
            }
            AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                self.note_key(&property.name);
            }
        }
        walk::walk_assignment_target_property(self, property);
    }

    fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
        self.found |= text.value == self.field;
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        self.found |= object
            .properties
            .iter()
            .any(|property| matches!(property, ObjectPropertyKind::SpreadProperty(_)));
        walk::walk_object_expression(self, object);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.found |= matches!(name.name.as_str(), "JSON" | "Object" | "structuredClone");
    }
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
