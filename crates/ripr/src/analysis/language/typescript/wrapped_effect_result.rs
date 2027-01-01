//! An `exposed` reading needs the asserted value to be what the owner's
//! Effect produces (#23845).
//!
//! ```ts
//! expect(Effect.runSync(value())).toBe(42);                  // the result
//! expect(Effect.runSync(Effect.as(value(), 1))).toBe(1);     // replaced
//! expect(Effect.runSync(Effect.exit(value()))._tag).toBe(..) // only its tag
//! expect(Effect.isEffect(value())).toBe(true);               // never run
//! ```
//!
//! ripr does not run Effect programs. This reader only WITHDRAWS credit: it
//! follows the owner's value through the asserted expression and the locals
//! of the test file and test body, and reads `Hidden` when the value passes
//! into a function of the `Effect` module that is not known to keep the
//! success value, or when only the tag or a predicate of its outcome is read.
//!
//! Only functions of the `Effect` module can hide a value, so the other
//! modules of the `effect` package, non-Effect code and a local object that
//! happens to be called `Effect` keep their reading.

use super::*;
use oxc_ast::ast::{
    Argument, BindingPattern, Declaration, ExportDefaultDeclarationKind, Function,
    ImportDeclarationSpecifier, ModuleExportName, ReturnStatement, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

/// Relative re-export hops followed before an import reads as unresolved.
const MAX_REEXPORT_DEPTH: usize = 4;

/// Entries kept in each per-thread memo before it is emptied.
const MEMO_LIMIT: usize = 512;

/// Extensions tried for a relative specifier, in resolution order.
const EXTENSIONS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// `Effect` functions whose result keeps the success value of their first
/// argument (data-first) or of the piped value (data-last).
const KEEPS_SUCCESS: [&str; 16] = [
    "provide",
    "provideService",
    "provideServiceEffect",
    "withSpan",
    "annotateLogs",
    "annotateSpans",
    "scoped",
    "tap",
    "tapError",
    "tapBoth",
    "ensuring",
    "onExit",
    "zipLeft",
    "timeout",
    "retry",
    "orDie",
];

/// Predicates of `Exit`, `Either` and `Option`.
const OUTCOME_PREDICATES: [&str; 6] = [
    "isSuccess",
    "isFailure",
    "isRight",
    "isLeft",
    "isSome",
    "isNone",
];

// Keyed by a hash of every input, so an entry cannot go stale.
thread_local! {
    static EXPORTS: RefCell<HashMap<u64, Option<ModuleExport>>> =
        RefCell::new(HashMap::new());
    static FILE_LOCALS: RefCell<HashMap<u64, Locals>> = RefCell::new(HashMap::new());
    static FLOWS: RefCell<HashMap<u64, Flow>> = RefCell::new(HashMap::new());
}

fn key_of(parts: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

fn memoized<T: Clone + 'static>(
    memo: &'static std::thread::LocalKey<RefCell<HashMap<u64, T>>>,
    key: u64,
    compute: impl FnOnce() -> T,
) -> T {
    if let Some(found) = memo.with(|memo| memo.borrow().get(&key).cloned()) {
        return found;
    }
    let value = compute();
    memo.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.len() >= MEMO_LIMIT {
            memo.clear();
        }
        memo.insert(key, value.clone());
    });
    value
}

/// A value that comes from the `effect` package.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum EffectRef {
    /// The package root as a namespace: `import * as E from 'effect'`.
    Root,
    /// The `Effect` module.
    Module,
    /// One member of the `Effect` module.
    Member(String),
    Pipe,
    /// The `Exit`, `Either` or `Option` module.
    Outcomes,
    /// A predicate of one of those.
    Predicate,
    /// Any other value of the package.
    Other,
}

impl EffectRef {
    fn member(&self, name: &str) -> EffectRef {
        match (self, name) {
            (Self::Root, "Effect") => Self::Module,
            (Self::Root, "pipe") => Self::Pipe,
            (Self::Root, "Exit" | "Either" | "Option") => Self::Outcomes,
            (Self::Module, _) => Self::Member(name.to_string()),
            (Self::Outcomes, _) if OUTCOME_PREDICATES.contains(&name) => Self::Predicate,
            _ => Self::Other,
        }
    }
}

