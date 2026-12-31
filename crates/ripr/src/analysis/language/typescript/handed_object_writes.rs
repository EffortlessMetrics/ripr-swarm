//! Members an imported helper replaces on the object a test hands it (#23001,
//! RIPR-SPEC-0243).
//!
//! ```ts
//! // test/patch.ts
//! export function patch(c: any) {
//!   c.total = () => 2;
//! }
//! // test/cart.test.ts
//! patch(cart);
//! expect(cart.total()).toBe(2);
//! ```
//!
//! The asserted call runs the helper's function, never the changed method. A
//! helper written in the test file is read with that file's text; this pass
//! reads one that the file imports. It adds the member names to
//! `TypeScriptTest::member_replacements_in_file`, so the method-replacement
//! guard refuses the relation exactly as for a write in the test file, and it
//! can only withhold a relation.
//!
//! Read in the helper, on a parameter, an alias or a cast of one, or a member
//! below it: an assignment to a member, `Object.assign`, `defineProperty`,
//! `defineProperties`, `Reflect.set`, and a stub or spy call. A key or a source
//! object that is a parameter too is read at the call. A spy that is a
//! statement of its own leaves the method running and does not count.
//!
//! The helper is found through the import, up to [`MAX_HOPS`] re-exports, and
//! one that hands its parameter on is followed as many calls. Only files that
//! the run read are looked at. A helper reached as a member of an exported
//! object or a class, and a parameter taken apart by a pattern, are not read.

use super::method_replacement_guard::REPLACEMENT_CALLS;
use super::offpath_mocks::{Edge, ModuleGraph, ModuleGraphInputs};
use super::owners::extract_imports_for_test_file;
use super::parse::parse_on_worker;
use super::paths::normalized_path;
use super::related_tests::is_javascript_identifier_char;
use super::source_type_for;
use super::tests_extract::MEMBER_REPLACEMENT_PROTOTYPE;
use super::types::{Shared, TypeScriptImport, TypeScriptOwner, TypeScriptTest};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

/// Re-exports followed to a helper, and calls followed from it.
const MAX_HOPS: usize = 4;

const DEFAULT: &str = "default";

/// What a helper file must hold to replace a member it is told by the call.
const WRITES: [&str; 6] = [
    "assign",
    "defineProperty",
    "defineProperties",
    "Reflect.set",
    "spyOn",
    "] =",
];

/// An argument of a call.
#[derive(Clone, Debug)]
enum Handed {
    /// The parameter of the function around the call.
    Parameter(usize),
    /// An object literal: its keys, or `None` when one cannot be named.
    Object(Option<Vec<String>>),
    Text(String),
    /// Another literal or a function: no object a class method is called on.
    Literal,
    Unknown,
}

impl Handed {
    fn may_be_instance(&self) -> bool {
        matches!(self, Self::Unknown)
    }
}

/// The member a write replaces.
#[derive(Clone, Debug)]
enum Member {
    Named(String),
    /// The parameter holds the key.
    Key(usize),
    /// The parameter holds an object whose keys are written.
    KeysOf(usize),
    Any,
}

/// `callee(..)` or `object.callee(..)`.
#[derive(Clone, Debug)]
struct Call {
    object: Option<String>,
    callee: String,
    arguments: Vec<Handed>,
}

#[derive(Debug, Default)]
struct Helper {
    writes: Vec<(usize, Member)>,
    calls: Vec<Call>,
}

#[derive(Debug)]
enum Export {
    Local(String),
    From { source: String, name: String },
}

#[derive(Debug, Default)]
struct Module {
    helpers: HashMap<String, Helper>,
    exports: HashMap<String, Export>,
    stars: Vec<String>,
    imports: Vec<TypeScriptImport>,
}

