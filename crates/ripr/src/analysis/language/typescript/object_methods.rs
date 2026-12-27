//! Methods of a module-level object literal (`const def = { code(a) { .. } }`)
//! as owners of their own (#21708).
//!
//! `def.code(3)` runs the method the way `Def.code(3)` runs a static method, so
//! each method is read as one. The constant stays the owner of every other
//! line, and of a method no test calls through it.

use std::collections::HashSet;
use std::path::Path;

use oxc_ast::ast::{
    AssignmentTarget, BindingPattern, Declaration, Expression, Function, ObjectExpression,
    ObjectProperty, ObjectPropertyKind, Program, PropertyKey, PropertyKind, SimpleAssignmentTarget,
    Statement, StaticMemberExpression, Super, TSType, ThisExpression, UnaryExpression,
    UnaryOperator, UpdateExpression, VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};

use super::owners::{
    default_exported_locals, extract_imports_from_statements, member_root_name,
    module_export_name_text, owner_from_function,
};
use super::paths::SourceText;
use super::types::TypeScriptOwner;
use crate::domain::OwnerKind;

/// The methods of every top-level `const` object literal of the file that
/// nothing in the file can replace.
pub(crate) fn object_method_owners(
    program: &Program<'_>,
    file: &Path,
    source: &str,
) -> Vec<TypeScriptOwner> {
    let constants: Vec<_> = program
        .body
        .iter()
        .filter_map(top_level_constants)
        .flat_map(|declaration| &declaration.declarations)
        .filter_map(|declarator| {
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let init = declarator.init.as_ref()?.get_inner_expression();
            let Expression::ObjectExpression(object) = init else {
                return None;
            };
            let methods = plain_methods(object)?;
            (!methods.is_empty()).then_some((id.name.as_str(), methods))
        })
        .collect();
    if constants.is_empty() || imports_itself(program, file) {
        return Vec::new();
    }
    let mut uses = Uses::default();
    uses.visit_program(program);
    let defaults = default_exported_locals(&program.body);
    let named = exported_by_name(program);
    let imports = extract_imports_from_statements(&program.body);
    let text = &SourceText::new(source);
    let mut owners = Vec::new();
    for (constant, methods) in constants {
        let by_default = defaults.contains(constant);
        let by_name = named.contains(constant);
        // Another value may be exported under the name of the constant.
        if uses.escaped.contains(constant) || uses.any_this_member || !(by_default || by_name) {
            continue;
        }
        for (name, property, function) in methods {
            if uses.this_members.contains(name) {
                continue;
            }
            let span = property.span;
            let Some(method_text) = source.get(span.start as usize..span.end as usize) else {
                continue;
            };
            let mut owner = owner_from_function(
                file,
                text,
                name,
                function,
                OwnerKind::ClassMethod,
                false,
                &imports,
            );
            owner.start_line = text.line_for_offset(span.start as usize);
            owner.end_line = text.line_for_offset(span.end as usize);
            owner.source_text = Some(method_text.to_string());
            owner.class_name = Some(constant.to_string());
            // The marker stops a named import from relating, so it is set
            // only where the default export is the one way out.
            owner.class_default_export = by_default && !by_name;
            owners.push(owner);
        }
    }
    owners
}

/// Whether the file loads a module named like itself: `me.def` is then `def`.
fn imports_itself(program: &Program<'_>, file: &Path) -> bool {
    let stem = file.file_stem().and_then(|stem| stem.to_str());
    program.body.iter().any(|statement| {
        let Statement::ImportDeclaration(import) = statement else {
            return false;
        };
        let loaded = import.source.value.as_str();
        let last = loaded.rsplit('/').next().unwrap_or(loaded);
        matches!(last, "" | "." | "..")
            || loaded.starts_with(['.', '#', '@', '~'])
                && Path::new(last).file_stem().and_then(|name| name.to_str()) == stem
    })
}

/// The constants of the file that are exported under their own name.
fn exported_by_name(program: &Program<'_>) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in &program.body {
        let Statement::ExportNamedDeclaration(export) = statement else {
            continue;
        };
        if export.source.is_some() {
            continue;
        }
        if let Some(Declaration::VariableDeclaration(declaration)) = &export.declaration {
            for declarator in &declaration.declarations {
                let bound = declarator.id.get_binding_identifiers();
                names.extend(bound.iter().map(|id| id.name.to_string()));
            }
        }
        for specifier in &export.specifiers {
            let local = module_export_name_text(&specifier.local);
            if local == module_export_name_text(&specifier.exported) {
                names.extend(local);
            }
        }
    }
    names
}

/// The method of `owners` whose lines hold `line`, when no other one shares
/// that line and it is not the line `container` starts on.
pub(crate) fn method_at<'o>(
    owners: &'o [TypeScriptOwner],
    container: &TypeScriptOwner,
    line: usize,
) -> Option<(usize, &'o TypeScriptOwner)> {
    let mut held = owners
        .iter()
        .enumerate()
        .filter(|(_, owner)| (owner.start_line..=owner.end_line).contains(&line));
    let (at, method) = held.next()?;
    let inside = method.class_name.as_deref() == Some(container.name.as_str())
        && container.start_line < method.start_line
        && method.end_line <= container.end_line;
    (inside && held.next().is_none()).then_some((at, method))
}