/// What a function of the `Effect` module does to the success value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    /// `runSync`, `runPromise`: returns the success value.
    Run,
    /// `runSyncExit`, `runPromiseExit`: returns the whole outcome.
    RunExit,
    /// `exit`, `either`, `option`: the success value becomes the outcome.
    Outcome,
    Keep,
    /// Anything else, known to change the value or not known at all.
    Hide,
}

impl Operation {
    fn of(name: &str) -> Self {
        match name {
            "runSync" | "runPromise" => Self::Run,
            "runSyncExit" | "runPromiseExit" => Self::RunExit,
            "exit" | "either" | "option" => Self::Outcome,
            _ if KEEPS_SUCCESS.contains(&name) => Self::Keep,
            _ => Self::Hide,
        }
    }

    /// The flow of a call whose subject holds `subject` and whose other
    /// arguments hold `others` of the owner's value.
    fn apply(self, subject: Flow, others: Flow) -> Flow {
        if others != Flow::None {
            return Flow::Hidden;
        }
        match (self, subject) {
            (_, Flow::None | Flow::Hidden) | (Self::Keep, _) => subject,
            (Self::Run, Flow::Owner) => Flow::Ran,
            (Self::Run, Flow::OwnerOutcome) => Flow::RanOutcome,
            (Self::RunExit, Flow::Owner | Flow::OwnerOutcome) => Flow::RanOutcome,
            (Self::Outcome, Flow::Owner | Flow::OwnerOutcome) => Flow::OwnerOutcome,
            _ => Flow::Hidden,
        }
    }
}

/// What an expression holds of the owner's value. Ordered so that the
/// strongest reason to withhold wins when parts are combined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Flow {
    /// Nothing of it.
    #[default]
    None,
    /// The owner's value as returned.
    Owner,
    /// An Effect that succeeds with the owner's outcome.
    OwnerOutcome,
    /// The success value a runner returned for it.
    Ran,
    /// The owner's outcome: an `Exit`, `Either` or `Option`.
    RanOutcome,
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
    if owner_returns_plain_value(owner, workspace_root) {
        return false;
    }
    let tests: Vec<_> = candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .map(|candidate| {
            let test = candidate.test;
            (test, effect_bindings(test, workspace_root))
        })
        .collect();
    // Without an Effect import nothing can be hidden, and nothing is parsed.
    if tests
        .iter()
        .all(|(test, bindings)| bindings.is_empty() && !imports_effect_dynamically(test))
    {
        return false;
    }
    let mut hidden = false;
    for (test, bindings) in &tests {
        let effectful = !bindings.is_empty() || imports_effect_dynamically(test);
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
        let file_text = workspace_root
            .and_then(|root| read_source_text(&root.join(&test.file)))
            .unwrap_or_default();
        for assertion in &test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                continue;
            }
            let flow = assertion
                .observed_expression
                .as_ref()
                .map_or(Flow::None, |observed| {
                    observed_flow(test, &file_text, observed, bindings, &owner_names)
                });
            match flow {
                // A file without an Effect import can hide nothing: an
                // assertion there counts only when it reads the owner.
                Flow::Hidden if effectful => hidden = true,
                Flow::None if side_channel_observes => return false,
                Flow::None => {}
                _ => return false,
            }
        }
    }
    hidden
}

fn imports_effect_dynamically(test: &TypeScriptTest) -> bool {
    ["import('effect", "import(\"effect"]
        .iter()
        .any(|needle| test.body_text.contains(needle))
}

/// `true` when every value the owner's source returns can be read and none is
/// an Effect: literals and operators, or the promise of an `async` function.
fn owner_returns_plain_value(owner: &TypeScriptOwner, workspace_root: Option<&Path>) -> bool {
    let Some(text) = workspace_root.and_then(|root| read_source_text(&root.join(&owner.file)))
    else {
        return false;
    };
    let lines: Vec<&str> = text.lines().collect();
    let Some(slice) = lines.get(owner.start_line.saturating_sub(1)..owner.end_line) else {
        return false;
    };
    let slice = slice.join("\n");
    // A method does not parse on its own.
    [slice.clone(), format!("class __ripr_owner {{\n{slice}\n}}")]
        .into_iter()
        .find_map(|source| {
            parse_on_worker(&owner.file, &source, |file, source, allocator| {
                let parsed =
                    oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
                if parsed.panicked || !parsed.errors.is_empty() {
                    return None;
                }
                let mut returns = OwnerReturns::default();
                returns.visit_program(&parsed.program);
                Some(returns.plain == Some(true))
            })
            .ok()
            .flatten()
        })
        .unwrap_or(false)
}

