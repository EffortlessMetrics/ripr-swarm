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
use oxc_ast::ast::VariableDeclarationKind;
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
/// the statements the evaluator runs.
const REFLECTIVE: [&str; 12] = [
    "globalThis",
    "global",
    "window",
    "self",
    "eval",
    "Function",
    "prototype",
    "__proto__",
    "defineProperty",
    "Reflect",
    "with",
    // Hoisted past the block that declares it.
    "var",
];

/// `Math` and `Number` appear only as the object of a property read, and no
/// reflective name appears at all.
fn module_text_is_closed(source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    identifier_tokens(&masked).all(|(token, after)| {
        !REFLECTIVE.contains(&token)
            && (!matches!(token, "Math" | "Number") || after.trim_start().starts_with('.'))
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
            if let Expression::Identifier(id) = object
                && matches!(id.name.as_str(), "Math" | "Number")
            {
                self.unsupported = true;
            }
        }
    }
    impl<'a> Visit<'a> for Writes {
        fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
            match target {
                AssignmentTarget::AssignmentTargetIdentifier(id) => {
                    self.names.push(id.name.to_string());
                }
                AssignmentTarget::ArrayAssignmentTarget(_)
                | AssignmentTarget::ObjectAssignmentTarget(_) => self.unsupported = true,
                AssignmentTarget::StaticMemberExpression(member) => {
                    self.built_in_member(&member.object);
                }
                AssignmentTarget::ComputedMemberExpression(member) => {
                    self.built_in_member(&member.object);
                }
                _ => {}
            }
            walk::walk_assignment_target(self, target);
        }

        fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
            if unary.operator == oxc_ast::ast::UnaryOperator::Delete
                && let Some(member) = unary.argument.as_member_expression()
            {
                self.built_in_member(member.object());
            }
            walk::walk_unary_expression(self, unary);
        }

        fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
            if let Some(Expression::Identifier(id)) = target
                .as_member_expression()
                .map(oxc_ast::ast::MemberExpression::object)
                && matches!(id.name.as_str(), "Math" | "Number")
            {
                self.unsupported = true;
            }
            if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
                self.names.push(id.name.to_string());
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
            .any(|name| top.contains(name) || RUNNER_NAMES.contains(&name.as_str()))
}

/// Globals a case is registered or asserted through.
const RUNNER_NAMES: [&str; 5] = ["describe", "it", "test", "expect", "assert"];

/// Globals a literal in a test is read as.
const LITERAL_NAMES: [&str; 3] = ["undefined", "NaN", "Infinity"];

/// Whether an import from `from` may bind `local`: a name the reader reads as
/// a literal is never imported, and a name it registers or asserts through
/// comes only from the runner that exports it.
fn import_keeps_meaning(local: &str, exported: Option<&str>, from: &str) -> bool {
    match local {
        "describe" | "it" | "test" => {
            TEST_MODULES.contains(&from)
                && (exported == Some(local) || (from == "node:test" && exported == Some("default")))
        }
        "expect" => matches!(from, "vitest" | "@jest/globals") && exported == Some(local),
        "assert" => TEST_MODULES.contains(&from),
        _ => !LITERAL_NAMES.contains(&local),
    }
}

/// Test-runner and assertion modules a read test file may import.
const TEST_MODULES: [&str; 9] = [
    "vitest",
    "@jest/globals",
    "mocha",
    "chai",
    "node:test",
    "node:assert",
    "node:assert/strict",
    "assert",
    "assert/strict",
];

/// Names that mock, stub, focus, skip or patch what a test calls. A setup
/// hook can skip the test that follows it.
const INTERFERING: [&str; 24] = [
    "before",
    "beforeAll",
    "beforeEach",
    "vi",
    // The alias `vitest` exports for `vi`, and the stubs it offers, which
    // name what they replace in a string.
    "vitest",
    "stubGlobal",
    "stubEnv",
    "jest",
    "mock",
    "spyOn",
    "sinon",
    "extend",
    "addEqualityTesters",
    "only",
    "fit",
    "fdescribe",
    "rewire",
    "proxyquire",
    "esmock",
    "testdouble",
    "skip",
    "skipIf",
    "runIf",
    "process",
];

