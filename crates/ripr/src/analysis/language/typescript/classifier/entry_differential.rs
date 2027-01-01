//! RIPR-SPEC-0243 "Differential evaluation through a same-module caller"
//! (#20723): a changed line that tests reach only through exported callers in
//! its own module is decided by evaluating the module.
//!
//! The module is evaluated on the literal arguments of an exact assertion on
//! the exported entry, once as written and once with only the changed line
//! taken back (an added statement removed, or a replaced line restored), and,
//! for a relational `if` condition, once with its boundary operator flipped.
//! The assertion earns credit only when the written module gives exactly its
//! expected literal and the altered module gives a different value.
//!
//! Everything else fails closed: the edit shape, every statement of the test
//! that runs before the assertion, the test file's imports and the
//! module's top level are each read from a whitelist.

mod machine;
#[cfg(test)]
mod tests;

use super::*;
use machine::{Module, Value, literal_value, shown};
use oxc_ast::ast::{CallExpression, ObjectPropertyKind, PropertyKind, VariableDeclarationKind};
use oxc_ast_visit::{Visit, walk};
use std::collections::{BTreeSet, HashMap};

/// Added and removed lines of the changed file, in new-side coordinates.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChangedLineRuns {
    pub(crate) added: BTreeSet<usize>,
    pub(crate) removed: Vec<(usize, String)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Edit {
    /// The line belongs to a run that removed nothing; holds the run's ends.
    Added(usize, usize),
    /// One line replaced one line.
    Replaced(String),
}

impl ChangedLineRuns {
    /// The module as it was: every added line of `new` dropped and every
    /// removed line put back.
    fn old_source(&self, new: &str) -> String {
        let lines: Vec<&str> = new.split('\n').collect();
        let mut removed: Vec<&(usize, String)> = self.removed.iter().collect();
        removed.sort_by_key(|(at, _)| *at);
        let mut removed = removed.into_iter().peekable();
        let mut old: Vec<&str> = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            while let Some((_, text)) = removed.next_if(|(at, _)| *at <= index + 1) {
                old.push(text.trim_end_matches('\r'));
            }
            if !self.added.contains(&(index + 1)) {
                old.push(line);
            }
        }
        old.extend(removed.map(|(_, text)| text.trim_end_matches('\r')));
        old.join("\n")
    }

    fn edit_at(&self, line: usize) -> Option<Edit> {
        if !self.added.contains(&line) {
            return None;
        }
        let mut start = line;
        while start > 1 && self.added.contains(&(start - 1)) {
            start -= 1;
        }
        let mut end = line;
        while self.added.contains(&(end + 1)) {
            end += 1;
        }
        let removed: Vec<&(usize, String)> = self
            .removed
            .iter()
            .filter(|(at, _)| (start..=end + 1).contains(at))
            .collect();
        match removed.as_slice() {
            [] => Some(Edit::Added(start, end)),
            [(at, text)] if start == end && *at == line => Some(Edit::Replaced(text.clone())),
            _ => None,
        }
    }
}

/// One exact assertion on a literal-argument call of an export of the owner's
/// module.
#[derive(Clone, Debug)]
struct Case {
    export: String,
    arguments: Vec<Value>,
    expected: Value,
    call: String,
    /// The test callback the assertion is in, and its place there.
    test: (u32, usize),
    test_name: String,
    file: PathBuf,
    line: usize,
}

/// The related tests of one test file, as `(line, name)`.
struct TestFile {
    path: PathBuf,
    tests: Vec<(usize, String)>,
    mocked: bool,
}

/// One altered module and what to call it in the finding.
struct Alteration {
    source: String,
    label: String,
}

const MAX_CASES: usize = 2_000;
const MODULE_EXTENSIONS: [&str; 8] = ["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"];

/// The finding's witness sentence, or `None` when nothing is established.
pub(crate) fn entry_differential_witness(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    family: &ProbeFamily,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    runs: Option<&ChangedLineRuns>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) || !matches!(family, ProbeFamily::Predicate | ProbeFamily::ReturnValue)
    {
        return None;
    }
    let root = workspace_root?;
    let runs = runs?;
    let edit = runs.edit_at(line)?;
    // A statement the diff also removed elsewhere was moved: taking it back
    // here does not put it where it was, so presence is not the change.
    if matches!(edit, Edit::Added(..))
        && runs
            .removed
            .iter()
            .any(|(_, removed)| removed.trim() == line_text.trim())
    {
        return None;
    }
    let source = read_source(root, &owner.file)?;
    if source.split('\n').nth(line.checked_sub(1)?)?.trim() != line_text.trim()
        || !module_text_is_closed(&source)
    {
        return None;
    }
    // A test under a condition may never be registered.
    if candidates
        .iter()
        .any(|candidate| candidate.test.conditional_registration.is_some())
    {
        return None;
    }
    let alterations = alterations(&owner.file, &source, line, &edit, family)?;
    let old = runs.old_source(&source);

    // Test files that could hold a case, with the lines of their related tests.
    let mut test_files: Vec<TestFile> = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        let index = match test_files.iter().position(|file| file.path == test.file) {
            Some(index) => index,
            None => {
                test_files.push(TestFile {
                    path: test.file.clone(),
                    tests: Vec::new(),
                    mocked: false,
                });
                test_files.len() - 1
            }
        };
        test_files[index].tests.push((test.line, test.name.clone()));
        test_files[index].mocked |= !test.mocks_in_file.is_empty();
    }
    let mut cases = Vec::new();
    for file in &test_files {
        if file.mocked {
            return None;
        }
        cases.extend(test_file_cases(root, &file.path, &file.tests, &owner.file));
    }
    cases.truncate(MAX_CASES);
    if cases.is_empty() {
        return None;
    }
    decide(&owner.file, source, old, alterations, cases).map(|sentence| {
        format!(
            "Evaluating `{}` with the literal inputs of related tests: {sentence}",
            normalized_path(&owner.file)
        )
    })
}