/// Judges the returns of the first function in the owner's source.
#[derive(Default)]
struct OwnerReturns {
    plain: Option<bool>,
    inside: bool,
}

impl OwnerReturns {
    fn judge(&mut self, plain: bool) {
        self.plain = Some(plain && self.plain != Some(false));
    }
}

fn is_plain(expression: &Expression<'_>) -> bool {
    match expression.get_inner_expression() {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::TemplateLiteral(_)
        | Expression::ArrayExpression(_)
        | Expression::ObjectExpression(_)
        | Expression::BinaryExpression(_)
        | Expression::UnaryExpression(_) => true,
        Expression::ConditionalExpression(choice) => {
            is_plain(&choice.consequent) && is_plain(&choice.alternate)
        }
        _ => false,
    }
}

impl<'a> Visit<'a> for OwnerReturns {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if self.inside || function.body.is_none() {
            return;
        }
        self.inside = true;
        if function.r#async && !function.generator {
            self.plain = Some(true);
        } else if !function.generator {
            walk::walk_function(self, function, flags);
        }
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        if self.inside {
            return;
        }
        self.inside = true;
        if arrow.r#async {
            self.plain = Some(true);
        } else if let Some(body) = arrow.get_expression() {
            self.judge(is_plain(body));
        } else {
            walk::walk_arrow_function_expression(self, arrow);
        }
    }

    // `Effect.fn(function* () { return 1 })` returns an Effect whatever its
    // body returns, so a wrapped function is not read.
    fn visit_call_expression(&mut self, _: &oxc_ast::ast::CallExpression<'a>) {
        if !self.inside {
            self.inside = true;
        }
    }

    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if self.inside {
            self.judge(statement.argument.as_ref().is_some_and(is_plain));
        }
    }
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
        "effect/Exit" | "effect/Either" | "effect/Option" => Resolved::Effect(EffectRef::Outcomes),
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
        let module = match source {
            "effect" => EffectRef::Root,
            "effect/Effect" => EffectRef::Module,
            "effect/Exit" | "effect/Either" | "effect/Option" => EffectRef::Outcomes,
            "effect/Function" if name == "pipe" => {
                return Resolved::Effect(EffectRef::Pipe);
            }
            _ => EffectRef::Other,
        };
        return Resolved::Effect(module.member(name));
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
    let exported = memoized(&EXPORTS, key_of((&file, &text, &name)), || {
        parse_on_worker(&file, &text, move |file, text, allocator| {
            let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
            (!parsed.panicked).then(|| module_export(&parsed.program, &name))
        })
        .ok()
        .flatten()
    });
    match exported {
        Some(ModuleExport::From(next, exported)) => {
            resolve_export(workspace_root, &file, &next, &exported, depth - 1)
        }
        Some(ModuleExport::Namespace(next)) => resolve_namespace(workspace_root, &file, &next),
        Some(ModuleExport::Defined) => Resolved::Other,
        Some(ModuleExport::Stars(sources, name)) => {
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
        None => Resolved::Unknown,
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
#[derive(Clone)]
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
/// locals of `test`'s file and body.
fn observed_flow(
    test: &TypeScriptTest,
    file_text: &str,
    observed: &str,
    bindings: &HashMap<String, EffectRef>,
    owner_names: &[String],
) -> Flow {
    let ordered: BTreeMap<&String, &EffectRef> = bindings.iter().collect();
    let file_key = key_of((&test.file, file_text, &ordered, owner_names));
    let key = key_of((file_key, &test.body_text, observed));
    memoized(&FLOWS, key, || {
        let outer = memoized(&FILE_LOCALS, file_key, || {
            file_locals(test, file_text, bindings, owner_names)
        });
        read_flow(test, observed, bindings, owner_names, &outer)
    })
}

/// The top-level declarations of the test file.
fn file_locals(
    test: &TypeScriptTest,
    file_text: &str,
    bindings: &HashMap<String, EffectRef>,
    owner_names: &[String],
) -> Locals {
    let bindings = bindings.clone();
    let owner_names = owner_names.to_vec();
    parse_on_worker(&test.file, file_text, move |file, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        let mut reader = Reader::new(&bindings, &owner_names, Locals::new());
        for statement in &parsed.program.body {
            match statement {
                Statement::VariableDeclaration(_) | Statement::FunctionDeclaration(_) => {
                    reader.visit_statement(statement);
                }
                Statement::ExportNamedDeclaration(export) => {
                    if let Some(
                        declaration @ (Declaration::VariableDeclaration(_)
                        | Declaration::FunctionDeclaration(_)),
                    ) = &export.declaration
                    {
                        reader.visit_declaration(declaration);
                    }
                }
                _ => {}
            }
        }
        for local in reader.locals.values_mut() {
            local.outer = true;
        }
        reader.locals
    })
    .unwrap_or_default()
}

fn read_flow(
    test: &TypeScriptTest,
    observed: &str,
    bindings: &HashMap<String, EffectRef>,
    owner_names: &[String],
    outer: &Locals,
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
        let outer = outer.clone();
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
            let mut reader = Reader::new(&bindings, &owner_names, outer);
            // The variant that wraps the body declares no local of its own.
            for statement in &parsed.program.body {
                match statement {
                    Statement::FunctionDeclaration(wrapper)
                        if wrapper
                            .id
                            .as_ref()
                            .is_some_and(|id| id.name == "__ripr_test_body") =>
                    {
                        walk::walk_function(&mut reader, wrapper, ScopeFlags::Function);
                    }
                    _ => reader.visit_statement(statement),
                }
            }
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

#[derive(Clone, Default)]
struct Local {
    flow: Flow,
    effect: Option<EffectRef>,
    /// A function or object of the test file that uses an `Effect` function
    /// which can hide a value.
    hides: bool,
    /// A pipe stage built from a function that keeps the success value.
    keeps: bool,
    /// Declared at the top level of the file; a body declaration replaces it.
    outer: bool,
}

type Locals = HashMap<String, Local>;

struct Reader<'s> {
    bindings: &'s HashMap<String, EffectRef>,
    owners: &'s [String],
    locals: Locals,
}

impl<'a> Visit<'a> for Reader<'_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        walk::walk_variable_declarator(self, declarator);
        let init = declarator.init.as_ref();
        let flow = init.map_or(Flow::None, |init| self.flow(init));
        let effect = init.and_then(|init| self.effect_ref(init));
        let hides = init.is_some_and(|init| {
            matches!(
                init.get_inner_expression(),
                Expression::ArrowFunctionExpression(_)
                    | Expression::FunctionExpression(_)
                    | Expression::ObjectExpression(_)
            ) && self.uses_hiding(init)
        });
        let keeps = init.is_some_and(|init| self.is_keeping_stage(init));
        match &declarator.id {
            BindingPattern::BindingIdentifier(id) => {
                let local = self.declare(id.name.as_str());
                local.flow = local.flow.max(flow);
                local.effect = effect;
                local.hides = hides;
                local.keeps = keeps;
            }
            // `const { as } = Effect` takes members of the package value.
            BindingPattern::ObjectPattern(pattern) => {
                for property in &pattern.properties {
                    let key = property.key.static_name();
                    let Some(id) = property.value.get_binding_identifier() else {
                        continue;
                    };
                    let member = effect
                        .as_ref()
                        .zip(key.as_ref())
                        .map(|(object, key)| object.member(key));
                    let part = key.map_or(flow, |key| read_member(flow, &key));
                    let local = self.declare(id.name.as_str());
                    local.flow = local.flow.max(part);
                    local.effect = member;
                }
            }
            _ => {
                for id in declarator.id.get_binding_identifiers() {
                    let local = self.declare(id.name.as_str());
                    local.flow = local.flow.max(flow);
                    local.effect = None;
                }
            }
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        walk::walk_function(self, function, flags);
        if let (Some(id), Some(body)) = (&function.id, &function.body) {
            let mut parts = Parts::new(self);
            parts.visit_function_body(body);
            let flow = parts.flow;
            let mut hiding = Hiding::new(self);
            hiding.visit_function_body(body);
            let hides = hiding.found;
            let local = self.declare(id.name.as_str());
            local.flow = flow;
            local.hides = hides;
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

/// Combines what the direct sub-expressions of one node hold.
struct Parts<'r, 's> {
    reader: &'r Reader<'s>,
    flow: Flow,
}

impl<'r, 's> Parts<'r, 's> {
    fn new(reader: &'r Reader<'s>) -> Self {
        Self {
            reader,
            flow: Flow::None,
        }
    }
}

impl<'a> Visit<'a> for Parts<'_, '_> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        self.flow = self.flow.max(self.reader.flow(expression));
    }
}

/// Finds a name that can hide a value, reading names only so that a deeply
/// nested expression is walked once.
struct Hiding<'r, 's> {
    reader: &'r Reader<'s>,
    found: bool,
}

impl<'r, 's> Hiding<'r, 's> {
    fn new(reader: &'r Reader<'s>) -> Self {
        Self {
            reader,
            found: false,
        }
    }
}

impl<'a> Visit<'a> for Hiding<'_, '_> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if self.found {
            return;
        }
        let hides_here = self.reader.operation(expression) == Some(Operation::Hide)
            || matches!(expression, Expression::Identifier(id)
                if self.reader.locals.get(id.name.as_str()).is_some_and(|local| local.hides));
        if hides_here {
            self.found = true;
        } else {
            walk::walk_expression(self, expression);
        }
    }
}