/// Adds the members that an imported helper replaces on an object it is handed
/// to `member_replacements_in_file` of the file's tests.
pub(crate) fn apply_handed_object_writes(
    inputs: &ModuleGraphInputs<'_>,
    owners: &[TypeScriptOwner],
    changed_paths: &[String],
    tests: &mut [TypeScriptTest],
) {
    let mut methods: BTreeSet<&str> = BTreeSet::new();
    let mut declaring: BTreeSet<String> = BTreeSet::new();
    for owner in owners.iter().filter(|owner| owner.class_name.is_some()) {
        let file = normalized_path(&owner.file);
        if changed_paths.contains(&file) {
            methods.insert(&owner.name);
            declaring.insert(file);
        }
    }
    if methods.is_empty() || tests.is_empty() {
        return;
    }
    let mut finder = Finder {
        graph: ModuleGraph::new(inputs),
        methods,
        declaring,
        modules: HashMap::new(),
    };
    // Tests of one file are contiguous and share one list.
    let mut start = 0;
    while start < tests.len() {
        let end = tests[start..]
            .iter()
            .position(|test| test.file != tests[start].file)
            .map_or(tests.len(), |offset| start + offset);
        let written = finder.written_for(&tests[start]);
        if !written.is_empty() {
            let mut merged = tests[start].member_replacements_in_file.to_vec();
            merged.extend(written.iter().cloned());
            merged.sort();
            merged.dedup();
            let merged: Shared<String> = merged.into();
            // A harmless spy of the test file no longer speaks for the member.
            let harmless = tests[start].harmless_spies_in_file.iter();
            let harmless: Vec<String> = harmless
                .filter(|name| !written.contains(*name))
                .cloned()
                .collect();
            let harmless: Shared<String> = harmless.into();
            for test in &mut tests[start..end] {
                test.member_replacements_in_file = merged.clone();
                test.harmless_spies_in_file = harmless.clone();
            }
        }
        start = end;
    }
}

struct Finder<'a> {
    graph: ModuleGraph<'a>,
    /// The class methods of the changed files.
    methods: BTreeSet<&'a str>,
    /// The files that declare them.
    declaring: BTreeSet<String>,
    modules: HashMap<String, Option<Rc<Module>>>,
}