fn read_source(root: &Path, file: &Path) -> Option<String> {
    crate::analysis::committed_source::read_source_bytes(root, file)
        .ok()
        .flatten()
        .and_then(super::super::decode_source_bytes)
}

/// Every alteration needs its own assertion that tells it from the module,
/// and the same assertion must tell the whole old module from it too.
fn decide(
    file: &Path,
    source: String,
    old: String,
    alterations: Vec<Alteration>,
    cases: Vec<Case>,
) -> Option<String> {
    parse_on_worker(file, "", move |file, _, allocator| {
        let parsed = Parser::new(allocator, &source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || !rebinds_nothing(&parsed.program) {
            return None;
        }
        let module = Module::load(&parsed.program)?;
        let old = allocator.alloc_str(&old);
        let parsed_old = Parser::new(allocator, old, source_type_for(file)).parse();
        if !parsed_old.errors.is_empty()
            || !module_text_is_closed(old)
            || !rebinds_nothing(&parsed_old.program)
        {
            return None;
        }
        let old = Module::load(&parsed_old.program)?;
        // An assertion runs only when every earlier one of its test passes.
        let mut failed: BTreeSet<(&Path, u32)> = BTreeSet::new();
        let written: Vec<bool> = cases
            .iter()
            .map(|case| {
                let test = (case.file.as_path(), case.test.0);
                let holds = !failed.contains(&test)
                    && module
                        .call_export(&case.export, case.arguments.clone())
                        .is_some_and(|value| value.same_primitive(&case.expected));
                if !holds {
                    failed.insert(test);
                }
                holds
            })
            .collect();
        let differs = |module: &Module<'_, '_>, case: &Case| {
            module
                .call_export(&case.export, case.arguments.clone())
                .filter(|value| {
                    !matches!(value, Value::Object(_)) && !value.same_primitive(&case.expected)
                })
        };
        let mut sentences = Vec::new();
        for alteration in &alterations {
            let text = allocator.alloc_str(&alteration.source);
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if !parsed.errors.is_empty() {
                return None;
            }
            let altered = Module::load(&parsed.program)?;
            let (case, value) = cases
                .iter()
                .zip(&written)
                .filter(|(_, written)| **written)
                .find_map(|(case, _)| {
                    let value = differs(&altered, case)?;
                    differs(&old, case)?;
                    Some((case, value))
                })?;
            sentences.push(format!(
                "`{}` ({}:{}) asserts `{}` is `{}`, and {} it is `{}`",
                shown(&case.test_name),
                normalized_path(&case.file),
                case.line,
                shown(&case.call),
                case.expected.describe(),
                alteration.label,
                value.describe()
            ));
        }
        (!sentences.is_empty()).then(|| format!("{}.", sentences.join("; ")))
    })
    .ok()
    .flatten()
}

/// The byte offset of 1-based `line`.
fn line_start(source: &str, line: usize) -> usize {
    source
        .split('\n')
        .take(line.saturating_sub(1))
        .map(|text| text.len() + 1)
        .sum()
}

fn line_of(source: &str, offset: u32) -> usize {
    source
        .get(..offset as usize)
        .map_or(0, |head| head.matches('\n').count() + 1)
}

/// The `if` or `return` statement that begins a line.
enum Target<'a> {
    If {
        span: (u32, u32),
        has_else: bool,
        /// `(left end, right start, operator, flipped)` of a relational test.
        flip: Option<(u32, u32, &'a str, &'a str)>,
        modeled_test: bool,
    },
    Return {
        span: (u32, u32),
    },
}

struct FindTarget<'t> {
    offset: u32,
    found: Option<Target<'t>>,
}

