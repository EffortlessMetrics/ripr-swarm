//! Call sites inside a test registration. The CommonJS accessor may be
//! assigned to a local first, as in SWR's web-preset tests.
use super::*;
use oxc_ast::ast::{AssignmentExpression, AssignmentOperator, AssignmentTarget, BindingIdentifier};
use oxc_ast_visit::{Visit, walk};
use std::collections::HashSet;

pub(super) struct Read {
    pub source: String,
    pub object: String,
    pub key: String,
    pub line: usize,
    pub registration: usize,
    pub title: Option<String>,
    receiver: String,
    local: Option<String>,
    start: u32,
    registration_offset: u32,
}

pub(super) fn test_reads(file: &Path, source: &str) -> Vec<Read> {
    parse_on_worker(file, source, |file, source, allocator| {
        let tree = Parser::new(allocator, source, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return Vec::new();
        }
        let mut reader = Reader {
            source: SourceText::new(source),
            imports: extract_imports_for_test_file(&tree.program.body),
            registration: None,
            reads: Vec::new(),
            bindings: HashMap::new(),
            registration_bindings: HashMap::new(),
            mocks: HashSet::new(),
            replaced_members: HashSet::new(),
            calls: HashMap::new(),
            writes: HashMap::new(),
            registrations: HashMap::new(),
        };
        reader.visit_program(&tree.program);
        reader.reads.retain(|read| {
            let bindings = reader.bindings.get(&read.receiver).copied().unwrap_or(0);
            let Some((runner, _, _)) = reader.registrations.get(&read.registration_offset) else {
                return false;
            };
            let runner_bindings = reader.bindings.get(runner).copied().unwrap_or(0);
            let known_runner = reader.imports.iter().any(|i| {
                i.local == *runner
                    && i.imported.as_ref() == Some(runner)
                    && matches!(i.source.as_str(), "@jest/globals" | "vitest" | "node:test")
            });
            runner_bindings == usize::from(known_runner)
                && !reader.mocks.contains(&read.source)
                && !reader.replaced_members.contains(&(
                    read.source.clone(),
                    read.object.clone(),
                    read.key.clone(),
                ))
                && bindings == usize::from(read.receiver != "require")
                && read.local.as_ref().is_none_or(|name| {
                    let key = (read.registration_offset, name.clone());
                    let next_write = reader
                        .writes
                        .get(&key)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|w| *w > read.start)
                        .min()
                        .unwrap_or(u32::MAX);
                    local_binding_is_unique(
                        &reader.bindings,
                        &reader.registration_bindings,
                        read.registration_offset,
                        name,
                    ) && reader.calls.get(&key).is_some_and(|calls| {
                        calls
                            .iter()
                            .any(|&pos| read.start < pos && pos < next_write)
                    })
                })
        });
        reader.reads
    })
    .unwrap_or_default()
}

/// The local alias resolves to exactly one declaration from inside
/// `registration`: one in the callback and none outside every
/// registration, or none in the callback and one outside every
/// registration. Declarations in sibling registrations are out of scope.
/// A declaration in a nested helper function counts as outside, which
/// only drops links.
fn local_binding_is_unique(
    bindings: &HashMap<String, usize>,
    registration_bindings: &HashMap<(u32, String), usize>,
    registration: u32,
    name: &str,
) -> bool {
    let total = bindings.get(name).copied().unwrap_or(0);
    let in_registrations: usize = registration_bindings
        .iter()
        .filter(|((_, local), _)| local == name)
        .map(|(_, count)| *count)
        .sum();
    let outside = total.saturating_sub(in_registrations);
    let own = registration_bindings
        .get(&(registration, name.to_owned()))
        .copied()
        .unwrap_or(0);
    matches!((own, outside), (1, 0) | (0, 1))
}