impl Finder<'_> {
    fn written_for(&mut self, test: &TypeScriptTest) -> BTreeSet<String> {
        let mut written = BTreeSet::new();
        let Some(source) = self.graph.inputs.sources.get(&test.file) else {
            return written;
        };
        if !self.methods.iter().any(|name| names(source, name)) {
            return written;
        }
        let imports = &test.imports_in_file;
        let helper =
            |import: &TypeScriptImport| match self.graph.resolve(&test.file, &import.source) {
                Edge::Module(module) => self.may_write(&module),
                _ => false,
            };
        if !imports.iter().any(helper) {
            return written;
        }
        for call in calls_of(&test.file, source) {
            self.follow(&test.file, imports, &call, &mut written, 0);
        }
        written
    }

    /// Whether the text of `module` can replace a member, or lead to a file
    /// that does.
    fn may_write(&self, module: &str) -> bool {
        let Some((file, source)) = self.graph.module(module) else {
            return false;
        };
        !self.declaring.contains(&normalized_path(file))
            && (WRITES.iter().any(|word| source.contains(word))
                || source.contains("export *")
                || source.contains("export {")
                || self.methods.iter().any(|name| names(source, name)))
    }

    /// The members that `call`, written in `file`, replaces on what it hands
    /// over.
    fn follow(
        &mut self,
        file: &Path,
        imports: &[TypeScriptImport],
        call: &Call,
        written: &mut BTreeSet<String>,
        hop: usize,
    ) {
        if hop >= MAX_HOPS || !call.arguments.iter().any(Handed::may_be_instance) {
            return;
        }
        let local = call.object.as_ref().unwrap_or(&call.callee);
        let Some(import) = imports.iter().find(|import| import.local == *local) else {
            return;
        };
        let name = match (&call.object, import.imported.as_deref()) {
            (Some(_), _) if import.namespace => call.callee.as_str(),
            (Some(_), _) => return,
            (None, name) => name.unwrap_or(DEFAULT),
        };
        let Edge::Module(target) = self.graph.resolve(file, &import.source) else {
            return;
        };
        if let Some((module, helper)) = self.exported(&target, name, 0) {
            self.run(&module, &helper, &call.arguments, written, hop + 1);
        }
    }

    /// The module and the local name behind the export `name` of `module`.
    fn exported(&mut self, module: &str, name: &str, hop: usize) -> Option<(String, String)> {
        if hop >= MAX_HOPS {
            return None;
        }
        let facts = self.read(module)?;
        let (file, _) = self.graph.module(module)?;
        match facts.exports.get(name) {
            Some(Export::Local(local)) => Some((module.to_string(), local.clone())),
            Some(Export::From { source, name }) => match self.graph.resolve(file, source) {
                Edge::Module(next) => self.exported(&next, name, hop + 1),
                _ => None,
            },
            None => facts
                .stars
                .iter()
                .find_map(|source| match self.graph.resolve(file, source) {
                    Edge::Module(next) => self.exported(&next, name, hop + 1),
                    _ => None,
                }),
        }
    }

    fn read(&mut self, module: &str) -> Option<Rc<Module>> {
        if let Some(known) = self.modules.get(module) {
            return known.clone();
        }
        let facts = self
            .may_write(module)
            .then(|| self.graph.module(module))
            .flatten()
            .and_then(|(file, source)| module_of(file, source))
            .map(Rc::new);
        self.modules.insert(module.to_string(), facts.clone());
        facts
    }

    /// Adds what the helper `name` of `module` replaces on `handed`.
    fn run(
        &mut self,
        module: &str,
        name: &str,
        handed: &[Handed],
        written: &mut BTreeSet<String>,
        hop: usize,
    ) {
        let Some(facts) = self.read(module) else {
            return;
        };
        let Some(helper) = facts.helpers.get(name) else {
            // `import { patch } from './patch'; export { patch };`
            let import = facts.imports.iter().find(|import| import.local == name);
            if let (Some(import), Some((file, _))) = (import, self.graph.module(module)) {
                let call = Call {
                    object: None,
                    callee: import.local.clone(),
                    arguments: handed.to_vec(),
                };
                self.follow(file, &facts.imports, &call, written, hop);
            }
            return;
        };
        for (target, member) in &helper.writes {
            if !handed.get(*target).is_some_and(Handed::may_be_instance) {
                continue;
            }
            match member {
                Member::Named(name) => self.note(name, written),
                Member::Key(key) => {
                    if let Some(Handed::Text(name)) = handed.get(*key) {
                        self.note(name, written);
                    }
                }
                Member::KeysOf(source) => match handed.get(*source) {
                    Some(Handed::Object(Some(keys))) => {
                        keys.iter().for_each(|key| self.note(key, written));
                    }
                    None | Some(Handed::Text(_) | Handed::Literal) => {}
                    Some(_) => {
                        written.insert(MEMBER_REPLACEMENT_PROTOTYPE.to_string());
                    }
                },
                Member::Any => {
                    written.insert(MEMBER_REPLACEMENT_PROTOTYPE.to_string());
                }
            }
        }
        for call in &helper.calls {
            let arguments = call.arguments.iter().map(|argument| match argument {
                Handed::Parameter(at) => handed.get(*at).cloned().unwrap_or(Handed::Literal),
                other => other.clone(),
            });
            let call = Call {
                arguments: arguments.collect(),
                ..call.clone()
            };
            if hop >= MAX_HOPS {
                return;
            }
            if call.object.is_none() && facts.helpers.contains_key(&call.callee) {
                self.run(module, &call.callee, &call.arguments, written, hop + 1);
            } else if let Some((file, _)) = self.graph.module(module) {
                self.follow(file, &facts.imports, &call, written, hop);
            }
        }
    }

    fn note(&self, name: &str, written: &mut BTreeSet<String>) {
        if self.methods.contains(name) {
            written.insert(name.to_string());
        }
    }
}

/// Whether `name` stands in `source` as a whole identifier.
fn names(source: &str, name: &str) -> bool {
    source.match_indices(name).any(|(start, _)| {
        !source[..start].ends_with(is_javascript_identifier_char)
            && !source[start + name.len()..].starts_with(is_javascript_identifier_char)
    })
}

/// The calls of the test file `file`.
fn calls_of(file: &Path, source: &str) -> Vec<Call> {
    let source_type = source_type_for(file);
    parse_on_worker(file, source, move |_file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type).parse();
        let mut reader = HelperReader::default();
        reader.visit_program(&ret.program);
        reader.finish().calls
    })
    .unwrap_or_default()
}

fn module_of(file: &Path, source: &str) -> Option<Module> {
    let source_type = source_type_for(file);
    parse_on_worker(file, source, move |_file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type).parse();
        let mut module = Module {
            imports: extract_imports_for_test_file(&ret.program.body),
            ..Module::default()
        };
        for statement in &ret.program.body {
            module.read(statement);
        }
        module
    })
    .ok()
}