impl<'a> Visit<'a> for FindTarget<'_> {
    fn visit_if_statement(&mut self, statement: &oxc_ast::ast::IfStatement<'a>) {
        use oxc_ast::ast::{BinaryOperator as Op, UnaryOperator};
        if statement.span.start == self.offset {
            let mut test = &statement.test;
            while let Expression::ParenthesizedExpression(inner) = test {
                test = &inner.expression;
            }
            let (flip, modeled_test) = match test {
                Expression::BinaryExpression(binary) => {
                    let flipped = match binary.operator {
                        Op::GreaterThan => Some((">", ">=")),
                        Op::GreaterEqualThan => Some((">=", ">")),
                        Op::LessThan => Some(("<", "<=")),
                        Op::LessEqualThan => Some(("<=", "<")),
                        _ => None,
                    };
                    let flip = flipped.map(|(operator, other)| {
                        (
                            binary.left.span().end,
                            binary.right.span().start,
                            operator,
                            other,
                        )
                    });
                    (
                        flip,
                        flip.is_some()
                            || matches!(binary.operator, Op::StrictEquality | Op::StrictInequality),
                    )
                }
                Expression::Identifier(_)
                | Expression::CallExpression(_)
                | Expression::StaticMemberExpression(_)
                | Expression::ChainExpression(_) => (None, true),
                Expression::UnaryExpression(unary) => (
                    None,
                    unary.operator == UnaryOperator::LogicalNot
                        && matches!(
                            unary.argument,
                            Expression::Identifier(_)
                                | Expression::CallExpression(_)
                                | Expression::StaticMemberExpression(_)
                        ),
                ),
                // Each operand of `&&` / `||` needs its own discriminator.
                _ => (None, false),
            };
            self.found = Some(Target::If {
                span: (statement.span.start, statement.span.end),
                has_else: statement.alternate.is_some(),
                flip,
                modeled_test,
            });
        }
        walk::walk_if_statement(self, statement);
    }

    fn visit_return_statement(&mut self, statement: &oxc_ast::ast::ReturnStatement<'a>) {
        if statement.span.start == self.offset {
            self.found = Some(Target::Return {
                span: (statement.span.start, statement.span.end),
            });
        }
        walk::walk_return_statement(self, statement);
    }
}

