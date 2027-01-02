//! Another function under the changed function's name in a test file (#23649).
//!
//! ```js
//! import { pick as mm } from '../src/pick';   // changed
//! import { pick } from '../src/zz';
//! test('a', () => { mm(9); expect(pick(3)).toBe(0); });
//! ```
//!
//! The witnesses look for the owner by its own name beside the locals that
//! lead to it. Where the test file gives that name to another function, they
//! read a copy of the test in which that function has another spelling of the
//! same length, so every offset still holds.

use super::classifier::ts_mask_literals_and_comments;
use super::offpath_mocks::{ModuleGraphInputs, import_specifiers};
use super::paths::normalized_path;
use super::related_tests::{
    ImportSourceResolution, ReExportIndex, import_source_resolution, is_javascript_identifier_char,
    normalized_relative_import_module, strip_typescript_module_extension,
};
use super::then_handler_rejected::{WorkspaceReach, is_external_package};
use super::types::{TypeScriptImport, TypeScriptOwner, TypeScriptRelatedCandidate, TypeScriptTest};
use std::borrow::Cow;
use std::sync::OnceLock;

/// The copies of one run. They live as long as the tests they stand for.
#[derive(Default)]
pub(super) struct RenamedTests {
    first: OnceLock<Box<Kept>>,
}

struct Kept {
    test: TypeScriptTest,
    next: OnceLock<Box<Kept>>,
}

impl RenamedTests {
    fn keep(&self, test: TypeScriptTest) -> &TypeScriptTest {
        let mut slot = &self.first;
        while let Some(kept) = slot.get() {
            slot = &kept.next;
        }
        let kept = slot.get_or_init(|| {
            let next = OnceLock::new();
            Box::new(Kept { test, next })
        });
        &kept.test
    }
}

/// Exchange each candidate whose file gives the name of `owner` to another
/// function for a copy with that function renamed.
pub(super) fn set_rivals_apart<'a>(
    candidates: &mut [TypeScriptRelatedCandidate<'a>],
    owner: &TypeScriptOwner,
    reexports: &ReExportIndex,
    inputs: &ModuleGraphInputs<'_>,
    renamed: &'a RenamedTests,
) {
    if owner.class_name.is_some() {
        return;
    }
    let mut read: Vec<(&std::path::Path, bool)> = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        let known = read.iter().find(|(file, _)| *file == test.file);
        let rival = known.map_or_else(
            || names_a_rival(test, owner, reexports, inputs),
            |(_, rival)| *rival,
        );
        if known.is_none() {
            read.push((&test.file, rival));
        }
        if rival && let Some(copy) = without_the_name(test, &owner.name) {
            candidate.test = renamed.keep(copy);
        }
    }
}

/// Whether the owner's name is another function in the file of `test`, while a
/// second import may lead to the owner.
fn names_a_rival(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexports: &ReExportIndex,
    inputs: &ModuleGraphInputs<'_>,
) -> bool {
    let (alias_map, root) = (inputs.alias_map, inputs.workspace_root);
    let leads = |import: &TypeScriptImport| {
        let imported = import.imported.as_deref().unwrap_or("default");
        import_source_resolution(&test.file, &import.source, owner, alias_map, root)
            == ImportSourceResolution::OwnerModule
            || reexports.resolve_to_owner(test, &import.source, imported, owner, alias_map, root)
    };
    let (own, others): (Vec<_>, Vec<_>) = test
        .imports_in_file
        .iter()
        .partition(|import| import.local == owner.name);
    if !others.into_iter().any(leads) {
        return false;
    }
    let external = |file: &std::path::Path, specifier: &str| {
        let reach = WorkspaceReach {
            sources: None,
            reexport_index: reexports,
            alias_map,
            workspace_root: root,
        };
        is_external_package(file, specifier, reach)
    };
    if own.is_empty() {
        // `const pick = (n) => 0;` in the test file, not `(n) => mm(n)`, nor
        // with another function of the project in it.
        let aliases: Vec<&str> = (test.imports_in_file.iter())
            .filter(|import| !external(&test.file, &import.source))
            .map(|import| import.local.as_str())
            .collect();
        return test.masked_file_text.iter().any(|text| {
            declared_function(text, &owner.name)
                .is_some_and(|text| !aliases.iter().any(|alias| names(text, alias).count() > 0))
        });
    }
    own.into_iter().all(|import| {
        !import.namespace
            && !leads(import)
            && (is_another_function(import, test, inputs, external)
                || external(&test.file, &import.source))
    })
}

