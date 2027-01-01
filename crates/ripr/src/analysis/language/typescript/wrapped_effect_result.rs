//! An `exposed` reading needs the asserted value to be what the owner's
//! Effect produces (#23845).
//!
//! ```ts
//! expect(Effect.runSync(value())).toBe(42);                  // the result
//! expect(Effect.runSync(Effect.as(value(), 1))).toBe(1);     // replaced
//! expect(Effect.runSync(Effect.exit(value()))._tag).toBe(..) // a part of it
//! expect(Effect.isEffect(value())).toBe(true);               // never run
//! ```
//!
//! ripr does not run Effect programs. This reader only WITHDRAWS credit: it
//! follows the owner's value through the asserted expression and the locals
//! the test body declares, and reads `Hidden` when the value passes into a
//! function imported from the `effect` package other than a runner that
//! returns the success value unchanged (`Effect.runSync`,
//! `Effect.runPromise`), through a pipe stage that is not one of those
//! runners, or when a member of the run result is read.
//!
//! A test file that imports nothing from `effect` is left alone, and so is a
//! local object that happens to be called `Effect`.

use super::*;
use oxc_ast::ast::{
    Argument, BindingPattern, ExportDefaultDeclarationKind, ImportDeclarationSpecifier,
    ModuleExportName, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::HashMap;

/// Relative re-export hops followed before an import reads as unresolved.
const MAX_REEXPORT_DEPTH: usize = 4;

/// Extensions tried for a relative specifier, in resolution order.
const EXTENSIONS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// A value that comes from the `effect` package.
#[derive(Clone, Debug, PartialEq, Eq)]
enum EffectRef {
    /// The package root as a namespace: `import * as E from 'effect'`.
    Root,
    /// The `Effect` module.
    Module,
    /// One member of the `Effect` module.
    Member(String),
    Pipe,
    /// Any other value of the package (`Exit`, `Option`, ..).
    Other,
}

impl EffectRef {
    fn is_runner(&self) -> bool {
        matches!(self, Self::Member(name) if name == "runSync" || name == "runPromise")
    }

    fn member(&self, name: &str) -> EffectRef {
        match (self, name) {
            (Self::Root, "Effect") => Self::Module,
            (Self::Root, "pipe") => Self::Pipe,
            (Self::Module, _) => Self::Member(name.to_string()),
            _ => Self::Other,
        }
    }
}

/// What an expression holds of the owner's value. Ordered so that the
/// strongest reason to withhold wins when parts are combined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Flow {
    /// Nothing of it.
    #[default]
    None,
    /// The owner's value as returned.
    Owner,
    /// The success value a runner returned for it.
    Ran,
    /// Something derived from it that may be the same for both versions.
    Hidden,
}

/// `true` when some strong assertion reaches the owner's value only through
/// an Effect shape this reader cannot follow, and none reads it directly.
pub(super) fn effect_wrapper_hides_owner_value(
    family: &ProbeFamily,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    // An assertion that never names the owner may still observe a side effect.
    let side_channel_observes = !matches!(
        family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    );
    let mut hidden = false;
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        let bindings = effect_bindings(test, workspace_root);
        let mut owner_names = vec![owner.name.clone()];
        owner_names.extend(
            import_alias_owner_locals(test, owner, alias_map, workspace_root)
                .into_iter()
                .chain(default_import_owner_locals(
                    test,
                    owner,
                    alias_map,
                    workspace_root,
                ))
                .map(str::to_string),
        );
        for assertion in &test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                continue;
            }
            let flow = match &assertion.observed_expression {
                Some(observed) if !bindings.is_empty() => {
                    observed_flow(test, observed, &bindings, &owner_names)
                }
                // No Effect import: this reader has nothing to say, and the
                // assertion keeps whatever reading it had.
                Some(_) => Flow::Owner,
                None => Flow::None,
            };
            match flow {
                Flow::Hidden => hidden = true,
                Flow::Owner | Flow::Ran => return false,
                Flow::None if side_channel_observes => return false,
                Flow::None => {}
            }
        }
    }
    hidden
}