fn alterations(
    file: &Path,
    source: &str,
    line: usize,
    edit: &Edit,
    family: &ProbeFamily,
) -> Option<Vec<Alteration>> {
    let start = line_start(source, line);
    let text = source.split('\n').nth(line.checked_sub(1)?)?;
    let offset = u32::try_from(start + text.len() - text.trim_start().len()).ok()?;
    let predicate = matches!(family, ProbeFamily::Predicate);
    let (source, edit) = (source.to_string(), edit.clone());
    parse_on_worker(file, "", move |file, _, allocator| {
        let parsed = Parser::new(allocator, &source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        let mut finder = FindTarget {
            offset,
            found: None,
        };
        finder.visit_program(&parsed.program);
        let (span, flip) = match (finder.found?, predicate) {
            (
                Target::If {
                    span,
                    has_else,
                    flip,
                    modeled_test: true,
                },
                true,
            ) => {
                if has_else && matches!(edit, Edit::Added(..)) {
                    return None;
                }
                (span, flip)
            }
            (Target::Return { span }, false) => {
                if line_of(&source, span.1) != line {
                    return None;
                }
                (span, None)
            }
            _ => return None,
        };
        let mut alterations = Vec::new();
        match &edit {
            Edit::Added(first, last) => {
                if line < *first || line_of(&source, span.1) > *last {
                    return None;
                }
                // An empty statement keeps an unbraced parent well formed.
                let mut altered = source.clone();
                altered.replace_range(span.0 as usize..span.1 as usize, ";");
                alterations.push(Alteration {
                    source: altered,
                    label: format!("with the statement added at line {line} removed"),
                });
            }
            Edit::Replaced(old) => {
                let mut lines: Vec<&str> = source.split('\n').collect();
                *lines.get_mut(line - 1)? = old.trim_end_matches('\r');
                alterations.push(Alteration {
                    source: lines.join("\n"),
                    label: format!("with the old line {line} restored"),
                });
            }
        }
        if let Some((from, to, operator, flipped)) = flip {
            let between = source.get(from as usize..to as usize)?;
            if between.contains('/') {
                return None;
            }
            let at = from as usize + between.find(operator)?;
            let mut altered = source.clone();
            altered.replace_range(at..at + operator.len(), flipped);
            alterations.push(Alteration {
                source: altered,
                label: format!("with `{operator}` at line {line} read as `{flipped}`"),
            });
        }
        Some(alterations)
    })
    .ok()
    .flatten()
}

fn identifier_tokens(masked: &str) -> impl Iterator<Item = (&str, &str)> {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let mut rest = masked;
    std::iter::from_fn(move || {
        let start = rest.find(word)?;
        let tail = &rest[start..];
        let length = tail.find(|c| !word(c)).unwrap_or(tail.len());
        rest = &tail[length..];
        Some((&tail[..length], rest))
    })
}

/// Names through which code can replace a built-in or a binding from outside
/// the statements the evaluator runs, or reach the runner: an export a test
/// calls must not patch what another test asserts with.
#[rustfmt::skip]
const REFLECTIVE: [&str; 21] = [
    "globalThis", "global", "window", "self", "eval", "Function", "prototype", "__proto__",
    "constructor", "defineProperty", "Reflect", "with", "var", "require", "process", "expect",
    "assert", "vi", "vitest", "jest", "chai",
];

/// Built-ins a patch of which would change what a value or a matcher does.
/// `Reflect` is refused outright.
#[rustfmt::skip]
const BUILT_INS: [&str; 9] = [
    "Math", "Number", "Object", "JSON", "String", "Array", "Symbol", "Boolean", "Date",
];

/// A built-in appears only as the object of a property read or, past `Math`
/// and `Number`, called or applied to type arguments. No reflective name,
/// `import(` / `import.meta` or escaped identifier appears at all.
fn module_text_is_closed(source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    // `\u004dath` names `Math` and no token says so.
    !masked.contains("\\u")
        && identifier_tokens(&masked).all(|(token, after)| {
            let after = after.trim_start();
            !REFLECTIVE.contains(&token)
                && (!BUILT_INS.contains(&token)
                    || after.starts_with('.')
                    || (!matches!(token, "Math" | "Number") && after.starts_with(['(', '<'])))
                && !(token == "import" && after.starts_with(['(', '.']))
        })
}

/// Whether no assignment writes a top-level name or a member of a built-in.
fn rebinds_nothing(program: &oxc_ast::ast::Program<'_>) -> bool {
    use oxc_ast::ast::{AssignmentTarget, SimpleAssignmentTarget};
    #[derive(Default)]
    struct Writes {
        names: Vec<String>,
        unsupported: bool,
    }
    impl Writes {
        fn built_in_member(&mut self, object: &Expression<'_>) {
            if let Expression::Identifier(id) = object.get_inner_expression()
                && BUILT_INS.contains(&id.name.as_str())
            {
                self.unsupported = true;
            }
        }
    }
    impl<'a> Visit<'a> for Writes {
        fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
            if matches!(
                target,
                AssignmentTarget::ArrayAssignmentTarget(_)
                    | AssignmentTarget::ObjectAssignmentTarget(_)
            ) {
                self.unsupported = true;
            }
            walk::walk_assignment_target(self, target);
        }

        fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
            if unary.operator == oxc_ast::ast::UnaryOperator::Delete
                && let Some(member) = unary.argument.get_inner_expression().as_member_expression()
            {
                self.built_in_member(member.object());
            }
            walk::walk_unary_expression(self, unary);
        }

        // `x!`, `x as any`, `<any>x` and `x satisfies T` are not read as
        // targets, so they refuse.
        fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
            if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
                self.names.push(id.name.to_string());
            } else if let Some(member) = target.as_member_expression() {
                self.built_in_member(member.object());
            } else {
                self.unsupported = true;
            }
            walk::walk_simple_assignment_target(self, target);
        }
    }
    let mut writes = Writes::default();
    writes.visit_program(program);
    let top: BTreeSet<String> = program
        .body
        .iter()
        .flat_map(|statement| {
            let mut names = Vec::new();
            let declaration = match statement {
                Statement::FunctionDeclaration(function) => {
                    names.extend(function.id.as_ref().map(|id| id.name.to_string()));
                    None
                }
                Statement::ExportNamedDeclaration(export) => {
                    if let Some(Declaration::FunctionDeclaration(function)) = &export.declaration {
                        names.extend(function.id.as_ref().map(|id| id.name.to_string()));
                    }
                    match &export.declaration {
                        Some(Declaration::VariableDeclaration(declaration)) => Some(declaration),
                        _ => None,
                    }
                }
                Statement::VariableDeclaration(declaration) => Some(declaration),
                _ => None,
            };
            for declarator in declaration.iter().flat_map(|d| &d.declarations) {
                if let BindingPattern::BindingIdentifier(id) = &declarator.id {
                    names.push(id.name.to_string());
                }
            }
            names
        })
        .collect();
    !writes.unsupported
        && !writes
            .names
            .iter()
            .any(|name| top.contains(name) || RESERVED.contains(&name.as_str()))
}

/// The one workspace file a relative `specifier` written in `from` can name.
fn resolves_only_to(root: &Path, from: &Path, specifier: &str, target: &Path) -> bool {
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return false;
    }
    let mut parts: Vec<String> = from
        .parent()
        .map(|parent| {
            normalized_path(parent)
                .split('/')
                .filter(|part| !part.is_empty() && *part != ".")
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for part in specifier.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return false;
                }
            }
            other => parts.push(other.to_string()),
        }
    }
    let base = parts.join("/");
    let mut spellings = vec![base.clone()];
    for extension in MODULE_EXTENSIONS {
        spellings.push(format!("{base}.{extension}"));
        spellings.push(format!("{base}/index.{extension}"));
    }
    // TypeScript sources are imported under their emitted `.js` name.
    for (written, sources) in [
        (".js", &[".ts", ".tsx"][..]),
        (".mjs", &[".mts"][..]),
        (".cjs", &[".cts"][..]),
    ] {
        if let Some(stem) = base.strip_suffix(written) {
            spellings.extend(sources.iter().map(|source| format!("{stem}{source}")));
        }
    }
    let mut present = spellings
        .iter()
        .filter(|spelling| read_source(root, Path::new(spelling)).is_some());
    let target = normalized_path(target);
    let target = target.trim_start_matches("./");
    present.next().map(String::as_str) == Some(target) && present.next().is_none()
}