/// Whether `import` is a function that its module declares itself. A module
/// that loads another one of the project may still get to the owner through it,
/// as a public function around an inner one of the same name does.
fn is_another_function(
    import: &TypeScriptImport,
    test: &TypeScriptTest,
    inputs: &ModuleGraphInputs<'_>,
    external: impl Fn(&std::path::Path, &str) -> bool,
) -> bool {
    let module = normalized_relative_import_module(
        &test.file,
        &import.source,
        inputs.alias_map,
        inputs.workspace_root,
    );
    let Some(module) = module else {
        return false;
    };
    let declared = import.imported.as_deref().unwrap_or(&import.local);
    let mut sources = inputs
        .sources
        .iter()
        .filter(|(file, _)| strip_typescript_module_extension(&normalized_path(file)) == module);
    let (Some((file, source)), None) = (sources.next(), sources.next()) else {
        return false;
    };
    let loads_nothing_here = import_specifiers(source)
        .iter()
        .all(|specifier| external(file, specifier));
    loads_nothing_here
        && declared_function(&ts_mask_literals_and_comments(source), declared).is_some()
}

/// The one top-level function declared as `name` in the masked `code`:
/// `function name(..) {..}` or `const name = (..) => ..`.
fn declared_function<'c>(code: &'c str, name: &str) -> Option<&'c str> {
    let mut found = names(code, name).filter_map(|at| {
        let line = code[..at].rfind('\n').map_or(0, |end| end + 1);
        let before = code[line..at]
            .strip_prefix("export ")
            .unwrap_or(&code[line..at]);
        let before = before.strip_prefix("default ").unwrap_or(before);
        let before = before.strip_prefix("async ").unwrap_or(before);
        let after = code[at + name.len()..].trim_start();
        let is_function = match before.trim_end() {
            "function" | "function*" => true,
            "const" => {
                let value = after.strip_prefix('=').map(str::trim_start);
                value.is_some_and(|value| {
                    value.starts_with("function") || value.starts_with("async") || {
                        let end = statement_end(value);
                        value.starts_with('(') && value[..end].contains("=>")
                    }
                })
            }
            _ => return None,
        };
        Some((line, is_function))
    });
    let (line, is_function) = found.next()?;
    if !is_function || found.next().is_some() {
        return None;
    }
    let text = &code[line..];
    Some(&text[..statement_end(text)])
}

/// Where the statement at the start of the masked `code` ends: the first line
/// end outside every bracket.
fn statement_end(code: &str) -> usize {
    let mut depth = 0usize;
    for (at, ch) in code.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '\n' if depth == 0 => return at,
            _ => {}
        }
    }
    code.len()
}

/// Where `name` stands in the masked `code` as a name of its own, no member.
fn names<'c>(code: &'c str, name: &'c str) -> impl Iterator<Item = usize> + 'c {
    code.match_indices(name)
        .map(|(at, _)| at)
        .filter(move |at| {
            let before = &code[..*at];
            let member = before.trim_end();
            let member = member.ends_with('.') && !member.ends_with("...");
            !member
                && !before.ends_with(is_javascript_identifier_char)
                && !code[at + name.len()..].starts_with(is_javascript_identifier_char)
        })
}

/// `test` with another spelling of `name`, or nothing where none is free.
fn without_the_name(test: &TypeScriptTest, name: &str) -> Option<TypeScriptTest> {
    let texts = || {
        let bodies = [Some(&test.body_text), test.reach_body_text.as_ref()];
        bodies
            .into_iter()
            .flatten()
            .chain(test.file_body_text.as_ref())
    };
    let last = name
        .char_indices()
        .last()
        .filter(|(_, last)| last.is_ascii())?
        .0;
    let spelled = ["_", "$", "0"]
        .iter()
        .map(|end| format!("{}{end}", &name[..last]))
        .find(|spelled| {
            spelled != name
                && !spelled.starts_with('0')
                && !texts().any(|text| text.contains(spelled.as_str()))
        })?;
    let rename = |text: &str| -> Option<String> {
        let masked: Cow<'_, str> = ts_mask_literals_and_comments(text).into();
        let mut renamed = String::with_capacity(text.len());
        let mut end = 0;
        for at in names(&masked, name) {
            renamed.push_str(text.get(end..at)?);
            renamed.push_str(&spelled);
            end = at + name.len();
        }
        renamed.push_str(text.get(end..)?);
        Some(renamed)
    };
    let mut copy = test.clone();
    copy.body_text = rename(&copy.body_text)?;
    for text in [&mut copy.reach_body_text, &mut copy.file_body_text] {
        if let Some(text) = text {
            *text = rename(text)?;
        }
    }
    for body in &mut copy.setup_hook_bodies {
        *body = rename(body)?;
    }
    for assertion in &mut copy.assertions {
        let parts = [
            &mut assertion.observed_expression,
            &mut assertion.dynamic_expected_text,
            &mut assertion.expected_value_or_variant,
            &mut assertion.rendered_call,
            &mut assertion.expected_object_const,
        ];
        for text in parts.into_iter().flatten() {
            *text = rename(text)?;
        }
    }
    Some(copy)
}