/// The local names of `test`'s file that hold a value of the `effect`
/// package. An import of `Effect` that cannot be resolved counts: the credit
/// it would give is not established.
fn effect_bindings(
    test: &TypeScriptTest,
    workspace_root: Option<&Path>,
) -> HashMap<String, EffectRef> {
    let mut bindings = HashMap::new();
    for import in test.imports_in_file.iter() {
        // Reading a module costs a parse, so a re-export is followed only
        // for the two names tests take from the package through a barrel.
        let followed = is_effect_source(&import.source)
            || [Some(import.local.as_str()), import.imported.as_deref()]
                .iter()
                .any(|name| matches!(name, Some("Effect" | "pipe")))
            || (import.namespace && test.body_text.contains(&format!("{}.Effect", import.local)));
        if !followed {
            continue;
        }
        let found = match (&import.imported, import.namespace) {
            (Some(name), false) => resolve_export(
                workspace_root,
                &test.file,
                &import.source,
                name,
                MAX_REEXPORT_DEPTH,
            ),
            _ => resolve_namespace(workspace_root, &test.file, &import.source),
        };
        let found = match found {
            Resolved::Effect(reference) => Some(reference),
            Resolved::Unknown
                if import.local == "Effect" || import.imported.as_deref() == Some("Effect") =>
            {
                Some(EffectRef::Module)
            }
            Resolved::Unknown | Resolved::Other => None,
        };
        if let Some(reference) = found {
            bindings.insert(import.local.clone(), reference);
        }
    }
    bindings
}

enum Resolved {
    Effect(EffectRef),
    /// Known to be something else.
    Other,
    Unknown,
}

fn is_effect_source(source: &str) -> bool {
    source == "effect" || source.starts_with("effect/")
}

fn is_relative(source: &str) -> bool {
    source == "." || source == ".." || source.starts_with("./") || source.starts_with("../")
}

fn resolve_namespace(workspace_root: Option<&Path>, from: &Path, source: &str) -> Resolved {
    match source {
        "effect" => Resolved::Effect(EffectRef::Root),
        "effect/Effect" => Resolved::Effect(EffectRef::Module),
        _ if is_effect_source(source) => Resolved::Effect(EffectRef::Other),
        _ if is_relative(source) => {
            match resolve_export(workspace_root, from, source, "Effect", MAX_REEXPORT_DEPTH) {
                Resolved::Effect(_) => Resolved::Effect(EffectRef::Root),
                _ => Resolved::Other,
            }
        }
        _ => Resolved::Unknown,
    }
}

/// What the export `name` of the module `source`, imported by `from`, is.
fn resolve_export(
    workspace_root: Option<&Path>,
    from: &Path,
    source: &str,
    name: &str,
    depth: usize,
) -> Resolved {
    if is_effect_source(source) {
        return Resolved::Effect(match (source, name) {
            ("effect", "Effect") => EffectRef::Module,
            ("effect", "pipe") | ("effect/Function", "pipe") => EffectRef::Pipe,
            ("effect/Effect", member) => EffectRef::Member(member.to_string()),
            _ => EffectRef::Other,
        });
    }
    if !is_relative(source) || depth == 0 {
        return Resolved::Unknown;
    }
    let Some((file, text)) =
        workspace_root.and_then(|root| read_relative_module(root, from, source))
    else {
        return Resolved::Unknown;
    };
    let name = name.to_string();
    let parsed = parse_on_worker(&file, &text, move |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        (!parsed.panicked).then(|| module_export(&parsed.program, &name))
    });
    match parsed {
        Ok(Some(ModuleExport::From(next, exported))) => {
            resolve_export(workspace_root, &file, &next, &exported, depth - 1)
        }
        Ok(Some(ModuleExport::Namespace(next))) => resolve_namespace(workspace_root, &file, &next),
        Ok(Some(ModuleExport::Defined)) => Resolved::Other,
        Ok(Some(ModuleExport::Stars(sources, name))) => {
            let mut unknown = false;
            for next in sources {
                // `export * from 'effect'` re-exports only what the package
                // root has.
                if is_effect_source(&next) && !matches!(name.as_str(), "Effect" | "pipe") {
                    unknown = true;
                    continue;
                }
                match resolve_export(workspace_root, &file, &next, &name, depth - 1) {
                    Resolved::Effect(reference) => return Resolved::Effect(reference),
                    Resolved::Unknown => unknown = true,
                    Resolved::Other => {}
                }
            }
            if unknown {
                Resolved::Unknown
            } else {
                Resolved::Other
            }
        }
        Ok(None) | Err(_) => Resolved::Unknown,
    }
}