impl Module {
    fn read(&mut self, statement: &Statement<'_>) {
        match statement {
            Statement::FunctionDeclaration(function) => {
                self.function(None, function);
            }
            Statement::VariableDeclaration(variables) => self.variables(variables, false),
            Statement::ExportNamedDeclaration(export) => {
                match &export.declaration {
                    Some(Declaration::FunctionDeclaration(function)) => {
                        if let Some(name) = self.function(None, function) {
                            self.exports.insert(name.clone(), Export::Local(name));
                        }
                    }
                    Some(Declaration::VariableDeclaration(variables)) => {
                        self.variables(variables, true);
                    }
                    _ => {}
                }
                for specifier in &export.specifiers {
                    let local = specifier.local.name().to_string();
                    let to = match &export.source {
                        Some(source) => Export::From {
                            source: source.value.to_string(),
                            name: local,
                        },
                        None => Export::Local(local),
                    };
                    self.exports
                        .insert(specifier.exported.name().to_string(), to);
                }
            }
            Statement::ExportAllDeclaration(export) if export.exported.is_none() => {
                self.stars.push(export.source.value.to_string());
            }
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                    self.function(Some(DEFAULT), function);
                    self.export_local(DEFAULT, DEFAULT);
                }
                other => {
                    if let Some(value) = other.as_expression() {
                        self.export(DEFAULT, value);
                    }
                }
            },
            // `module.exports = { patch }`, `exports.patch = ..`
            Statement::ExpressionStatement(statement) => {
                if let Expression::AssignmentExpression(assign) = &statement.expression
                    && let AssignmentTarget::StaticMemberExpression(member) = &assign.left
                {
                    let name = member.property.name.as_str();
                    match member.object.get_inner_expression() {
                        Expression::Identifier(object)
                            if object.name == "module" && name == "exports" =>
                        {
                            self.whole_export(&assign.right);
                        }
                        Expression::Identifier(object) if object.name == "exports" => {
                            self.export(name, &assign.right);
                        }
                        Expression::StaticMemberExpression(object)
                            if object.property.name == "exports" =>
                        {
                            self.export(name, &assign.right);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn export_local(&mut self, name: &str, local: &str) {
        let to = Export::Local(local.to_string());
        self.exports.insert(name.to_string(), to);
    }

    fn whole_export(&mut self, value: &Expression<'_>) {
        let Expression::ObjectExpression(object) = value.get_inner_expression() else {
            self.export(DEFAULT, value);
            return;
        };
        for property in &object.properties {
            if let ObjectPropertyKind::ObjectProperty(property) = property
                && let Some(name) = property.key.static_name()
            {
                self.export(&name, &property.value);
            }
        }
    }

    fn export(&mut self, name: &str, value: &Expression<'_>) {
        if let Expression::Identifier(local) = value.get_inner_expression() {
            self.export_local(name, &local.name);
        } else if let Some(helper) = helper_of(value) {
            self.helpers.insert(name.to_string(), helper);
            self.export_local(name, name);
        }
    }

    fn function(&mut self, name: Option<&str>, function: &Function<'_>) -> Option<String> {
        let name = name.or(function.id.as_ref().map(|id| id.name.as_str()))?;
        let helper = helper_from(&function.params, |reader| {
            if let Some(body) = &function.body {
                reader.visit_function_body(body);
            }
        });
        self.helpers.insert(name.to_string(), helper);
        Some(name.to_string())
    }

    fn variables(&mut self, variables: &VariableDeclaration<'_>, exported: bool) {
        for declarator in &variables.declarations {
            if let BindingPattern::BindingIdentifier(name) = &declarator.id
                && let Some(helper) = declarator.init.as_ref().and_then(helper_of)
            {
                self.helpers.insert(name.name.to_string(), helper);
                if exported {
                    self.export_local(&name.name, &name.name);
                }
            }
        }
    }
}

fn helper_of(value: &Expression<'_>) -> Option<Helper> {
    match value.get_inner_expression() {
        Expression::ArrowFunctionExpression(arrow) => Some(helper_from(&arrow.params, |reader| {
            reader.visit_function_body(&arrow.body);
        })),
        Expression::FunctionExpression(function) => Some(helper_from(&function.params, |reader| {
            if let Some(body) = &function.body {
                reader.visit_function_body(body);
            }
        })),
        _ => None,
    }
}

fn helper_from(params: &FormalParameters<'_>, read: impl FnOnce(&mut HelperReader)) -> Helper {
    let mut reader = HelperReader::default();
    for (at, param) in params.items.iter().enumerate() {
        if let BindingPattern::BindingIdentifier(name) = &param.pattern {
            reader.parameters.insert(name.name.to_string(), at);
        }
    }
    read(&mut reader);
    reader.finish()
}

/// Reads one function, or a whole test file, whose names hold no parameter.
#[derive(Default)]
struct HelperReader {
    /// A parameter's name, and one that stands for it.
    parameters: HashMap<String, usize>,
    /// What each other name is given.
    given: HashMap<String, Vec<Handed>>,
    /// The calls, each argument with the name it may be.
    calls: Vec<(Call, Vec<Option<String>>)>,
    writes: Vec<(usize, Member)>,
}

impl HelperReader {
    /// The helper, with each argument that is a name of a literal read as it.
    fn finish(self) -> Helper {
        let given = self.given;
        let calls = self.calls.into_iter().map(|(mut call, names)| {
            for (argument, name) in call.arguments.iter_mut().zip(names) {
                let values = name.and_then(|name| given.get(&name));
                match values.map(Vec::as_slice) {
                    Some([value]) => *argument = value.clone(),
                    Some(values)
                        if !values.is_empty()
                            && !values.iter().any(|value| value.may_be_instance()) =>
                    {
                        *argument = Handed::Object(None);
                    }
                    _ => {}
                }
            }
            call
        });
        Helper {
            calls: calls.collect(),
            writes: self.writes,
        }
    }

    fn handed(&self, value: &Expression<'_>) -> Handed {
        match value.get_inner_expression() {
            Expression::ObjectExpression(object) => Handed::Object(keys_of(object)),
            Expression::StringLiteral(text) => Handed::Text(text.value.to_string()),
            Expression::TemplateLiteral(text) => match text.single_quasi() {
                Some(text) => Handed::Text(text.to_string()),
                None => Handed::Literal,
            },
            Expression::ArrayExpression(_)
            | Expression::ArrowFunctionExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) => Handed::Literal,
            other => match self.parameter(other, true) {
                Some(at) => Handed::Parameter(at),
                None => Handed::Unknown,
            },
        }
    }

    /// The parameter at the root of `value`: the parameter itself or, unless
    /// `whole`, a member of it.
    fn parameter(&self, value: &Expression<'_>, whole: bool) -> Option<usize> {
        match value.get_inner_expression() {
            Expression::Identifier(name) => self.parameters.get(name.name.as_str()).copied(),
            // `Object.getPrototypeOf(c)`
            Expression::CallExpression(call) if !whole => {
                let callee = call.callee.get_inner_expression();
                let Expression::StaticMemberExpression(callee) = callee else {
                    return None;
                };
                if callee.property.name != "getPrototypeOf" {
                    return None;
                }
                let object = call.arguments.first()?.as_expression()?;
                self.parameter(object, whole)
            }
            other if !whole => self.parameter(other.as_member_expression()?.object(), whole),
            _ => None,
        }
    }

    /// The member that the key `key` names.
    fn key(&self, key: &Expression<'_>) -> Option<Member> {
        match self.handed(key) {
            Handed::Text(name) => Some(Member::Named(name)),
            Handed::Parameter(at) => Some(Member::Key(at)),
            _ => None,
        }
    }

    fn write_to(&mut self, object: &Expression<'_>, member: Option<Member>) {
        if let (Some(at), Some(member)) = (self.parameter(object, false), member) {
            self.writes.push((at, member));
        }
    }

    /// Records the members of the parameter `at` that `source` holds.
    fn write_keys(&mut self, at: usize, source: Option<&Expression<'_>>) {
        match source.map(|source| self.handed(source)) {
            Some(Handed::Object(Some(keys))) => {
                let keys = keys.into_iter().map(|key| (at, Member::Named(key)));
                self.writes.extend(keys);
            }
            Some(Handed::Parameter(source)) => self.writes.push((at, Member::KeysOf(source))),
            Some(Handed::Text(_) | Handed::Literal) => {}
            Some(Handed::Object(None) | Handed::Unknown) | None => {
                self.writes.push((at, Member::Any));
            }
        }
    }

    /// The members `call` replaces on its first argument.
    fn replacing_call(&mut self, call: &CallExpression<'_>) {
        let (object, callee) = callee_of(call);
        let arguments = &call.arguments;
        let expression = |at: usize| arguments.get(at).and_then(Argument::as_expression);
        let Some(target) = expression(0) else {
            return;
        };
        match (object, callee) {
            (Some("Object" | "_") | None, "assign") | (Some("Object"), "defineProperties") => {
                if let Some(at) = self.parameter(target, false) {
                    for source in arguments.iter().skip(1) {
                        self.write_keys(at, source.as_expression());
                    }
                }
            }
            (Some("Object" | "Reflect"), "defineProperty") | (Some("Reflect"), "set") => {
                let member = expression(1).and_then(|key| self.key(key));
                self.write_to(target, member);
            }
            // `text.replace(pattern, "total")` replaces no member.
            (object, "method") if object != Some("mock") => {}
            (_, "replace") if arguments.len() < 3 => {}
            (_, callee) if REPLACEMENT_CALLS.contains(&callee) => {
                let member = expression(1).and_then(|key| self.key(key));
                self.write_to(target, member);
            }
            _ => {}
        }
    }
}

/// The keys of an object literal, unless one is spread or computed.
fn keys_of(object: &ObjectExpression<'_>) -> Option<Vec<String>> {
    let keys = object.properties.iter().map(|property| match property {
        ObjectPropertyKind::ObjectProperty(property) => {
            property.key.static_name().map(|name| name.to_string())
        }
        ObjectPropertyKind::SpreadProperty(_) => None,
    });
    keys.collect()
}

/// The object, by its last name, and the function that `call` calls.
fn callee_of<'c>(call: &'c CallExpression<'_>) -> (Option<&'c str>, &'c str) {
    match call.callee.get_inner_expression() {
        Expression::Identifier(callee) => (None, callee.name.as_str()),
        Expression::StaticMemberExpression(callee) => {
            let object = match callee.object.get_inner_expression() {
                Expression::Identifier(object) => object.name.as_str(),
                // `t.mock.method(..)`
                Expression::StaticMemberExpression(object) => object.property.name.as_str(),
                _ => "",
            };
            (Some(object), callee.property.name.as_str())
        }
        _ => (None, ""),
    }
}

/// `vi.spyOn(c, "total")`, `mock.method(c, "total")`: the method still runs.
/// A `spyOn` that is no method call is jasmine's and replaces it.
fn calls_through(call: &CallExpression<'_>) -> bool {
    call.arguments.len() == 2
        && matches!(
            callee_of(call),
            (Some(_), "spyOn") | (Some("mock"), "method")
        )
}

impl<'a> Visit<'a> for HelperReader {
    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        if let Expression::CallExpression(call) = &statement.expression
            && calls_through(call)
        {
            return;
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(name) = &declarator.id
            && let Some(value) = &declarator.init
        {
            let name = name.name.to_string();
            match self.parameter(value, true) {
                Some(at) => {
                    self.parameters.insert(name, at);
                }
                None => {
                    let value = self.handed(value);
                    self.given.entry(name).or_default().push(value);
                }
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assign: &AssignmentExpression<'a>) {
        match &assign.left {
            AssignmentTarget::AssignmentTargetIdentifier(name) => {
                let value = self.handed(&assign.right);
                let given = self.given.entry(name.name.to_string());
                given.or_default().push(value);
            }
            AssignmentTarget::StaticMemberExpression(member) => {
                let name = Member::Named(member.property.name.to_string());
                self.write_to(&member.object, Some(name));
            }
            AssignmentTarget::ComputedMemberExpression(member) => {
                let key = self.key(&member.expression);
                self.write_to(&member.object, key);
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assign);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.replacing_call(call);
        let object = match call.callee.get_inner_expression() {
            Expression::Identifier(callee) => Some((None, callee.name.to_string())),
            Expression::StaticMemberExpression(callee) => {
                match callee.object.get_inner_expression() {
                    Expression::Identifier(object) => Some((
                        Some(object.name.to_string()),
                        callee.property.name.to_string(),
                    )),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some((object, callee)) = object {
            let values = || call.arguments.iter().map(Argument::as_expression);
            let arguments = values().map(|value| match value {
                Some(value) => self.handed(value),
                None => Handed::Unknown,
            });
            let names = values().map(|value| match value?.get_inner_expression() {
                Expression::Identifier(name)
                    if !self.parameters.contains_key(name.name.as_str()) =>
                {
                    Some(name.name.to_string())
                }
                _ => None,
            });
            let call = Call {
                object,
                callee,
                arguments: arguments.collect(),
            };
            let names = names.collect();
            self.calls.push((call, names));
        }
        walk::walk_call_expression(self, call);
    }
}