struct Reader<'s> {
    source: SourceText<'s>,
    imports: Vec<TypeScriptImport>,
    registration: Option<u32>,
    reads: Vec<Read>,
    bindings: HashMap<String, usize>,
    /// Declarations made directly in a registration callback, keyed by
    /// registration. Sibling tests declaring the same local name do not
    /// shadow each other.
    registration_bindings: HashMap<(u32, String), usize>,
    mocks: HashSet<String>,
    calls: HashMap<(u32, String), Vec<u32>>,
    writes: HashMap<(u32, String), Vec<u32>>,
    replaced_members: HashSet<(String, String, String)>,
    registrations: HashMap<u32, (String, u32, Option<String>)>,
}
impl Reader<'_> {
    fn member_read(&mut self, member: &StaticMemberExpression<'_>, local: Option<&str>) {
        let Some(registration) = self.registration else {
            return;
        };
        let Some((path, object, receiver)) = self.imported_object(member) else {
            return;
        };
        self.reads.push(Read {
            source: path.into(),
            object: object.into(),
            key: member.property.name.to_string(),
            title: self
                .registrations
                .get(&registration)
                .and_then(|(_, _, title)| title.clone()),
            registration_offset: registration,
            registration: self.source.line_for_offset(registration as usize),
            line: self.source.line_for_offset(member.span.start as usize),
            receiver: receiver.into(),
            start: member.span.start,
            local: local.map(str::to_owned),
        });
    }
    fn imported_object<'s>(
        &'s self,
        member: &'s StaticMemberExpression<'_>,
    ) -> Option<(&'s str, &'s str, &'s str)> {
        if member.optional {
            return None;
        }
        let (path, object, receiver) = match member.object.without_parentheses() {
            Expression::Identifier(id) => {
                let import = self
                    .imports
                    .iter()
                    .find(|i| !i.namespace && i.local == id.name.as_str())?;
                let object = import.imported.as_deref()?;
                (import.source.as_str(), object, id.name.as_str())
            }
            Expression::StaticMemberExpression(object) if !object.optional => {
                let Expression::CallExpression(call) = &object.object else {
                    return None;
                };
                let [Argument::StringLiteral(path)] = call.arguments.as_slice() else {
                    return None;
                };
                if !call.callee.is_specific_id("require") || call.optional {
                    return None;
                }
                (
                    path.value.as_str(),
                    object.property.name.as_str(),
                    "require",
                )
            }
            _ => return None,
        };
        Some((path, object, receiver))
    }
}
impl<'a> Visit<'a> for Reader<'_> {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        *self.bindings.entry(id.name.to_string()).or_default() += 1;
        if let Some(registration) = self.registration {
            *self
                .registration_bindings
                .entry((registration, id.name.to_string()))
                .or_default() += 1;
        }
    }
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let previous = self.registration;
        if (call.callee.is_specific_id("it") || call.callee.is_specific_id("test"))
            && let [
                Argument::StringLiteral(_) | Argument::TemplateLiteral(_),
                callback,
                ..,
            ] = call.arguments.as_slice()
            && let Some(body) = match callback {
                Argument::ArrowFunctionExpression(f) => Some(&*f.body),
                Argument::FunctionExpression(f) => f.body.as_deref(),
                _ => None,
            }
        {
            let runner = if call.callee.is_specific_id("it") {
                "it"
            } else {
                "test"
            };
            self.registration = Some(call.span.start);
            self.registrations.insert(
                call.span.start,
                (
                    runner.to_owned(),
                    body.span.start,
                    match &call.arguments[0] {
                        Argument::StringLiteral(title) => Some(title.value.to_string()),
                        _ => None,
                    },
                ),
            );
            self.visit_argument(callback);
            self.registration = previous;
            return;
        } else if let Some(registration) = self.registration {
            match call.callee.without_parentheses() {
                Expression::StaticMemberExpression(member) => self.member_read(member, None),
                Expression::Identifier(id) => {
                    self.calls
                        .entry((registration, id.name.to_string()))
                        .or_default()
                        .push(call.span.start);
                }
                _ => {}
            }
        }
        if let Expression::StaticMemberExpression(member) = &call.callee
            && ["jest", "vi", "vitest"]
                .iter()
                .any(|runner| member.object.is_specific_id(runner))
            && matches!(
                member.property.name.as_str(),
                "mock" | "doMock" | "setMock" | "unstable_mockModule"
            )
            && let Some(Argument::StringLiteral(path)) = call.arguments.first()
        {
            self.mocks.insert(path.value.to_string());
        }
        walk::walk_call_expression(self, call);
        self.registration = previous;
    }
    fn visit_function_body(&mut self, body: &oxc_ast::ast::FunctionBody<'a>) {
        let previous = self.registration;
        if previous
            .and_then(|r| self.registrations.get(&r))
            .is_some_and(|(_, start, _)| body.span.start != *start)
        {
            self.registration = None;
        }
        walk::walk_function_body(self, body);
        self.registration = previous;
    }

    fn visit_assignment_expression(&mut self, expr: &AssignmentExpression<'a>) {
        if let Some(registration) = self.registration
            && let AssignmentTarget::AssignmentTargetIdentifier(id) = &expr.left
        {
            self.writes
                .entry((registration, id.name.to_string()))
                .or_default()
                .push(expr.span.start);
            if expr.operator == AssignmentOperator::Assign
                && let Expression::StaticMemberExpression(member) = expr.right.without_parentheses()
            {
                self.member_read(member, Some(id.name.as_str()));
            }
        }
        if let AssignmentTarget::StaticMemberExpression(member) = &expr.left
            && let Some((source, object, _)) = self.imported_object(member)
        {
            self.replaced_members.insert((
                source.to_owned(),
                object.to_owned(),
                member.property.name.to_string(),
            ));
        }
        walk::walk_assignment_expression(self, expr);
    }
    fn visit_variable_declarator(&mut self, var: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &var.id
            && let Some(Expression::StaticMemberExpression(member)) = &var.init
        {
            self.member_read(member, Some(id.name.as_str()));
        }
        walk::walk_variable_declarator(self, var);
    }
}