/// Names a registration or assertion is made through, and the names read as
/// literals. No test file binds one, and no read module writes one.
#[rustfmt::skip]
const RESERVED: [&str; 8] = [
    "describe", "it", "test", "expect", "assert", "undefined", "NaN", "Infinity",
];

/// The runner modules a read test file may import, each only the names listed
/// and only under those names.
const RUNNER_IMPORTS: [(&str, &[&str]); 3] = [
    ("vitest", &["describe", "it", "test", "expect"]),
    ("@jest/globals", &["describe", "it", "test", "expect"]),
    ("node:test", &["describe", "it", "test"]),
];

/// Node's assertion modules, each imported whole as a default or a namespace.
const ASSERT_MODULES: [&str; 4] = [
    "node:assert",
    "node:assert/strict",
    "assert",
    "assert/strict",
];

/// Members of those that only compare or inspect their arguments.
#[rustfmt::skip]
const ASSERTIONS: [&str; 7] = [
    "strictEqual", "deepStrictEqual", "equal", "deepEqual", "notStrictEqual", "notDeepStrictEqual", "ok",
];

/// Matchers that compare or inspect the value `expect` was given.
#[rustfmt::skip]
const MATCHERS: [&str; 18] = [
    "toBe", "toEqual", "toStrictEqual", "toBeNull", "toBeUndefined", "toBeDefined", "toBeNaN",
    "toBeTruthy", "toBeFalsy", "toThrow", "toContain", "toHaveLength", "toMatch",
    "toBeGreaterThan", "toBeGreaterThanOrEqual", "toBeLessThan", "toBeLessThanOrEqual",
    "toBeCloseTo",
];

/// What a test file binds by import.
#[derive(Default)]
struct TestImports {
    /// Local name to export of the owner's module.
    entries: HashMap<String, String>,
    /// Local names of an assertion module.
    asserts: BTreeSet<String>,
}

/// `None` when the file imports anything but the owner's module, the listed
/// runner names, an assertion module and types. Another module's top level
/// could patch a matcher or a built-in.
fn test_imports(
    program: &oxc_ast::ast::Program<'_>,
    owner_specifiers: &BTreeSet<String>,
) -> Option<TestImports> {
    let mut imports = TestImports::default();
    for statement in &program.body {
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        if import.import_kind.is_type() {
            continue;
        }
        let from = import.source.value.as_str();
        let runner = RUNNER_IMPORTS.iter().find(|(module, _)| *module == from);
        let assert = ASSERT_MODULES.contains(&from);
        if runner.is_none() && !assert && !owner_specifiers.contains(from) {
            return None;
        }
        // A bare `import './x'` of the owner's module adds no binding.
        for specifier in import.specifiers.iter().flatten() {
            if assert {
                let (ImportDeclarationSpecifier::ImportDefaultSpecifier(_)
                | ImportDeclarationSpecifier::ImportNamespaceSpecifier(_)) = specifier
                else {
                    return None;
                };
                let local = specifier.local().name.to_string();
                if local != "assert" && RESERVED.contains(&local.as_str()) {
                    return None;
                }
                imports.asserts.insert(local);
                continue;
            }
            let (local, exported) = match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                    if specifier.import_kind.is_type() {
                        continue;
                    }
                    (
                        specifier.local.name.to_string(),
                        specifier.imported.name().to_string(),
                    )
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier)
                    if runner.is_none() =>
                {
                    (specifier.local.name.to_string(), "default".to_string())
                }
                _ => return None,
            };
            match runner {
                Some((_, names)) if local == exported && names.contains(&local.as_str()) => {}
                Some(_) => return None,
                None if RESERVED.contains(&local.as_str())
                    || imports.entries.insert(local, exported).is_some() =>
                {
                    return None;
                }
                None => {}
            }
        }
    }
    Some(imports)
}

/// Runner settings under which a test may not run, may not run this module,
/// or may run it beside code this reading does not see. Found anywhere in a
/// name.
#[rustfmt::skip]
const RUNNER_SETTINGS: [&str; 10] = [
    "setupFiles", "setupFilesAfterEnv", "setupTestFrameworkScriptFile", "globalSetup",
    "automock", "exclude", "testPathIgnorePatterns", "nvironment", "extends", "isolate",
];

/// More of the same, short enough to be matched as whole words only. A plain
/// `testMatch` is the adapter's to read, as `include` is.
#[rustfmt::skip]
const RUNNER_KEYS: [&str; 13] = [
    "define", "alias", "runner", "poolOptions", "env", "testNamePattern", "dir", "root",
    "projects", "testRegex", "roots", "modulePathIgnorePatterns", "moduleNameMapper",
];

/// Whether the code of a config, comments aside, names no runner setting and
/// loads nothing at run time.
fn names_no_runner_setting(code: &str) -> bool {
    !RUNNER_SETTINGS.iter().any(|key| code.contains(key))
        && !identifier_tokens(code).any(|(token, _)| RUNNER_KEYS.contains(&token))
        && !code.contains("require(")
        && !code.contains("import(")
}

/// The modules a read runner config may import values from.
const CONFIG_MODULES: [&str; 4] = ["vitest/config", "vitest", "vite", "jest"];

