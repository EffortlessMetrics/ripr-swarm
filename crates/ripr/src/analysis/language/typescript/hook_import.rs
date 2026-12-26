//! #21253: a test file's `let Panel;` that is only ever assigned one literal
//! dynamic import (`beforeEach(async () => { ({ Panel } = await
//! import('../Panel')) })`) holds that module's export wherever a test reads
//! it, so `Panel()` and `<Panel />` reach it as after a static import. The
//! `require()` twin is [`super::hook_require`].

use super::TypeScriptImport;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use std::collections::BTreeMap;

/// The import each such name stands for. Every write of the name must load
/// the same member of the same module, and its declaration must be the only
/// binding of the name in the file: a second one (a parameter, an inner
/// declaration) could receive the write instead.
pub(super) fn hook_assigned_imports(statements: &[Statement<'_>]) -> Vec<TypeScriptImport> {
    let mut scan = Scan::default();
    for statement in statements {
        scan.visit_statement(statement);
    }
    scan.names
        .into_iter()
        .filter_map(|(local, name)| {
            let (source, imported) = name.loaded?;
            (name.unassigned == 1 && name.bindings == 1 && !name.refused).then(|| {
                TypeScriptImport {
                    source,
                    namespace: imported.is_none(),
                    imported,
                    local,
                }
            })
        })
        .collect()
}

#[derive(Default)]
struct Name {
    /// `let name;` declarations without an initializer.
    unassigned: usize,
    /// Every binding of the name, those included.
    bindings: usize,
    /// The module and the member its writes load; `None` is the namespace.
    loaded: Option<(String, Option<String>)>,
    refused: bool,
}

#[derive(Default)]
struct Scan {
    names: BTreeMap<String, Name>,
    /// Inside a target written through a type wrapper, `(x as T) = v`.
    wrapped: bool,
}

impl Scan {
    fn name(&mut self, name: &str) -> &mut Name {
        self.names.entry(name.to_string()).or_default()
    }

    fn load(&mut self, name: &str, source: &str, member: Option<&str>) {
        let load = (source.to_string(), member.map(str::to_string));
        let name = self.name(name);
        name.refused |= name.loaded.as_ref().is_some_and(|known| *known != load);
        name.loaded = Some(load);
    }

    /// Records an assignment that only loads modules; `false` leaves it to
    /// the walk, which refuses every name it writes.
    fn loads(&mut self, assignment: &AssignmentExpression<'_>) -> bool {
        if assignment.operator != AssignmentOperator::Assign {
            return false;
        }
        let value = assignment.right.get_inner_expression();
        match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(target) => {
                let (module, member) = match value {
                    Expression::StaticMemberExpression(member) if !member.optional => (
                        member.object.get_inner_expression(),
                        Some(member.property.name.as_str()),
                    ),
                    whole => (whole, None),
                };
                let Some(source) = awaited_literal_import(module) else {
                    return false;
                };
                self.load(target.name.as_str(), source, member);
                true
            }
            AssignmentTarget::ObjectAssignmentTarget(pattern) => {
                let Some(source) = awaited_literal_import(value) else {
                    return false;
                };
                let picked: Option<Vec<(&str, &str)>> =
                    pattern.properties.iter().map(picked_member).collect();
                let Some(picked) = picked.filter(|_| pattern.rest.is_none()) else {
                    return false;
                };
                for (local, member) in picked {
                    self.load(local, source, Some(member));
                }
                true
            }
            _ => false,
        }
    }
}

/// The local and the export of `{ Panel }` or `{ Panel: local }`, without a
/// default value.
fn picked_member<'a>(property: &'a AssignmentTargetProperty<'a>) -> Option<(&'a str, &'a str)> {
    match property {
        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(short) => {
            let name = short.binding.name.as_str();
            short.init.is_none().then_some((name, name))
        }
        AssignmentTargetProperty::AssignmentTargetPropertyProperty(renamed) => {
            let AssignmentTargetMaybeDefault::AssignmentTargetIdentifier(local) = &renamed.binding
            else {
                return None;
            };
            let PropertyKey::StaticIdentifier(member) = &renamed.name else {
                return None;
            };
            (!renamed.computed).then_some((local.name.as_str(), member.name.as_str()))
        }
    }
}

fn awaited_literal_import<'a>(expression: &'a Expression<'a>) -> Option<&'a str> {
    let Expression::AwaitExpression(awaited) = expression else {
        return None;
    };
    let Expression::ImportExpression(import) = awaited.argument.get_inner_expression() else {
        return None;
    };
    let Expression::StringLiteral(source) = &import.source else {
        return None;
    };
    (import.options.is_none() && import.phase.is_none()).then_some(source.value.as_str())
}

impl<'a> Visit<'a> for Scan {
    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        if declaration.kind == VariableDeclarationKind::Let && !declaration.declare {
            for declarator in &declaration.declarations {
                if let (BindingPattern::BindingIdentifier(id), None) =
                    (&declarator.id, &declarator.init)
                {
                    self.name(id.name.as_str()).unassigned += 1;
                }
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_for_statement_left(&mut self, left: &ForStatementLeft<'a>) {
        if let ForStatementLeft::VariableDeclaration(declaration) = left {
            for id in declaration
                .declarations
                .iter()
                .flat_map(|declarator| declarator.id.get_binding_identifiers())
            {
                self.name(id.name.as_str()).refused = true;
            }
        }
        walk::walk_for_statement_left(self, left);
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.name(id.name.as_str()).bindings += 1;
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if self.loads(assignment) {
            self.visit_expression(&assignment.right);
        } else {
            walk::walk_assignment_expression(self, assignment);
        }
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        let outer = self.wrapped;
        match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                self.name(id.name.as_str()).refused = true;
            }
            SimpleAssignmentTarget::TSAsExpression(_)
            | SimpleAssignmentTarget::TSSatisfiesExpression(_)
            | SimpleAssignmentTarget::TSNonNullExpression(_)
            | SimpleAssignmentTarget::TSTypeAssertion(_) => self.wrapped = true,
            _ => {}
        }
        walk::walk_simple_assignment_target(self, target);
        self.wrapped = outer;
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.name(property.binding.name.as_str()).refused = true;
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        if self.wrapped {
            self.name(id.name.as_str()).refused = true;
        }
    }
}
