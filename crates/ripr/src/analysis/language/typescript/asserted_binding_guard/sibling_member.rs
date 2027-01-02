//! An assertion that reads another member of the changed object (#20426).
//!
//! With `export const api = { add(..) {..}, sub(..) {..} }` the owner of an
//! edit inside `add` is the whole object, so `expect(api.sub(3, 2)).toBe(1)`
//! looked like a call of the changed code. [`SiblingMembers`] finds the
//! member that holds the changed line and the members of the same object that
//! share nothing with it: no `this`, no use of the object, and no name of the
//! file that the changed member also uses, directly or through another
//! declaration. Only those can be told apart from the edit. A counter, a
//! cache, an import or a helper both members use keeps the reading. A member
//! that holds no function belongs to [`super::super::constant_key_guard`].

use super::*;
use oxc_ast::ast::{Declaration, ExportDefaultDeclarationKind, ObjectExpression};
use std::collections::BTreeSet;

/// The members a change of one member cannot reach, each as the path from
/// the object (`["sub"]`, `["x", "sub"]`).
#[derive(Debug, Default)]
pub(super) struct SiblingMembers {
    /// The path of the member that holds the changed line.
    pub(super) changed: Vec<String>,
    unreached: Vec<Vec<String>>,
}

impl SiblingMembers {
    /// Whether `path`, or the member it reads into, is one of them.
    pub(super) fn holds(&self, path: &[String]) -> bool {
        self.unreached.iter().any(|member| path.starts_with(member))
    }

    /// Reads `source`, the owner's file, for the object `owner` and the byte
    /// range of the changed line.
    pub(super) fn read(
        file: &Path,
        source: &str,
        owner: &str,
        start: usize,
        end: usize,
    ) -> Option<Self> {
        let owner = owner.to_string();
        parse_on_worker(file, source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let program = parsed.program;
            let uses = top_level_uses(&program);
            let mut object = object_of(&program, &owner)?;
            let mut members = Self::default();
            loop {
                let mut inner = None;
                let mut changed = None;
                let mut siblings = Vec::new();
                for property in &object.properties {
                    // A spread can bring any member in.
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return None;
                    };
                    let name = match &property.key {
                        PropertyKey::StaticIdentifier(name) if !property.computed => {
                            name.name.to_string()
                        }
                        PropertyKey::StringLiteral(name) => name.value.to_string(),
                        _ => return None,
                    };
                    let span = property.span;
                    if (span.start as usize) < end && start < span.end as usize {
                        // One member holds the change.
                        if changed.is_some() {
                            return None;
                        }
                        changed = Some((name, reached(&property.value, &owner, &uses)));
                        inner = match unwrapped(&property.value) {
                            Expression::ObjectExpression(object)
                                if (object.span.start as usize) < start
                                    && end < object.span.end as usize =>
                            {
                                Some(object)
                            }
                            _ => None,
                        };
                    } else {
                        let data = !matches!(
                            unwrapped(&property.value),
                            Expression::FunctionExpression(_)
                                | Expression::ArrowFunctionExpression(_)
                        );
                        siblings.push((name, data, reached(&property.value, &owner, &uses)));
                    }
                }
                let (name, changed) = changed?;
                let prefix = members.changed.clone();
                for (sibling, data, reads) in siblings {
                    // A changed member that uses `this` can write a plain
                    // field; a function that does not use it stays apart.
                    let apart = reads.holds_function
                        && !reads.whole
                        && !(data && changed.whole)
                        && !changed.writes_object
                        && sibling != name
                        && reads.names.is_disjoint(&changed.names);
                    if apart {
                        let mut path = prefix.clone();
                        path.push(sibling);
                        members.unreached.push(path);
                    }
                }
                members.changed.push(name);
                match inner {
                    Some(next) => object = next,
                    None => return Some(members),
                }
            }
        })
        .ok()
        .flatten()
    }
}

/// `const api = { .. }`, also inside `Object.freeze(..)` or a type wrapper.
fn object_of<'e, 'a>(
    program: &'e oxc_ast::ast::Program<'a>,
    owner: &str,
) -> Option<&'e ObjectExpression<'a>> {
    let mut declared = None;
    for statement in &program.body {
        let declaration = match statement {
            Statement::VariableDeclaration(declaration) => declaration,
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::VariableDeclaration(declaration)) => declaration,
                _ => continue,
            },
            _ => continue,
        };
        for declarator in &declaration.declarations {
            if matches!(&declarator.id, BindingPattern::BindingIdentifier(name) if name.name == owner)
            {
                if declared.is_some() {
                    return None;
                }
                declared = declarator.init.as_ref();
            }
        }
    }
    let mut value = unwrapped(declared?);
    if let Expression::CallExpression(call) = value
        && matches!(unwrapped(&call.callee), Expression::StaticMemberExpression(member)
            if member.property.name == "freeze"
                && matches!(&member.object, Expression::Identifier(object) if object.name == "Object"))
    {
        value = unwrapped(call.arguments.first()?.as_expression()?);
    }
    match value {
        Expression::ObjectExpression(object) => Some(object),
        _ => None,
    }
}