impl<'s> Reader<'s> {
    fn new(bindings: &'s HashMap<String, EffectRef>, owners: &'s [String], locals: Locals) -> Self {
        Self {
            bindings,
            owners,
            locals,
        }
    }

    /// The local `name`, fresh when it shadows a top-level declaration.
    fn declare(&mut self, name: &str) -> &mut Local {
        let local = self.locals.entry(name.to_string()).or_default();
        if local.outer {
            *local = Local::default();
        }
        local
    }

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
            // `Effect['as']`.
            Expression::ComputedMemberExpression(member) => {
                let Expression::StringLiteral(key) = &member.expression else {
                    return None;
                };
                self.effect_ref(&member.object)
                    .map(|object| object.member(key.value.as_str()))
            }
            // `await import('effect')`.
            Expression::AwaitExpression(inner) => {
                let Expression::ImportExpression(import) = inner.argument.get_inner_expression()
                else {
                    return None;
                };
                match &import.source {
                    Expression::StringLiteral(source) if source.value == "effect" => {
                        Some(EffectRef::Root)
                    }
                    Expression::StringLiteral(source) if source.value == "effect/Effect" => {
                        Some(EffectRef::Module)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The `Effect` function `expression` names.
    fn operation(&self, expression: &Expression<'_>) -> Option<Operation> {
        match self.effect_ref(expression)? {
            EffectRef::Member(name) => Some(Operation::of(&name)),
            _ => None,
        }
    }

    /// Whether some part of `expression` names an `Effect` function that can
    /// hide a value.
    fn uses_hiding(&self, expression: &Expression<'_>) -> bool {
        let mut hiding = Hiding::new(self);
        hiding.visit_expression(expression);
        hiding.found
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

    /// A call of `Effect.<name>` whose first argument is the subject.
    fn data_first(&self, operation: Operation, arguments: &[Argument<'_>]) -> Flow {
        match arguments.split_first() {
            Some((subject, others)) if operation != Operation::Hide => {
                operation.apply(self.argument_flow(subject), self.arguments_flow(others))
            }
            _ => hidden_if_any(self.arguments_flow(arguments)),
        }
    }

    /// `Effect.provide(layer)`, or a local bound to such a call.
    fn is_keeping_stage(&self, expression: &Expression<'_>) -> bool {
        match expression.get_inner_expression() {
            Expression::CallExpression(call) => {
                self.operation(&call.callee) == Some(Operation::Keep)
            }
            _ => false,
        }
    }

    /// `pipe(value, stage, ..)` and `value.pipe(stage, ..)`.
    fn piped(&self, mut flow: Flow, stages: &[Argument<'_>]) -> Flow {
        for stage in stages {
            flow = match stage.as_expression() {
                Some(expression) => self.stage(flow, expression),
                None => hidden_if_any(flow.max(self.argument_flow(stage))),
            };
        }
        flow
    }

    fn stage(&self, flow: Flow, stage: &Expression<'_>) -> Flow {
        let stage = stage.get_inner_expression();
        // `Effect.scoped`, or `Effect.runSync`.
        if let Some(operation) = self.operation(stage) {
            return operation.apply(flow, Flow::None);
        }
        // `Effect.provide(layer)`.
        if let Expression::CallExpression(call) = stage
            && let Some(operation) = self.operation(&call.callee)
        {
            return operation.apply(flow, self.arguments_flow(&call.arguments));
        }
        let own = self.flow(stage);
        // A stage from another module of the package is not judged.
        let package = match stage {
            Expression::CallExpression(call) => self.effect_ref(&call.callee),
            _ => self.effect_ref(stage),
        };
        match package {
            Some(EffectRef::Predicate) => read_member(flow, "_tag").max(own),
            Some(_) => flow.max(own),
            None if matches!(stage, Expression::Identifier(id)
                if self.locals.get(id.name.as_str()).is_some_and(|local| local.keeps)) =>
            {
                flow.max(own)
            }
            None => hidden_if_any(flow.max(own)),
        }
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
                let name = member.property.name.as_str();
                if object == Flow::None
                    && self.effect_ref(&member.object).is_none()
                    && self.owners.iter().any(|owner| owner == name)
                {
                    Flow::Owner
                } else {
                    read_member(object, name)
                }
            }
            Expression::ComputedMemberExpression(member) => {
                let object = self.flow(&member.object);
                match &member.expression {
                    Expression::StringLiteral(key) => read_member(object, key.value.as_str()),
                    index => object.max(self.flow(index)),
                }
            }
            Expression::CallExpression(call) => {
                let callee = call.callee.get_inner_expression();
                if let Some(operation) = self.operation(callee) {
                    return self.data_first(operation, &call.arguments);
                }
                match self.effect_ref(callee) {
                    Some(EffectRef::Pipe) => {
                        return match call.arguments.split_first() {
                            Some((first, stages)) => self.piped(self.argument_flow(first), stages),
                            None => Flow::None,
                        };
                    }
                    Some(EffectRef::Predicate) => {
                        return read_member(self.arguments_flow(&call.arguments), "_tag");
                    }
                    _ => {}
                }
                if let Expression::StaticMemberExpression(member) = callee
                    && member.property.name == "pipe"
                    && self.effect_ref(&member.object).is_none()
                {
                    return self.piped(self.flow(&member.object), &call.arguments);
                }
                // `Effect.as(1)(value())`: the data-last form.
                if let Expression::CallExpression(inner) = callee
                    && let Some(operation) = self.operation(&inner.callee)
                {
                    let others = self.arguments_flow(&inner.arguments);
                    return operation.apply(self.arguments_flow(&call.arguments), others);
                }
                // A function or object of the test file that hides values.
                let root = match callee {
                    Expression::StaticMemberExpression(member) => {
                        member.object.get_inner_expression()
                    }
                    other => other,
                };
                if let Expression::Identifier(id) = root
                    && self
                        .locals
                        .get(id.name.as_str())
                        .is_some_and(|local| local.hides)
                {
                    return hidden_if_any(
                        self.flow(callee).max(self.arguments_flow(&call.arguments)),
                    );
                }
                if self.calls_owner(callee) {
                    Flow::Owner
                } else {
                    self.flow(callee).max(self.arguments_flow(&call.arguments))
                }
            }
            other => {
                let mut parts = Parts::new(self);
                walk::walk_expression(&mut parts, other);
                parts.flow
            }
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
}

/// `value.name`: the tag of an outcome says only which way it went, and its
/// payload is the success value again. A field of a plain value is left to
/// the field rules.
fn read_member(flow: Flow, name: &str) -> Flow {
    match flow {
        Flow::OwnerOutcome | Flow::RanOutcome if name == "_tag" => Flow::Hidden,
        Flow::RanOutcome => Flow::Ran,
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