fn read_relative_module(root: &Path, from: &Path, source: &str) -> Option<(PathBuf, String)> {
    let mut base = from.parent().unwrap_or(Path::new("")).to_path_buf();
    for part in source.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if !base.pop() {
                    return None;
                }
            }
            other => base.push(other),
        }
    }
    let spelled = base.to_string_lossy().into_owned();
    // `./x.js` names the built file of `x.ts`.
    let stem = [".js", ".jsx", ".mjs", ".cjs"]
        .iter()
        .find_map(|suffix| spelled.strip_suffix(suffix));
    let mut candidates = vec![base.clone()];
    for extension in EXTENSIONS {
        if let Some(stem) = stem {
            candidates.push(PathBuf::from(format!("{stem}.{extension}")));
        }
        candidates.push(PathBuf::from(format!("{spelled}.{extension}")));
        candidates.push(base.join(format!("index.{extension}")));
    }
    candidates.into_iter().find_map(|candidate| {
        let text = read_source_text(&root.join(&candidate))?;
        Some((candidate, text))
    })
}

/// How one module provides an export name.
enum ModuleExport {
    /// Re-exported from another module under the second name.
    From(String, String),
    /// `export * as name from '..'`.
    Namespace(String),
    Defined,
    /// Not named here; these `export * from` sources may provide it.
    Stars(Vec<String>, String),
}

fn export_name(name: &ModuleExportName<'_>) -> String {
    name.name().to_string()
}

fn module_export(program: &oxc_ast::ast::Program<'_>, name: &str) -> ModuleExport {
    // Local name to (source, imported name); `None` is a namespace import.
    let mut imports: HashMap<&str, (String, Option<String>)> = HashMap::new();
    for statement in &program.body {
        let Statement::ImportDeclaration(declaration) = statement else {
            continue;
        };
        let source = declaration.source.value.to_string();
        for specifier in declaration.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(one) => imports.insert(
                    one.local.name.as_str(),
                    (source.clone(), Some(export_name(&one.imported))),
                ),
                ImportDeclarationSpecifier::ImportDefaultSpecifier(one) => imports.insert(
                    one.local.name.as_str(),
                    (source.clone(), Some("default".to_string())),
                ),
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(one) => {
                    imports.insert(one.local.name.as_str(), (source.clone(), None))
                }
            };
        }
    }
    let local = |local: &str| match imports.get(local) {
        Some((source, Some(imported))) => ModuleExport::From(source.clone(), imported.clone()),
        Some((source, None)) => ModuleExport::Namespace(source.clone()),
        None => ModuleExport::Defined,
    };
    let mut stars = Vec::new();
    for statement in &program.body {
        match statement {
            Statement::ExportNamedDeclaration(declaration) => {
                for specifier in &declaration.specifiers {
                    if export_name(&specifier.exported) != name {
                        continue;
                    }
                    return match &declaration.source {
                        Some(source) => ModuleExport::From(
                            source.value.to_string(),
                            export_name(&specifier.local),
                        ),
                        None => local(&export_name(&specifier.local)),
                    };
                }
                if declaration.declaration.as_ref().is_some_and(|declared| {
                    declared.id().is_some_and(|id| id.name == name)
                        || matches!(declared, oxc_ast::ast::Declaration::VariableDeclaration(vars)
                        if vars.declarations.iter().any(|one| {
                            one.id.get_binding_identifiers().iter().any(|id| id.name == name)
                        }))
                }) {
                    return ModuleExport::Defined;
                }
            }
            Statement::ExportDefaultDeclaration(declaration) if name == "default" => {
                return match &declaration.declaration {
                    ExportDefaultDeclarationKind::Identifier(id) => local(id.name.as_str()),
                    _ => ModuleExport::Defined,
                };
            }
            Statement::ExportAllDeclaration(declaration) => match &declaration.exported {
                Some(exported) if export_name(exported) == name => {
                    return ModuleExport::Namespace(declaration.source.value.to_string());
                }
                Some(_) => {}
                None => stars.push(declaration.source.value.to_string()),
            },
            _ => {}
        }
    }
    ModuleExport::Stars(stars, name.to_string())
}

