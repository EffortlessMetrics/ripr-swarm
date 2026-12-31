//! A test file that hands the changed function to a suite it imports
//! (#23476):
//!
//! ```js
//! import { dset } from '../src';
//! import arrays from './suites/arrays';
//! arrays(dset);
//! ```
//!
//! A suite declared in the test file itself is expanded and read (rule 13).
//! What an imported one checks is not, so this says "cannot tell", with the
//! names of the file and the call. It relates no test and credits none.

use super::{CallerReach, CallerReachIndex, Edge, Imported, Link, ModuleNames, RUNNERS, Uses};
use crate::analysis::language::typescript::discovery::is_test_file;
use crate::analysis::language::typescript::parse::parse_on_worker;
use crate::analysis::language::typescript::paths::normalized_path;
use crate::analysis::language::typescript::related_tests::normalized_module_path;
use crate::analysis::language::typescript::source_type_for;
use crate::analysis::language::typescript::types::TypeScriptOwner;
use oxc_ast::ast::{Argument, CallExpression, Expression, ObjectPropertyKind};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::collections::HashSet;
use std::path::Path;

/// Exports followed for one changed function, and test files parsed for it.
const MAX_EXPORTS: usize = 64;
const MAX_FILES: usize = 64;

impl CallerReachIndex<'_> {
    /// The first test file that hands `owner`, the class it belongs to, or a
    /// function of its module that uses it, to an imported suite.
    pub(crate) fn suite_handed_the_owner(&self, owner: &TypeScriptOwner) -> Option<CallerReach> {
        let name = owner.class_name.as_deref().unwrap_or(&owner.name);
        let module = normalized_module_path(&owner.file);
        let names = self.names_of(&owner.file)?;
        // A helper of the module is handed over with the functions that use it.
        let mut handed = vec![name];
        let mut next = 0usize;
        while let Some(name) = handed.get(next).copied() {
            next += 1;
            let uses = |uses: &Uses| uses.names.contains_key(name);
            for declared in &names.declarations {
                if !handed.contains(&declared.name.as_str())
                    && (uses(&declared.uses) || declared.members.iter().any(|(_, own)| uses(own)))
                {
                    handed.push(&declared.name);
                }
            }
        }
        let mut exports: Vec<(String, String)> = names
            .exports
            .iter()
            .filter(|(_, local)| handed.contains(&local.as_str()))
            .map(|(exported, _)| (module.clone(), exported.clone()))
            .collect();
        let mut seen: HashSet<(String, String)> = exports.iter().cloned().collect();
        let mut parsed = 0usize;
        let mut at = 0usize;
        while let Some((module, exported)) = exports.get(at).cloned() {
            at += 1;
            for file in self.importers().get(&module).into_iter().flatten() {
                let names = self.names_of(file)?;
                let links = names.from.get(&module).into_iter().flatten();
                let mut locals = Vec::new();
                for link in links {
                    match *link {
                        Link::Import(at) => {
                            let import = names.imports.get(at)?;
                            if import.imported.as_deref() == Some(exported.as_str()) {
                                locals.push(import.local.clone());
                            }
                        }
                        // `export { sum } from './sum'`, `export * from './sum'`
                        Link::Forward(_) | Link::Star => {
                            let onward = match *link {
                                Link::Forward(at) => names
                                    .forwards
                                    .get(at)
                                    .filter(|(_, from, _)| from.as_deref() == Some(&exported))
                                    .map(|(name, _, _)| name.clone()),
                                _ => Some(exported.clone()),
                            };
                            let onward = onward.map(|name| (normalized_module_path(file), name));
                            if let Some(onward) = onward
                                && exports.len() < MAX_EXPORTS
                                && seen.insert(onward.clone())
                            {
                                exports.push(onward);
                            }
                        }
                    }
                }
                if locals.is_empty() || !is_test_file(file) {
                    continue;
                }
                let suites = self.imported_suites(file, &names);
                if suites.is_empty() {
                    continue;
                }
                parsed += 1;
                if parsed > MAX_FILES {
                    return None;
                }
                let source = *self.graph.sources.get(&normalized_path(file))?;
                if let Some(suite) = suite_called_with(file, source, &locals, &suites) {
                    return Some(CallerReach {
                        caller: format!("{suite}({})", locals[0]),
                        test_file: file.to_path_buf(),
                        setup: false,
                    });
                }
            }
        }
        None
    }

    /// The local names under which `file` imports suites: anything from a
    /// module of test code that asserts, or a barrel of such modules, and a
    /// package or a name called a suite.
    fn imported_suites(&self, file: &Path, names: &ModuleNames) -> Vec<String> {
        let is_suite = |import: &&Imported| {
            if RUNNERS.contains(&import.source.as_str()) {
                return false;
            }
            match self.graph.resolve(file, &import.source) {
                Edge::Module(module) => self.holds_checks(&module, true),
                _ => [&import.source, &import.local]
                    .iter()
                    .any(|name| name.to_ascii_lowercase().contains("suite")),
            }
        };
        let imports = names.imports.iter().filter(is_suite);
        imports.map(|import| import.local.clone()).collect()
    }

    /// Whether `module` is test code that asserts, or a barrel of such files
    /// (`export { default as Arrays } from './array'`).
    fn holds_checks(&self, module: &str, follow: bool) -> bool {
        let Some((at, source)) = self.graph.module(module) else {
            return false;
        };
        if !is_test_file(at) {
            return false;
        }
        if source.contains("expect") || source.contains("assert") {
            return true;
        }
        follow
            && self.names_of(at).is_some_and(|names| {
                names
                    .from
                    .iter()
                    .filter(|(_, links)| {
                        links
                            .iter()
                            .any(|link| matches!(link, Link::Forward(_) | Link::Star))
                    })
                    .any(|(next, _)| self.holds_checks(next, false))
            })
    }
}

