//! Whether any test can read what the owner prints (#17962).
//!
//! `effect_alignment::test_may_read_effect` finds a test that captures output
//! by a known name (`capsys`, `redirect_stdout`, `sys.stdout`). A test can
//! also capture it through a class of its own (`with Tape() as tape:`), hand
//! the owner an object that does, or call another function of the owner's
//! module that prints the same text. A test is known not to read the output
//! only when every name it uses, in its body and in the same-file helpers it
//! calls, is one of:
//!
//! - its own local or argument, which then holds a value of the others;
//! - a builtin, `pytest`, `unittest`, `asyncio` or a standard module of
//!   `stream_write::QUIET_MODULES`;
//! - a definition of the owner's module that captures nothing
//!   (`stream_write::Definitions`);
//! - a scalar constant of the test file.
//!
//! Every other name, a class of the test file included, reads as a possible
//! capture and keeps the credit.

use super::effect_alignment::{ChangedEffect, NON_CAPTURING_FIXTURES, test_may_read_effect};
use super::module_constants::{mentions_identifier, visit_exprs_in_statements, visit_statements};
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, import_source_module_matches_owner,
    owner_import_modules_for,
};
use super::result_unread_store::{callers_of, dotted, setup_may_read};
use super::sink_alignment::parse_test_function_scope;
use super::stream_write::{
    Definitions, QUIET_BUILTINS, QUIET_MODULES, is_builtin_class, root_name,
};
use super::{PythonImport, PythonOwner, PythonTest};
use rustpython_parser::ast::{ExceptHandler, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::collections::HashSet;

/// Whether none of the tests that may run the changed line reads what it
/// prints. `strict` is for a print under a loop or a branch: no setup code may
/// run around the tests, and no test of the module may read any output.
/// Otherwise a test that calls the owner and captures output by a known name
/// is left to the per-test gate.
pub(super) fn no_test_reads_output(
    source: &str,
    owner: &PythonOwner,
    related: &[PythonRelatedCandidate<'_>],
    tests: &[PythonTest],
    strict: bool,
) -> bool {
    let related: HashSet<*const PythonTest> = related
        .iter()
        // A test related by file or test name alone runs the owner only when
        // it names it.
        .filter(|candidate| {
            !matches!(
                candidate.relation,
                PythonRelationKind::SameStem | PythonRelationKind::TestNameSimilarity
            )
        })
        .map(|candidate| std::ptr::from_ref(candidate.test))
        .collect();
    let callers = callers_of(source, owner);
    let stem = owner
        .file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let mut definitions = None;
    tests.iter().all(|test| {
        let names = |name: &str| {
            mentions_identifier(&test.body_text, name)
                || test
                    .replacing_helpers
                    .iter()
                    .any(|helper| mentions_identifier(helper, name))
        };
        let names_owner = names(&owner.name);
        let runs_owner = related.contains(&std::ptr::from_ref(test))
            || (names_owner || callers.iter().any(|caller| names(caller)))
                && uses_owner_module(test, owner);
        let reads_by_name = [ChangedEffect::Stdout, ChangedEffect::Stderr]
            .iter()
            .any(|effect| test_may_read_effect(effect, test, owner));
        if strict {
            // A test may run the module as a script in another process,
            // without naming the function.
            let reads_output = reads_by_name
                || [
                    "check_output",
                    "getoutput",
                    "popen",
                    "subprocess",
                    "doctest",
                ]
                .iter()
                .any(|word| test.body_text.contains(word));
            if reads_output {
                return !(runs_owner || names(stem) || uses_owner_module(test, owner));
            }
        }
        if !runs_owner {
            return true;
        }
        if reads_by_name {
            return names_owner;
        }
        let definitions = definitions.get_or_insert_with(|| Definitions::of(source));
        !(strict && setup_may_read(test, owner))
            && Reader {
                test,
                owner,
                definitions,
                strict,
            }
            .cannot_capture()
    })
}

/// Whether the test's file is the owner's or imports from it.
fn uses_owner_module(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.file == owner.file
        || test.imports.iter().any(|import| {
            import_source_module_matches_owner(import, owner, &test.file)
                || is_owner_module(import, owner, test)
        })
}

/// `import tool` or `from pkg import tool` of the owner's module.
fn is_owner_module(import: &PythonImport, owner: &PythonOwner, test: &PythonTest) -> bool {
    let module = if import.source_module.is_empty() {
        import.imported.clone()
    } else {
        format!("{}.{}", import.source_module, import.imported)
    };
    owner_import_modules_for(owner, &test.file).contains(&module)
}

struct Reader<'a> {
    test: &'a PythonTest,
    owner: &'a PythonOwner,
    definitions: &'a Definitions,
    /// The owner's own class must be known not to capture output as well.
    strict: bool,
}

impl Reader<'_> {
    fn cannot_capture(&self) -> bool {
        let test = self.test;
        // Read as a possible capture like a name the scan cannot follow.
        let opaque = |text: &str| {
            ["getfixturevalue", "usefixtures", "popen", "subprocess"]
                .iter()
                .any(|word| text.contains(word))
        };
        !opaque(&test.body_text)
            && test.fixtures.iter().all(|fixture| {
                NON_CAPTURING_FIXTURES.contains(&fixture.as_str())
                    || test.takes_parametrize_value(fixture)
            })
            && test.decorators.iter().all(|decorator| {
                let root = decorator
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .next()
                    .unwrap_or_default();
                !opaque(decorator) && self.names_no_capture(root)
            })
            && std::iter::once(&test.body_text)
                .chain(&test.replacing_helpers)
                .all(|text| !opaque(text) && self.body_cannot_capture(text))
    }

    fn body_cannot_capture(&self, text: &str) -> bool {
        let Some((arguments, body)) = parse_test_function_scope(text) else {
            return false;
        };
        let mut bound = arguments;
        // `import app.tool` is written `app.tool.check(...)`.
        let modules: Vec<&str> = self
            .test
            .imports
            .iter()
            .filter(|import| is_owner_module(import, self.owner, self.test))
            .map(|import| import.alias.as_str())
            .collect();
        let mut named: Vec<(TextRange, String)> = Vec::new();
        let mut through_module: Vec<TextRange> = Vec::new();
        let mut captures = false;
        visit_statements(&body, &mut |statement| match statement {
            Stmt::Try(stmt) => {
                for handler in &stmt.handlers {
                    let ExceptHandler::ExceptHandler(handler) = handler;
                    bound.extend(handler.name.iter().map(ToString::to_string));
                }
            }
            // A nested scope, a pattern or a changed binding is not followed.
            Stmt::FunctionDef(_)
            | Stmt::AsyncFunctionDef(_)
            | Stmt::ClassDef(_)
            | Stmt::Match(_)
            | Stmt::Global(_) => captures = true,
            _ => {}
        });
        visit_exprs_in_statements(&body, &mut |expr| match expr {
            Expr::Name(name) if name.ctx.is_store() => bound.push(name.id.to_string()),
            Expr::Name(name) => named.push((name.range(), name.id.to_string())),
            Expr::Lambda(lambda) => {
                let arguments = &lambda.args;
                bound.extend(
                    arguments
                        .posonlyargs
                        .iter()
                        .chain(&arguments.args)
                        .chain(&arguments.kwonlyargs)
                        .map(|argument| argument.def.arg.to_string()),
                );
            }
            Expr::Attribute(attribute) => {
                let name = attribute.attr.as_str();
                captures |= self.captures_as_attribute(name);
                if let Some(path) = dotted(&attribute.value) {
                    if path == "self" {
                        captures |= !(name.starts_with("assert")
                            || matches!(name, "subTest" | "fail" | "skipTest")
                            || self.is_helper(name)
                            || name == self.owner.name);
                    } else if modules.contains(&path.as_str())
                        && let Some(root) = root_range(&attribute.value)
                        && self.definition_is_quiet(name)
                    {
                        through_module.push(root);
                    }
                }
            }
            _ => {}
        });
        !captures
            && named.iter().all(|(range, name)| {
                name == "self"
                    || bound.contains(name)
                    || through_module.contains(range)
                    || self.names_no_capture(name)
            })
    }

    /// A definition of the owner's module that may capture output, reached
    /// through any object.
    fn captures_as_attribute(&self, name: &str) -> bool {
        self.definitions.defined.iter().any(|other| other == name)
            && !self.definition_is_quiet(name)
    }

    fn definition_is_quiet(&self, name: &str) -> bool {
        name == self.owner.name
            || !self.strict && name == self.owner.class_path
            || self.definitions.quiet.iter().any(|other| other == name)
    }

    /// Whether the test calls a function or method of its own file by `name`;
    /// its text is read like the test's.
    fn is_helper(&self, name: &str) -> bool {
        self.test.replacing_helpers.iter().any(|helper| {
            helper
                .trim_start()
                .trim_start_matches("async ")
                .strip_prefix("def ")
                .and_then(|rest| rest.strip_prefix(name))
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        })
    }

    /// Whether a name the test does not bind itself is known to capture
    /// nothing.
    fn names_no_capture(&self, name: &str) -> bool {
        let test = self.test;
        let rebinding = &test.constant_rebinding;
        let imports: Vec<&PythonImport> = test
            .imports
            .iter()
            .filter(|import| {
                import.alias == name
                    || import.source_module.is_empty()
                        && import.alias.split('.').next() == Some(name)
            })
            .collect();
        if !imports.is_empty() {
            return imports.iter().all(|import| self.import_is_quiet(import));
        }
        QUIET_BUILTINS.contains(&name)
            || is_builtin_class(name)
            || self.is_helper(name)
            || rebinding
                .module_constants
                .iter()
                .any(|constant| constant.name == name)
            // `from tool import *`, or a test beside the owner.
            || self.definition_is_quiet(name)
                && (test.file == self.owner.file
                    || test.imports.iter().any(|import| {
                        import.imported == "*"
                            && import_source_module_matches_owner(import, self.owner, &test.file)
                    }))
    }

    fn import_is_quiet(&self, import: &PythonImport) -> bool {
        let module = if import.source_module.is_empty() {
            &import.imported
        } else {
            &import.source_module
        };
        let root = module.split('.').next().unwrap_or_default();
        QUIET_MODULES.contains(&root)
            || matches!(
                root,
                "pytest" | "unittest" | "asyncio" | "types" | "warnings"
            )
            || self.definition_is_quiet(&import.imported)
                && import_source_module_matches_owner(import, self.owner, &self.test.file)
    }
}

/// The range of the name a dotted path starts from.
fn root_range(expr: &Expr) -> Option<TextRange> {
    root_name(expr)?;
    let mut node = expr;
    while let Expr::Attribute(attribute) = node {
        node = &attribute.value;
    }
    Some(node.range())
}

#[cfg(test)]
mod tests;