/// The owner value the asserted expression `observed` holds, read with the
/// locals `test`'s body declares.
fn observed_flow(
    test: &TypeScriptTest,
    observed: &str,
    bindings: &HashMap<String, EffectRef>,
    owner_names: &[String],
) -> Flow {
    let body = test.body_text.as_str();
    let observed = format!("({})", observed.trim());
    // The callback text as written, parenthesized, or as a statement list.
    let variants = [
        body.to_string(),
        format!("({body})"),
        format!("function __ripr_test_body() {{\n{body}\n}}"),
    ];
    for source in variants {
        let bindings = bindings.clone();
        let owner_names = owner_names.to_vec();
        let observed = observed.clone();
        let flow = parse_on_worker(&test.file, &source, move |file, source, allocator| {
            let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let asserted =
                oxc_parser::Parser::new(allocator, &observed, source_type_for(file)).parse();
            let [Statement::ExpressionStatement(statement)] = asserted.program.body.as_slice()
            else {
                return Some(Flow::Hidden);
            };
            let mut reader = Reader {
                bindings: &bindings,
                owners: &owner_names,
                locals: HashMap::new(),
            };
            reader.visit_program(&parsed.program);
            Some(reader.flow(&statement.expression))
        });
        match flow {
            Ok(Some(flow)) => return flow,
            Ok(None) => continue,
            Err(_) => break,
        }
    }
    // The body does not parse, so what the assertion reads is unknown.
    Flow::Hidden
}

#[derive(Default)]
struct Local {
    flow: Flow,
    effect: Option<EffectRef>,
}

struct Reader<'s> {
    bindings: &'s HashMap<String, EffectRef>,
    owners: &'s [String],
    locals: HashMap<String, Local>,
}

impl<'a> Visit<'a> for Reader<'_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        walk::walk_variable_declarator(self, declarator);
        let flow = declarator
            .init
            .as_ref()
            .map_or(Flow::None, |init| self.flow(init));
        let (flow, effect) = match &declarator.id {
            BindingPattern::BindingIdentifier(_) => (
                flow,
                declarator
                    .init
                    .as_ref()
                    .and_then(|init| self.effect_ref(init)),
            ),
            // A destructured name reads a member of the value.
            _ if flow == Flow::Ran => (Flow::Hidden, None),
            _ => (flow, None),
        };
        for id in declarator.id.get_binding_identifiers() {
            let local = self.locals.entry(id.name.to_string()).or_default();
            local.flow = local.flow.max(flow);
            local.effect = effect.clone();
        }
        // `const { as } = Effect` takes members of the package value.
        if let BindingPattern::ObjectPattern(pattern) = &declarator.id
            && let Some(object) = declarator
                .init
                .as_ref()
                .and_then(|init| self.effect_ref(init))
        {
            for property in &pattern.properties {
                if let Some(key) = property.key.static_name()
                    && let Some(id) = property.value.get_binding_identifier()
                {
                    let local = self.locals.entry(id.name.to_string()).or_default();
                    local.effect = Some(object.member(&key));
                }
            }
        }
    }

    fn visit_assignment_expression(&mut self, assignment: &oxc_ast::ast::AssignmentExpression<'a>) {
        walk::walk_assignment_expression(self, assignment);
        if let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(id) = &assignment.left {
            let flow = self.flow(&assignment.right);
            let local = self.locals.entry(id.name.to_string()).or_default();
            local.flow = local.flow.max(flow);
        }
    }
}

/// Combines the flows of one expression's direct sub-expressions.
struct Parts<'r, 's> {
    reader: &'r Reader<'s>,
    flow: Flow,
}

impl<'a> Visit<'a> for Parts<'_, '_> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        self.flow = self.flow.max(self.reader.flow(expression));
    }
}