/// Whether a config names no runner setting and imports no other file, whose
/// settings are not followed here.
fn config_is_plain(file: &Path, text: &str) -> bool {
    if file
        .extension()
        .is_some_and(|extension| extension == "json")
    {
        return names_no_runner_setting(text);
    }
    let text = text.to_string();
    parse_on_worker(file, "", move |file, _, allocator| {
        let parsed = Parser::new(allocator, &text, source_type_for(file)).parse();
        let mut code = String::new();
        let mut at = 0;
        for comment in &parsed.program.comments {
            code.push_str(
                text.get(at..comment.span.start as usize)
                    .unwrap_or_default(),
            );
            code.push(' ');
            at = comment.span.end as usize;
        }
        code.push_str(text.get(at..).unwrap_or_default());
        parsed.errors.is_empty()
            && names_no_runner_setting(&code)
            && parsed.program.body.iter().all(|statement| match statement {
                Statement::ImportDeclaration(import) => {
                    import.import_kind.is_type()
                        || CONFIG_MODULES.contains(&import.source.value.as_str())
                }
                Statement::ExportNamedDeclaration(export) => export.source.is_none(),
                Statement::ExportAllDeclaration(_) => false,
                _ => true,
            })
    })
    .unwrap_or(false)
}

/// Whether every runner config beside or above `file` is plain.
fn runner_config_is_plain(root: &Path, file: &Path) -> bool {
    file.ancestors().skip(1).all(|directory| {
        let in_config = [
            "vitest.config",
            "vite.config",
            "vitest.workspace",
            "jest.config",
        ]
        .iter()
        .flat_map(|stem| {
            MODULE_EXTENSIONS
                .iter()
                .chain(&["json"])
                .map(move |extension| directory.join(format!("{stem}.{extension}")))
        })
        .all(|config| {
            read_source(root, &config).is_none_or(|text| config_is_plain(&config, &text))
        });
        let package = directory.join("package.json");
        in_config
            && read_source(root, &package).is_none_or(|text| {
                serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|json| {
                    json.get("jest")
                        .is_none_or(|jest| config_is_plain(&package, &jest.to_string()))
                })
            })
    })
}

/// The exact assertions of the related `tests` of one file, none when any
/// statement of the file is outside what `Reader` reads.
fn test_file_cases(
    root: &Path,
    file: &Path,
    tests: &[(usize, String)],
    owner_file: &Path,
) -> Vec<Case> {
    let Some(source) = read_source(root, file) else {
        return Vec::new();
    };
    // A docblock gives the file another environment, which can patch anything.
    if ["@jest-environment", "@vitest-environment"]
        .iter()
        .any(|docblock| source.contains(docblock))
        || !runner_config_is_plain(root, file)
    {
        return Vec::new();
    }
    let (root, path, owner_file) = (
        root.to_path_buf(),
        file.to_path_buf(),
        owner_file.to_path_buf(),
    );
    let tests = tests.to_vec();
    parse_on_worker(file, "", move |file, _, allocator| {
        let parsed = Parser::new(allocator, &source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return Vec::new();
        }
        let owner_specifiers: BTreeSet<String> = parsed
            .program
            .body
            .iter()
            .filter_map(|statement| match statement {
                Statement::ImportDeclaration(import) => Some(import.source.value.to_string()),
                _ => None,
            })
            .filter(|specifier| resolves_only_to(&root, file, specifier, &owner_file))
            .collect();
        if owner_specifiers.is_empty() {
            return Vec::new();
        }
        let Some(TestImports { entries, asserts }) =
            test_imports(&parsed.program, &owner_specifiers)
        else {
            return Vec::new();
        };
        let mut reader = Reader {
            source: &source,
            file: path,
            tests,
            entries,
            asserts,
            locals: Vec::new(),
            cases: Vec::new(),
        };
        match reader.suite(&parsed.program.body, 0) {
            Some(()) => reader.cases,
            None => Vec::new(),
        }
    })
    .unwrap_or_default()
}

/// Reads a whole test file from a whitelist, so that no statement of it can
/// patch a matcher or a built-in, rebind a name, or stop a registration: each
/// method gives `None` on anything it does not read.
struct Reader<'s> {
    source: &'s str,
    file: PathBuf,
    tests: Vec<(usize, String)>,
    /// Local name to owner export.
    entries: HashMap<String, String>,
    /// Local names of an assertion module.
    asserts: BTreeSet<String>,
    /// Names declared by the `const` / `let` in scope.
    locals: Vec<String>,
    cases: Vec<Case>,
}