/// The suite of `suites` that a call of `source` hands one of `locals`, bare
/// or as a property of an object.
fn suite_called_with(
    file: &Path,
    source: &str,
    locals: &[String],
    suites: &[String],
) -> Option<String> {
    let (locals, suites) = (locals.to_vec(), suites.to_vec());
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut handed = Handed {
            locals,
            suites,
            found: None,
        };
        handed.visit_program(&parsed.program);
        handed.found
    })
    .ok()
    .flatten()
}

struct Handed {
    locals: Vec<String>,
    suites: Vec<String>,
    found: Option<String>,
}

impl Handed {
    fn is_owner(&self, value: Option<&Expression<'_>>) -> bool {
        matches!(value.map(Expression::get_inner_expression),
            Some(Expression::Identifier(name)) if self.locals.iter().any(|it| it == name.name.as_str()))
    }
}

impl<'a> Visit<'a> for Handed {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let suite = match call.callee.get_inner_expression() {
            Expression::Identifier(name) => Some((name, None)),
            // `suites.arrays(dset)` of `import * as suites`
            Expression::StaticMemberExpression(member) => match &member.object {
                Expression::Identifier(name) => Some((name, Some(&member.property.name))),
                _ => None,
            },
            _ => None,
        }
        .filter(|(name, _)| self.suites.iter().any(|suite| suite == name.name.as_str()))
        .map(|(name, member)| match member {
            Some(member) => format!("{}.{member}", name.name),
            None => name.name.to_string(),
        });
        let handed = call.arguments.iter().any(|argument| match argument {
            Argument::ObjectExpression(object) => object.properties.iter().any(|property| {
                matches!(property, ObjectPropertyKind::ObjectProperty(property)
                    if self.is_owner(Some(&property.value)))
            }),
            argument => self.is_owner(argument.as_expression()),
        });
        if handed && self.found.is_none() {
            self.found = suite;
        }
        walk::walk_call_expression(self, call);
    }
}