/// What a member can read or change outside itself.
#[derive(Clone, Default)]
struct Reached {
    /// Names of the file or the platform, helpers followed.
    names: BTreeSet<String>,
    /// Uses `this`, `super` or the object by name.
    whole: bool,
    /// Assigns a member of the object that holds a function.
    writes_object: bool,
    /// Holds a function or a class.
    holds_function: bool,
}

/// The names each top-level declaration of the file uses.
type Uses = HashMap<String, BTreeSet<String>>;

fn reached(value: &Expression<'_>, owner: &str, uses: &Uses) -> Reached {
    let mut names = NamesUsed::default();
    names.visit_expression(value);
    let mut reached = Reached {
        whole: names.this,
        writes_object: names.assigns_this_function,
        holds_function: names.holds_function,
        names: BTreeSet::new(),
    };
    let mut open: Vec<String> = names.free().collect();
    while let Some(name) = open.pop() {
        if name == owner {
            reached.whole = true;
            continue;
        }
        if STEADY_GLOBALS.contains(&name.as_str()) || !reached.names.insert(name.clone()) {
            continue;
        }
        open.extend(uses.get(&name).into_iter().flatten().cloned());
    }
    reached
}

fn top_level_uses(program: &oxc_ast::ast::Program<'_>) -> Uses {
    let mut uses = Uses::new();
    for statement in &program.body {
        let mut names = NamesUsed::default();
        let mut declared = Vec::new();
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::FunctionDeclaration(function) =
                    &export.declaration
                    && let Some(id) = &function.id
                {
                    names.visit_function(function, ScopeFlags::Function);
                    uses.insert(id.name.to_string(), names.free().collect());
                }
                continue;
            }
            other => other.as_declaration(),
        };
        match declaration {
            Some(Declaration::VariableDeclaration(variables)) => {
                for declarator in &variables.declarations {
                    plain_pattern_names(&declarator.id, &mut declared);
                    if let Some(init) = &declarator.init {
                        names.visit_expression(init);
                    }
                }
            }
            Some(Declaration::FunctionDeclaration(function)) => {
                if let Some(id) = &function.id {
                    declared.push(id.name.to_string());
                }
                names.visit_function(function, ScopeFlags::Function);
            }
            Some(Declaration::ClassDeclaration(class)) => {
                if let Some(id) = &class.id {
                    declared.push(id.name.to_string());
                }
                names.visit_class(class);
            }
            _ => continue,
        }
        let free: BTreeSet<String> = names.free().collect();
        for name in declared {
            uses.entry(name).or_default().extend(free.iter().cloned());
        }
    }
    uses
}

#[derive(Default)]
struct NamesUsed {
    declared: HashSet<String>,
    used: Vec<String>,
    this: bool,
    assigns_this_function: bool,
    holds_function: bool,
}

impl NamesUsed {
    /// A name also declared inside is taken for that declaration.
    fn free(&self) -> impl Iterator<Item = String> + '_ {
        self.used
            .iter()
            .filter(|name| !self.declared.contains(*name))
            .cloned()
    }
}

impl<'a> Visit<'a> for NamesUsed {
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_function(&mut self, function: &oxc_ast::ast::Function<'a>, flags: ScopeFlags) {
        self.holds_function = true;
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(
        &mut self,
        function: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        self.holds_function = true;
        walk::walk_arrow_function_expression(self, function);
    }

    fn visit_class(&mut self, class: &oxc_ast::ast::Class<'a>) {
        self.holds_function = true;
        walk::walk_class(self, class);
    }

    fn visit_binding_identifier(&mut self, name: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.declared.insert(name.name.to_string());
    }

    fn visit_identifier_reference(&mut self, name: &oxc_ast::ast::IdentifierReference<'a>) {
        self.used.push(name.name.to_string());
    }

    fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
        self.this = true;
    }

    fn visit_super(&mut self, _: &oxc_ast::ast::Super) {
        self.this = true;
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        // `this.sub = () => ..` replaces a sibling function.
        self.assigns_this_function |= assignment.left.as_member_expression().is_some()
            && matches!(
                unwrapped(&assignment.right),
                Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_)
            );
        walk::walk_assignment_expression(self, assignment);
    }
}
