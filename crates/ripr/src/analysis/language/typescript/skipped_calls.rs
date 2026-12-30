//! Calls of an owner that sit only in a skipped test (#20706).
//!
//! A skipped test gives no evidence, so an owner that only such a test calls
//! reads `no_static_path`. Saying that no test calls it sends the reader to
//! look for a missing test that is already written. This module finds the call,
//! so the finding can name it. Nothing here relates a test or changes a class.

use super::computed_module_loads::module_imports;
use super::parse::parse_on_worker;
use super::related_tests::ReExportIndex;
use super::source_type_for;
use super::tsconfig::TsAliasMap;
use super::types::{TypeScriptImport, TypeScriptOwner};
use oxc_ast::ast::{CallExpression, Expression, JSXElementName, JSXOpeningElement};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Registrations whose `.skip` form keeps the callback from running.
const SKIPPABLE: &[&str] = &["test", "it", "specify", "describe", "suite", "context"];
/// Jasmine and Jest names that are skipped forms themselves.
const SKIPPED: &[&str] = &["xit", "xtest", "xdescribe", "xcontext", "xspecify"];

/// The first call of the owner inside a skipped test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SkippedCall {
    pub(crate) test_file: PathBuf,
    /// 1-based line of the call.
    pub(crate) line: usize,
}

/// The workspace's test files that may skip a test, in path order. The imports
/// of each file are read once, on the first owner that asks for them.
pub(crate) struct SkippingTests<'a> {
    files: Vec<SkippingFile<'a>>,
}

struct SkippingFile<'a> {
    path: &'a PathBuf,
    source: &'a str,
    imports: OnceLock<Vec<TypeScriptImport>>,
}

impl<'a> SkippingTests<'a> {
    pub(crate) fn new(tests: impl IntoIterator<Item = (&'a PathBuf, &'a str)>) -> Self {
        let files = tests
            .into_iter()
            .filter(|(_, source)| may_skip_a_test(source))
            .map(|(path, source)| SkippingFile {
                path,
                source,
                imports: OnceLock::new(),
            })
            .collect();
        Self { files }
    }
}

/// The first skipped call of `owner` in `tests`. Only a plain exported
/// function or component is looked up, through an import that binds its own
/// declaration.
pub(crate) fn skipped_call_of(
    owner: &TypeScriptOwner,
    tests: &SkippingTests<'_>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<SkippedCall> {
    if owner.class_name.is_some() {
        return None;
    }
    tests.files.iter().find_map(|test| {
        let (file, source) = (test.path, test.source);
        let locals: Vec<String> = test
            .imports
            .get_or_init(|| module_imports(file, source).unwrap_or_default())
            .iter()
            .filter(|import| {
                source.contains(import.local.as_str())
                    && reexport_index.import_binds_owner(
                        file,
                        import,
                        owner,
                        alias_map,
                        workspace_root,
                    )
            })
            .map(|import| import.local.clone())
            .collect();
        let line = (!locals.is_empty()).then(|| skipped_call_line(file, source, locals))??;
        Some(SkippedCall {
            test_file: file.clone(),
            line,
        })
    })
}

fn may_skip_a_test(source: &str) -> bool {
    source.contains(".skip") || SKIPPED.iter().any(|name| source.contains(name))
}

fn skipped_call_line(file: &Path, source: &str, locals: Vec<String>) -> Option<usize> {
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut calls = SkippedCalls {
            locals: &locals,
            in_skipped: false,
            first: None,
        };
        calls.visit_program(&parsed.program);
        let before = source.get(..calls.first? as usize)?;
        Some(before.matches('\n').count() + 1)
    })
    .ok()
    .flatten()
}

struct SkippedCalls<'n> {
    locals: &'n [String],
    in_skipped: bool,
    first: Option<u32>,
}

impl SkippedCalls<'_> {
    fn record(&mut self, name: &str, at: u32) {
        if self.in_skipped && self.first.is_none() && self.locals.iter().any(|local| local == name)
        {
            self.first = Some(at);
        }
    }
}

impl<'a> Visit<'a> for SkippedCalls<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(callee) = &call.callee {
            self.record(&callee.name, callee.span.start);
        }
        let outer = self.in_skipped;
        self.in_skipped |= is_skipped_registration(&call.callee);
        walk::walk_call_expression(self, call);
        self.in_skipped = outer;
    }

    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
        if let JSXElementName::IdentifierReference(name) = &element.name {
            self.record(&name.name, name.span.start);
        }
        walk::walk_jsx_opening_element(self, element);
    }
}

/// `test.skip`, `describe.skip.each(rows)`, `xit`.
fn is_skipped_registration(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(name) => SKIPPED.contains(&name.name.as_str()),
        Expression::StaticMemberExpression(member) => {
            (member.property.name == "skip"
                && matches!(&member.object, Expression::Identifier(root)
                    if SKIPPABLE.contains(&root.name.as_str())))
                || is_skipped_registration(&member.object)
        }
        Expression::CallExpression(call) => is_skipped_registration(&call.callee),
        Expression::TaggedTemplateExpression(tagged) => is_skipped_registration(&tagged.tag),
        _ => false,
    }
}