fn test_text_is_closed(source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    module_text_is_closed(source)
        && identifier_tokens(&masked).all(|(token, _)| !INTERFERING.contains(&token))
}

/// Objects whose members decide what a test asserts or calls.
const RUNNER_OBJECTS: [&str; 5] = ["expect", "assert", "vi", "vitest", "jest"];

/// Whether every use of a runner object, and of any name a test module exports,
/// is the root of a call through members written out. A computed key, an alias,
/// an assignment or a renaming binding would change a matcher or a module under
/// a name the token scan above cannot see.
fn runner_members_are_written(program: &oxc_ast::ast::Program<'_>, imports: &TestImports) -> bool {
    struct Reach<'n> {
        guarded: BTreeSet<&'n str>,
        named: usize,
        called: usize,
        renamed: bool,
    }
    impl Reach<'_> {
        fn guards(&self, name: &str) -> bool {
            self.guarded.contains(name)
        }
    }
    impl<'a> Visit<'a> for Reach<'_> {
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            self.named += usize::from(self.guards(&id.name));
        }
        // `context.expect` names the object as well as the bare identifier.
        fn visit_static_member_expression(
            &mut self,
            member: &oxc_ast::ast::StaticMemberExpression<'a>,
        ) {
            self.named += usize::from(self.guards(&member.property.name));
            walk::walk_static_member_expression(self, member);
        }
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            let mut callee = call.callee.get_inner_expression();
            while let Expression::StaticMemberExpression(member) = callee {
                self.called += usize::from(self.guards(&member.property.name));
                callee = member.object.get_inner_expression();
            }
            if let Expression::Identifier(id) = callee {
                self.called += usize::from(self.guards(&id.name));
            }
            walk::walk_call_expression(self, call);
        }
        // `({ expect: e }) => e['extend']` renames a runner object.
        fn visit_binding_property(&mut self, property: &oxc_ast::ast::BindingProperty<'a>) {
            self.renamed |= property.computed
                || (!property.shorthand
                    && property
                        .key
                        .static_name()
                        .is_some_and(|name| self.guards(&name)));
            walk::walk_binding_property(self, property);
        }
    }
    let exported = imports
        .bound
        .iter()
        .filter(|name| !imports.entries.contains_key(*name))
        .map(String::as_str);
    let mut reach = Reach {
        guarded: RUNNER_OBJECTS.into_iter().chain(exported).collect(),
        named: 0,
        called: 0,
        renamed: false,
    };
    reach.visit_program(program);
    !reach.renamed && reach.named == reach.called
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

/// Imports of a test file: each local name bound to an export of the owner's
/// module, and every local name an import binds.
struct TestImports {
    entries: HashMap<String, String>,
    bound: BTreeSet<String>,
    assert_objects: BTreeSet<String>,
}

fn test_imports(
    program: &oxc_ast::ast::Program<'_>,
    owner_specifiers: &BTreeSet<String>,
) -> Option<TestImports> {
    let mut imports = TestImports {
        entries: HashMap::new(),
        bound: BTreeSet::new(),
        assert_objects: BTreeSet::new(),
    };
    for statement in &program.body {
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        if import.import_kind.is_type() {
            continue;
        }
        let from = import.source.value.as_str();
        let owner = owner_specifiers.contains(from);
        if !owner && !TEST_MODULES.contains(&from) {
            return None;
        }
        // A bare `import './x'` of the owner's module adds no binding.
        for specifier in import.specifiers.iter().flatten() {
            let (local, exported) = match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                    if specifier.import_kind.is_type() {
                        continue;
                    }
                    (
                        specifier.local.name.to_string(),
                        Some(specifier.imported.name().to_string()),
                    )
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => (
                    specifier.local.name.to_string(),
                    Some("default".to_string()),
                ),
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                    (specifier.local.name.to_string(), None)
                }
            };
            if !import_keeps_meaning(&local, exported.as_deref(), from) {
                return None;
            }
            imports.bound.insert(local.clone());
            if owner {
                if let Some(exported) = exported {
                    imports.entries.insert(local, exported);
                }
            } else if from.contains("assert")
                && exported.as_deref().is_none_or(|name| name == "default")
            {
                imports.assert_objects.insert(local);
            }
        }
    }
    Some(imports)
}