impl Reader<'_> {
    fn effect_ref(&self, expression: &Expression<'_>) -> Option<EffectRef> {
        match expression.get_inner_expression() {
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                match self.locals.get(name) {
                    Some(local) => local.effect.clone(),
                    None => self.bindings.get(name).cloned(),
                }
            }
            Expression::StaticMemberExpression(member) => self
                .effect_ref(&member.object)
                .map(|object| object.member(member.property.name.as_str())),
            _ => None,
        }
    }

    fn argument_flow(&self, argument: &Argument<'_>) -> Flow {
        match argument {
            Argument::SpreadElement(spread) => self.flow(&spread.argument),
            _ => argument
                .as_expression()
                .map_or(Flow::None, |expression| self.flow(expression)),
        }
    }

    fn arguments_flow(&self, arguments: &[Argument<'_>]) -> Flow {
        arguments
            .iter()
            .map(|argument| self.argument_flow(argument))
            .max()
            .unwrap_or_default()
    }

    /// `pipe(value, stage, ..)` and `value.pipe(stage, ..)`.
    fn piped(&self, mut flow: Flow, stages: &[Argument<'_>]) -> Flow {
        for stage in stages {
            let reference = stage
                .as_expression()
                .and_then(|expression| self.effect_ref(expression));
            flow = if reference.is_some_and(|reference| reference.is_runner()) {
                run(flow)
            } else if flow == Flow::None && self.argument_flow(stage) == Flow::None {
                Flow::None
            } else {
                Flow::Hidden
            };
        }
        flow
    }

    fn flow(&self, expression: &Expression<'_>) -> Flow {
        match expression.get_inner_expression() {
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                match self.locals.get(name) {
                    Some(local) => local.flow,
                    None if self.owners.iter().any(|owner| owner == name) => Flow::Owner,
                    None => Flow::None,
                }
            }
            Expression::AwaitExpression(inner) => self.flow(&inner.argument),
            Expression::StaticMemberExpression(member) => {
                let object = self.flow(&member.object);
                if object == Flow::None
                    && self.effect_ref(&member.object).is_none()
                    && self
                        .owners
                        .iter()
                        .any(|owner| *owner == member.property.name.as_str())
                {
                    Flow::Owner
                } else {
                    read_member(object)
                }
            }
            Expression::ComputedMemberExpression(member) => {
                read_member(self.flow(&member.object)).max(self.flow(&member.expression))
            }
            Expression::PrivateFieldExpression(member) => read_member(self.flow(&member.object)),
            Expression::ChainExpression(_) => read_member(self.parts(expression)),
            Expression::CallExpression(call) => {
                let callee = call.callee.get_inner_expression();
                match self.effect_ref(callee) {
                    Some(reference) if reference.is_runner() => call
                        .arguments
                        .first()
                        .map_or(Flow::None, |first| run(self.argument_flow(first))),
                    Some(EffectRef::Pipe) => match call.arguments.split_first() {
                        Some((first, stages)) => self.piped(self.argument_flow(first), stages),
                        None => Flow::None,
                    },
                    Some(_) => hidden_if_any(self.arguments_flow(&call.arguments)),
                    None => {
                        if let Expression::StaticMemberExpression(member) = callee
                            && member.property.name == "pipe"
                        {
                            return self.piped(self.flow(&member.object), &call.arguments);
                        }
                        // `Effect.as(1)(value())`: the data-last form.
                        if let Expression::CallExpression(inner) = callee
                            && self.effect_ref(&inner.callee).is_some()
                        {
                            return hidden_if_any(
                                self.arguments_flow(&call.arguments)
                                    .max(self.arguments_flow(&inner.arguments)),
                            );
                        }
                        if self.calls_owner(callee) {
                            Flow::Owner
                        } else {
                            self.flow(callee).max(self.arguments_flow(&call.arguments))
                        }
                    }
                }
            }
            other => self.parts(other),
        }
    }

    fn calls_owner(&self, callee: &Expression<'_>) -> bool {
        let name = match callee {
            Expression::Identifier(id) if !self.locals.contains_key(id.name.as_str()) => {
                id.name.as_str()
            }
            Expression::StaticMemberExpression(member) => member.property.name.as_str(),
            _ => return false,
        };
        self.owners.iter().any(|owner| owner == name)
    }

    fn parts(&self, expression: &Expression<'_>) -> Flow {
        let mut parts = Parts {
            reader: self,
            flow: Flow::None,
        };
        walk::walk_expression(&mut parts, expression);
        parts.flow
    }
}

fn run(flow: Flow) -> Flow {
    match flow {
        Flow::Owner => Flow::Ran,
        other => other,
    }
}

fn read_member(flow: Flow) -> Flow {
    match flow {
        Flow::Ran => Flow::Hidden,
        other => other,
    }
}

fn hidden_if_any(flow: Flow) -> Flow {
    if flow == Flow::None {
        Flow::None
    } else {
        Flow::Hidden
    }
}