/// The body a `describe` / `it` call runs, and whether it is `async`: exactly a
/// written title, a parameterless function and at most a numeric timeout.
fn suite_callback<'p, 'a>(
    call: &'p CallExpression<'a>,
) -> Option<(&'p oxc_ast::ast::FunctionBody<'a>, bool)> {
    let (title, callback) = match call.arguments.as_slice() {
        [title, callback] => (title, callback),
        [title, callback, Argument::NumericLiteral(_)] => (title, callback),
        _ => return None,
    };
    let written = match title {
        Argument::StringLiteral(_) => true,
        Argument::TemplateLiteral(template) => template.expressions.is_empty(),
        _ => false,
    };
    if !written || call.optional {
        return None;
    }
    match callback {
        Argument::ArrowFunctionExpression(arrow)
            if arrow.params.items.is_empty() && arrow.params.rest.is_none() =>
        {
            Some((&arrow.body, arrow.r#async))
        }
        Argument::FunctionExpression(function)
            if function.params.items.is_empty()
                && function.params.rest.is_none()
                && !function.generator
                // A name would shadow an import inside the body.
                && function.id.is_none() =>
        {
            Some((function.body.as_deref()?, function.r#async))
        }
        _ => None,
    }
}

impl Reader<'_> {
    /// The file's top, or a `describe` body: literal declarations and
    /// registrations, so nothing can return or throw past a test.
    fn suite(&mut self, statements: &[Statement<'_>], depth: usize) -> Option<()> {
        let scope = self.locals.len();
        for statement in statements {
            match statement {
                Statement::EmptyStatement(_)
                | Statement::TSTypeAliasDeclaration(_)
                | Statement::TSInterfaceDeclaration(_) => {}
                // `test_imports` has read the sources.
                Statement::ImportDeclaration(_) if depth == 0 => {}
                Statement::VariableDeclaration(declaration) => {
                    self.declaration(declaration, false)?;
                }
                Statement::ExpressionStatement(statement) => {
                    let Expression::CallExpression(call) = &statement.expression else {
                        return None;
                    };
                    let Expression::Identifier(callee) = &call.callee else {
                        return None;
                    };
                    let (body, is_async) = suite_callback(call)?;
                    match callee.name.as_str() {
                        // Jest refuses a `describe` that returns a promise.
                        "describe" if depth < 8 && !is_async => {
                            self.suite(&body.statements, depth + 1)?;
                        }
                        "it" | "test" => self.test(body, call.span.start)?,
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        self.locals.truncate(scope);
        Some(())
    }

    /// `const` / `let` names bound to values that run no code, or in a test a
    /// `const` bound to a call of an owner export, for which it gives `true`.
    fn declaration(
        &mut self,
        declaration: &VariableDeclaration<'_>,
        in_test: bool,
    ) -> Option<bool> {
        let constant = declaration.kind == VariableDeclarationKind::Const;
        if !constant && declaration.kind != VariableDeclarationKind::Let {
            return None;
        }
        let mut calls = false;
        for declarator in &declaration.declarations {
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let name = id.name.as_str();
            let init = declarator.init.as_ref()?;
            if RESERVED.contains(&name)
                || self.entries.contains_key(name)
                || self.asserts.contains(name)
            {
                return None;
            }
            if !self.reads(init, false, 0) {
                if !(in_test && constant && self.owner_call(init, 0)) {
                    return None;
                }
                calls = true;
            }
            self.locals.push(name.to_string());
        }
        Some(calls)
    }

    /// A literal, a declared local, an array or plain object of these, or with
    /// `calls` a call of an owner export: evaluating it runs no test-file code.
    fn reads(&self, expression: &Expression<'_>, calls: bool, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        let next = depth + 1;
        match expression {
            Expression::ParenthesizedExpression(inner) => {
                self.reads(&inner.expression, calls, next)
            }
            Expression::TSAsExpression(inner) => self.reads(&inner.expression, calls, next),
            Expression::Identifier(id)
                if self.locals.iter().any(|name| name == id.name.as_str()) =>
            {
                true
            }
            Expression::RegExpLiteral(_) => true,
            Expression::ArrayExpression(array) => array.elements.iter().all(|element| {
                element
                    .as_expression()
                    .is_some_and(|element| self.reads(element, calls, next))
            }),
            Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
                matches!(property, ObjectPropertyKind::ObjectProperty(property)
                    if !property.computed
                        && !property.method
                        && property.kind == PropertyKind::Init
                        && property.key.static_name().is_some_and(|key| key != "__proto__")
                        && self.reads(&property.value, calls, next))
            }),
            Expression::CallExpression(_) => calls && self.owner_call(expression, next),
            _ => literal_value(expression, next).is_some(),
        }
    }

    fn owner_call(&self, expression: &Expression<'_>, depth: usize) -> bool {
        let Expression::CallExpression(call) = expression else {
            return false;
        };
        matches!(&call.callee, Expression::Identifier(id) if self.entries.contains_key(id.name.as_str()))
            && !call.optional
            && call.arguments.iter().all(|argument| {
                argument
                    .as_expression()
                    .is_some_and(|argument| self.reads(argument, true, depth + 1))
            })
    }

    /// `() => f(1)` or `() => { f(1); }`: only owner exports run.
    fn thunk(&self, expression: &Expression<'_>) -> bool {
        matches!(expression, Expression::ArrowFunctionExpression(arrow)
            if !arrow.r#async
                && arrow.params.items.is_empty()
                && arrow.params.rest.is_none()
                && arrow.body.statements.iter().all(|statement| matches!(statement,
                    Statement::ExpressionStatement(statement)
                        if self.owner_call(&statement.expression, 0))))
    }

    /// A test body: declarations and assertions. Cases are read while every
    /// earlier statement is a literal declaration or an exact assertion
    /// (`decide` requires it to pass), so none can skip or end the test.
    fn test(&mut self, body: &oxc_ast::ast::FunctionBody<'_>, test: u32) -> Option<()> {
        let line = line_of(self.source, test);
        let mut name = self
            .tests
            .iter()
            .find(|(test_line, _)| *test_line == line)
            .map(|(_, name)| name.clone());
        let scope = self.locals.len();
        let mut place = 0;
        for statement in &body.statements {
            match statement {
                Statement::EmptyStatement(_) => {}
                Statement::VariableDeclaration(declaration) => {
                    if self.declaration(declaration, true)? {
                        name = None;
                    }
                }
                Statement::ExpressionStatement(statement) => {
                    let Expression::CallExpression(call) = &statement.expression else {
                        return None;
                    };
                    let exact = self.assertion(call)?;
                    match (exact, &name) {
                        (Some((actual, expected)), Some(test_name))
                            if self.record(
                                call.span.start,
                                actual,
                                expected,
                                test_name.clone(),
                                (test, place),
                            ) =>
                        {
                            place += 1;
                        }
                        _ => name = None,
                    }
                }
                _ => return None,
            }
        }
        self.locals.truncate(scope);
        Some(())
    }

    /// `None` for a statement that is not an assertion; for one, the actual and
    /// expected arguments when it is exact.
    fn assertion<'c, 'a>(&self, call: &'c CallExpression<'a>) -> Option<Exact<'c, 'a>> {
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return None;
        };
        let mut object = &member.object;
        if let Expression::Identifier(id) = object
            && self.asserts.contains(id.name.as_str())
        {
            return self.node_assertion(member.property.name.as_str(), &call.arguments);
        }
        let mut negated = false;
        if let Expression::StaticMemberExpression(not) = object
            && not.property.name == "not"
        {
            object = &not.object;
            negated = true;
        }
        let Expression::CallExpression(subject) = object else {
            return None;
        };
        let matcher = member.property.name.as_str();
        let [actual] = subject.arguments.as_slice() else {
            return None;
        };
        let value = actual.as_expression()?;
        if !matches!(&subject.callee, Expression::Identifier(id) if id.name == "expect")
            || !MATCHERS.contains(&matcher)
            || !(self.reads(value, true, 0) || (matcher == "toThrow" && self.thunk(value)))
            || !call.arguments.iter().all(|argument| {
                argument
                    .as_expression()
                    .is_some_and(|argument| self.reads(argument, true, 0))
            })
        {
            return None;
        }
        // `expect(x).toBe(y)`, never `expect(x).not.toBe(y)`.
        Some(match call.arguments.as_slice() {
            [expected] if !negated && matches!(matcher, "toBe" | "toEqual" | "toStrictEqual") => {
                Some((actual, expected))
            }
            _ => None,
        })
    }

    /// `assert.strictEqual(x, y)` and its like. A message argument runs before
    /// the comparison, so an exact one has only a written one.
    fn node_assertion<'c, 'a>(
        &self,
        member: &str,
        arguments: &'c [Argument<'a>],
    ) -> Option<Exact<'c, 'a>> {
        let read = |argument: &Argument<'_>| {
            argument
                .as_expression()
                .is_some_and(|argument| self.reads(argument, true, 0))
        };
        if !ASSERTIONS.contains(&member) || !arguments.iter().all(read) {
            return None;
        }
        Some(match arguments {
            [actual, expected, rest @ ..]
                if matches!(member, "strictEqual" | "deepStrictEqual")
                    && rest
                        .iter()
                        .all(|message| matches!(message, Argument::StringLiteral(_))) =>
            {
                Some((actual, expected))
            }
            _ => None,
        })
    }

    /// Record the assertion as a case; `false` when it is not one this reads.
    fn record(
        &mut self,
        offset: u32,
        actual: &Argument<'_>,
        expected: &Argument<'_>,
        test_name: String,
        test: (u32, usize),
    ) -> bool {
        let Some(Expression::CallExpression(call)) = actual.as_expression() else {
            return false;
        };
        let Expression::Identifier(callee) = &call.callee else {
            return false;
        };
        let Some(export) = self.entries.get(callee.name.as_str()) else {
            return false;
        };
        let arguments = call
            .arguments
            .iter()
            .map(|argument| literal_value(argument.as_expression()?, 0))
            .collect::<Option<Vec<_>>>();
        let expected = expected
            .as_expression()
            .and_then(|expected| literal_value(expected, 0));
        let text = self
            .source
            .get(call.span.start as usize..call.span.end as usize);
        if let (Some(arguments), Some(expected), Some(text)) = (arguments, expected, text) {
            self.cases.push(Case {
                export: export.clone(),
                arguments,
                expected,
                call: text.split_whitespace().collect::<Vec<_>>().join(" "),
                test,
                test_name,
                file: self.file.clone(),
                line: line_of(self.source, offset),
            });
            return true;
        }
        false
    }
}

/// The actual and expected arguments of an exact assertion.
type Exact<'c, 'a> = Option<(&'c Argument<'a>, &'c Argument<'a>)>;