/// No declaration other than an import binds a name a case is read through.
fn names_are_unshadowed(program: &oxc_ast::ast::Program<'_>, imports: &TestImports) -> bool {
    #[derive(Default)]
    struct Bindings {
        names: Vec<String>,
    }
    impl<'a> Visit<'a> for Bindings {
        fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.names.push(id.name.to_string());
        }
    }
    let mut bindings = Bindings::default();
    bindings.visit_program(program);
    bindings.names.iter().all(|name| {
        let guarded = RUNNER_NAMES.contains(&name.as_str())
            || LITERAL_NAMES.contains(&name.as_str())
            || imports.entries.contains_key(name)
            || imports.assert_objects.contains(name);
        // An import's own binding identifier is visited too.
        !guarded
            || (imports.bound.contains(name)
                && bindings.names.iter().filter(|other| *other == name).count() == 1)
    })
}

/// Runner settings under which a test may not run, or may not run this
/// module: none is read further here.
const RUNNER_SETTINGS: [&str; 7] = [
    "setupFiles",
    "setupFilesAfterEnv",
    "setupTestFrameworkScriptFile",
    "globalSetup",
    "automock",
    "exclude",
    "testPathIgnorePatterns",
];

/// Whether no runner config beside or above `file` names one of
/// `RUNNER_SETTINGS`.
fn runner_config_is_plain(root: &Path, file: &Path) -> bool {
    let plain = |text: &str| !RUNNER_SETTINGS.iter().any(|key| text.contains(key));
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
        .filter_map(|config| read_source(root, &config))
        .all(|text| plain(&text));
        in_config
            && read_source(root, &directory.join("package.json")).is_none_or(|text| {
                serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|package| {
                    package
                        .get("jest")
                        .is_none_or(|jest| plain(&jest.to_string()))
                })
            })
    })
}