fn top_level_constants<'p, 'a>(
    statement: &'p Statement<'a>,
) -> Option<&'p VariableDeclaration<'a>> {
    let declaration = match statement {
        Statement::VariableDeclaration(declaration) => declaration,
        Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref()? {
            Declaration::VariableDeclaration(declaration) => declaration,
            _ => return None,
        },
        _ => return None,
    };
    (declaration.kind == VariableDeclarationKind::Const && !declaration.declare)
        .then_some(&**declaration)
}

type Method<'p, 'a> = (&'p str, &'p ObjectProperty<'a>, &'p Function<'a>);

/// The `name(..) { .. }` members of a literal in which each key is written
/// once. `None` for a key or a member that this reading cannot name.
fn plain_methods<'p, 'a>(object: &'p ObjectExpression<'a>) -> Option<Vec<Method<'p, 'a>>> {
    let mut keys = HashSet::new();
    let mut methods = Vec::new();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        let key = match &property.key {
            PropertyKey::StaticIdentifier(key) => key.name.as_str(),
            PropertyKey::StringLiteral(key) => key.value.as_str(),
            _ => return None,
        };
        if property.computed || key == "__proto__" || !keys.insert(key) {
            return None;
        }
        if let Expression::FunctionExpression(function) = &property.value
            && property.method
            && property.kind == PropertyKind::Init
            && !function.generator
            && function.body.is_some()
            && matches!(property.key, PropertyKey::StaticIdentifier(_))
        {
            methods.push((key, &**property, &**function));
        }
    }
    Some(methods)
}

/// Names that code of the file may use to replace a member: every use but a
/// member read and an export, and every member written through `this`.
#[derive(Default)]
struct Uses {
    escaped: HashSet<String>,
    this_members: HashSet<String>,
    any_this_member: bool,
}

impl Uses {
    fn write(&mut self, target: &Expression<'_>) {
        if let Some(root) = member_root_name(target) {
            self.escaped.insert(root.to_string());
        }
    }

    fn write_member(&mut self, object: &Expression<'_>, name: Option<&str>) {
        self.write(object);
        if matches!(object.get_inner_expression(), Expression::ThisExpression(_)) {
            match name {
                Some(name) => {
                    self.this_members.insert(name.to_string());
                }
                None => self.any_this_member = true,
            }
        }
    }

    fn write_target(&mut self, target: &SimpleAssignmentTarget<'_>) {
        match target {
            SimpleAssignmentTarget::StaticMemberExpression(member) => {
                self.write_member(&member.object, Some(member.property.name.as_str()));
            }
            SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                self.write_member(&member.object, None);
            }
            SimpleAssignmentTarget::AssignmentTargetIdentifier(_)
            | SimpleAssignmentTarget::PrivateFieldExpression(_) => {}
            // A write through a cast: which member it names is not read.
            _ => self.any_this_member = true,
        }
    }
}

impl<'a> Visit<'a> for Uses {
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        // `exports.def` is `def` under another name.
        self.any_this_member |= matches!(id.name.as_str(), "exports" | "module");
        self.escaped.insert(id.name.to_string());
    }

    fn visit_super(&mut self, _: &Super) {
        // `super.code = ..` writes on the object the method is called on.
        self.any_this_member = true;
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // `def.keyword`, `def.code(..)` and `this.limit` leave the object as
        // it is; `def.valueOf()` is the object again, and
        // `def.__defineGetter__(..)` replaces a member.
        let name = member.property.name.as_str();
        let leaves_object = match &member.object {
            Expression::Identifier(object) => !matches!(object.name.as_str(), "exports" | "module"),
            Expression::ThisExpression(_) => true,
            _ => false,
        };
        if name == "valueOf" || name.starts_with("__") || !leaves_object {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
        // Of an assignment, a pattern or a `for (def.code of ..)` head.
        match target.as_simple_assignment_target() {
            Some(simple) => self.write_target(simple),
            None => self.any_this_member = true,
        }
        walk::walk_assignment_target(self, target);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        self.write_target(&update.argument);
        walk::walk_update_expression(self, update);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            match unary.argument.get_inner_expression() {
                Expression::StaticMemberExpression(member) => {
                    self.write_member(&member.object, Some(member.property.name.as_str()));
                }
                _ => self.any_this_member = true,
            }
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        // `patch(this)`, `const self = this`, `this[key]`.
        self.any_this_member = true;
    }

    fn visit_export_default_declaration(
        &mut self,
        export: &oxc_ast::ast::ExportDefaultDeclaration<'a>,
    ) {
        let bare = export
            .declaration
            .as_expression()
            .is_some_and(|value| matches!(value, Expression::Identifier(_)));
        if !bare {
            walk::walk_export_default_declaration(self, export);
        }
    }

    fn visit_export_specifier(&mut self, _: &oxc_ast::ast::ExportSpecifier<'a>) {}

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}