/// The exact assertions of the related `tests` of one file.
fn test_file_cases(
    root: &Path,
    file: &Path,
    tests: &[(usize, String)],
    owner_file: &Path,
) -> Vec<Case> {
    let Some(source) = read_source(root, file) else {
        return Vec::new();
    };
    if !test_text_is_closed(&source) || !runner_config_is_plain(root, file) {
        return Vec::new();
    }
    let specifiers = {
        let text = source.clone();
        parse_on_worker(file, "", move |file, _, allocator| {
            Parser::new(allocator, &text, source_type_for(file))
                .parse()
                .program
                .body
                .iter()
                .filter_map(|statement| match statement {
                    Statement::ImportDeclaration(import) => Some(import.source.value.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    };
    let owner_specifiers: BTreeSet<String> = specifiers
        .into_iter()
        .filter(|specifier| resolves_only_to(root, file, specifier, owner_file))
        .collect();
    if owner_specifiers.is_empty() {
        return Vec::new();
    }
    let (path, tests) = (file.to_path_buf(), tests.to_vec());
    parse_on_worker(file, "", move |file, _, allocator| {
        let parsed = Parser::new(allocator, &source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return Vec::new();
        }
        let Some(imports) = test_imports(&parsed.program, &owner_specifiers) else {
            return Vec::new();
        };
        if !names_are_unshadowed(&parsed.program, &imports)
            || !rebinds_nothing(&parsed.program)
            || !runner_members_are_written(&parsed.program, &imports)
            || !registers_all(&parsed.program.body, 0)
        {
            return Vec::new();
        }
        let mut reader = CaseReader {
            source: &source,
            file: path,
            tests,
            imports,
            cases: Vec::new(),
        };
        reader.suite(&parsed.program.body, 0);
        reader.cases
    })
    .unwrap_or_default()
}

struct CaseReader<'s> {
    source: &'s str,
    file: PathBuf,
    tests: Vec<(usize, String)>,
    imports: TestImports,
    cases: Vec<Case>,
}

/// The function a `describe` / `it` call runs: exactly a title and a
/// parameterless callback, with an optional numeric timeout.
fn suite_callback<'p, 'a>(
    call: &'p oxc_ast::ast::CallExpression<'a>,
) -> Option<&'p oxc_ast::ast::FunctionBody<'a>> {
    let (title, callback) = match call.arguments.as_slice() {
        [title, callback] => (title, callback),
        [title, callback, Argument::NumericLiteral(_)] => (title, callback),
        _ => return None,
    };
    if !matches!(
        title,
        Argument::StringLiteral(_) | Argument::TemplateLiteral(_)
    ) {
        return None;
    }
    match callback {
        Argument::ArrowFunctionExpression(arrow)
            if arrow.params.items.is_empty() && arrow.params.rest.is_none() =>
        {
            Some(&arrow.body)
        }
        Argument::FunctionExpression(function)
            if function.params.items.is_empty()
                && function.params.rest.is_none()
                && !function.generator =>
        {
            function.body.as_deref()
        }
        _ => None,
    }
}

/// Whether loading the file, and running every `describe` body in it,
/// provably reaches every registration: nothing else is allowed, so nothing
/// can return, throw or branch past a test.
fn registers_all(statements: &[Statement<'_>], depth: usize) -> bool {
    statements.iter().all(|statement| match statement {
        Statement::EmptyStatement(_)
        | Statement::FunctionDeclaration(_)
        | Statement::TSTypeAliasDeclaration(_)
        | Statement::TSInterfaceDeclaration(_) => true,
        // `test_imports` has read the sources; only the file's top has them.
        Statement::ImportDeclaration(_) => depth == 0,
        Statement::VariableDeclaration(declaration) => literal_declaration(declaration),
        Statement::ExpressionStatement(statement) => {
            let Expression::CallExpression(call) = &statement.expression else {
                return false;
            };
            let Expression::Identifier(callee) = &call.callee else {
                return false;
            };
            match callee.name.as_str() {
                "it" | "test" => registration_arguments(call),
                "describe" => {
                    depth < 8
                        && registration_arguments(call)
                        && !async_callback(call)
                        && suite_callback(call)
                            .is_some_and(|body| registers_all(&body.statements, depth + 1))
                }
                _ => false,
            }
        }
        _ => false,
    })
}

/// Jest refuses a `describe` that returns a promise.
fn async_callback(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    match call.arguments.get(1) {
        Some(Argument::ArrowFunctionExpression(arrow)) => arrow.r#async,
        Some(Argument::FunctionExpression(function)) => function.r#async,
        _ => false,
    }
}

/// A written title, a function and at most a numeric timeout: evaluating
/// them runs no code.
fn registration_arguments(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    let (title, callback) = match call.arguments.as_slice() {
        [title, callback] => (title, callback),
        [title, callback, Argument::NumericLiteral(_)] => (title, callback),
        _ => return false,
    };
    let written = match title {
        Argument::StringLiteral(_) => true,
        Argument::TemplateLiteral(template) => template.expressions.is_empty(),
        _ => false,
    };
    written
        && !call.optional
        && matches!(
            callback,
            Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
        )
}

/// `const` / `let` names bound to literals, which cannot throw.
fn literal_declaration(declaration: &VariableDeclaration<'_>) -> bool {
    matches!(
        declaration.kind,
        VariableDeclarationKind::Const | VariableDeclarationKind::Let
    ) && declaration.declarations.iter().all(|declarator| {
        matches!(declarator.id, BindingPattern::BindingIdentifier(_))
            && declarator
                .init
                .as_ref()
                .is_some_and(|init| literal_value(init, 0).is_some())
    })
}

impl CaseReader<'_> {
    /// Walk a body `registers_all` has accepted.
    fn suite(&mut self, statements: &[Statement<'_>], depth: usize) {
        for statement in statements {
            let Statement::ExpressionStatement(statement) = statement else {
                continue;
            };
            let Expression::CallExpression(call) = &statement.expression else {
                continue;
            };
            let Expression::Identifier(callee) = &call.callee else {
                continue;
            };
            let Some(body) = suite_callback(call) else {
                continue;
            };
            match callee.name.as_str() {
                "describe" if depth < 8 => self.suite(&body.statements, depth + 1),
                "it" | "test" => {
                    let line = line_of(self.source, call.span.start);
                    let name = self
                        .tests
                        .iter()
                        .find(|(test_line, _)| *test_line == line)
                        .map(|(_, name)| name.clone());
                    if let Some(name) = name {
                        self.test(body, &name, call.span.start);
                    }
                }
                _ => {}
            }
        }
    }

    /// Read assertions while every earlier statement of the test is a read
    /// assertion (`decide` requires it to pass) or a literal declaration, so
    /// none can skip or end it.
    fn test(&mut self, body: &oxc_ast::ast::FunctionBody<'_>, name: &str, test: u32) {
        let mut place = 0;
        for statement in &body.statements {
            match statement {
                Statement::ExpressionStatement(statement) => {
                    let Expression::CallExpression(call) = &statement.expression else {
                        return;
                    };
                    if !self.assertion(call, name, (test, place)) {
                        return;
                    }
                    place += 1;
                }
                Statement::VariableDeclaration(declaration) if literal_declaration(declaration) => {
                }
                _ => return,
            }
        }
    }

    /// Record `call` as a case; `false` when it is not one this reads.
    fn assertion(
        &mut self,
        call: &oxc_ast::ast::CallExpression<'_>,
        name: &str,
        test: (u32, usize),
    ) -> bool {
        match &call.callee {
            Expression::StaticMemberExpression(member) => {
                let mut object = &member.object;
                // `expect(x).not.toBe(y)`, `expect(x).to.equal(y)`.
                let direct = matches!(object, Expression::CallExpression(_));
                while let Expression::StaticMemberExpression(inner) = object {
                    object = &inner.object;
                }
                match object {
                    Expression::CallExpression(subject) if matches!(&subject.callee, Expression::Identifier(id) if id.name == "expect") =>
                    {
                        if direct
                            && matches!(
                                member.property.name.as_str(),
                                "toBe" | "toEqual" | "toStrictEqual"
                            )
                            && let [actual] = subject.arguments.as_slice()
                            && let [expected] = call.arguments.as_slice()
                        {
                            return self.record(call.span.start, actual, expected, name, test);
                        }
                        false
                    }
                    // `assert.other.strictEqual` is not the imported one.
                    Expression::Identifier(id)
                        if matches!(member.object, Expression::Identifier(_))
                            && self.imports.assert_objects.contains(id.name.as_str()) =>
                    {
                        if matches!(
                            member.property.name.as_str(),
                            "strictEqual" | "deepStrictEqual"
                        ) && let [actual, expected, rest @ ..] = call.arguments.as_slice()
                            // A message argument runs before the comparison.
                            && rest.iter().all(|message| matches!(message, Argument::StringLiteral(_)))
                        {
                            return self.record(call.span.start, actual, expected, name, test);
                        }
                        false
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn record(
        &mut self,
        offset: u32,
        actual: &Argument<'_>,
        expected: &Argument<'_>,
        name: &str,
        test: (u32, usize),
    ) -> bool {
        let Some(Expression::CallExpression(call)) = actual.as_expression() else {
            return false;
        };
        let Expression::Identifier(callee) = &call.callee else {
            return false;
        };
        let Some(export) = self.imports.entries.get(callee.name.as_str()) else {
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
                test_name: name.to_string(),
                file: self.file.clone(),
                line: line_of(self.source, offset),
            });
            return true;
        }
        false
    }
}
