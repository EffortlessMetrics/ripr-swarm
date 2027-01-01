//! Tests that load modules by a computed path (#18359).
//!
//! A data-driven suite lists a fixture directory (`readdir`, a glob) and
//! loads each file with `await import(resolve(dir, name))` or
//! `require(path)`. Only a test file that both lists files and loads by a
//! computed path counts. Static analysis
//! cannot tell which modules such a load reaches, so the modules under the
//! loading test's directory, and what they import, may be part of a test
//! that ripr never relates. An owner one of those modules imports must not
//! read as the confident `no_static_path`: the finding is unknown instead.
//! Nothing here relates a test or credits an oracle.

use std::path::{Path, PathBuf};

use oxc_parser::Parser;

use super::parse::parse_on_worker;
use super::related_tests::ReExportIndex;
use super::source_type_for;
use super::tsconfig::TsAliasMap;
use super::types::{TypeScriptImport, TypeScriptOwner};

/// At most this many candidate modules are parsed for their imports. Past
/// it the disclosure is skipped, which keeps the reading ripr had before.
pub(crate) const MAX_COMPUTED_LOAD_MODULES: usize = 2_000;

/// A test file with a computed module load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComputedLoad {
    pub(crate) test_file: PathBuf,
    /// 1-based line of the first computed load.
    pub(crate) line: usize,
}

/// A module under a computed-load test's directory (a fixture under a
/// `test/` directory included), other than the loader itself.
#[derive(Clone, Debug)]
struct LoadableModule {
    file: PathBuf,
    loader: usize,
    imports: Vec<TypeScriptImport>,
}

/// Modules a computed load may reach, with their imports.
#[derive(Clone, Debug, Default)]
pub(crate) struct ComputedLoadReach {
    loads: Vec<ComputedLoad>,
    modules: Vec<LoadableModule>,
}

/// The owner that `import_binds_owner` must land on: the class for a class
/// member, which is what another module imports.
pub(super) fn import_target(owner: &TypeScriptOwner) -> TypeScriptOwner {
    let mut target = owner.clone();
    if let Some(class) = &owner.class_name {
        target.name = class.clone();
        target.exported_as_default = owner.class_default_export;
        target.class_name = None;
    }
    target.module_entries = Vec::new();
    target.source_text = None;
    target.params = Vec::new();
    target
}

impl ComputedLoadReach {
    /// `tests` are the workspace's test files with their sources; `modules`
    /// every workspace file with its source.
    pub(crate) fn build<'a>(
        tests: impl IntoIterator<Item = (&'a PathBuf, &'a str)>,
        modules: impl IntoIterator<Item = (&'a PathBuf, &'a str)>,
    ) -> Self {
        let loads: Vec<ComputedLoad> = tests
            .into_iter()
            .filter_map(|(file, source)| {
                // A loader at the workspace root would put every module in
                // scope; such a suite keeps the earlier reading.
                file.parent().filter(|dir| !dir.as_os_str().is_empty())?;
                // Only a loader that lists files (`readdir`, a glob) picks its
                // modules from a directory; a computed load of anything else
                // keeps the earlier reading.
                lists_files(source).then_some(())?;
                computed_load_line(source).map(|line| ComputedLoad {
                    test_file: file.clone(),
                    line,
                })
            })
            .collect();
        if loads.is_empty() {
            return Self::default();
        }
        let mut candidates: Vec<(&PathBuf, &str, usize)> = Vec::new();
        for (file, source) in modules {
            let Some(loader) = loads.iter().position(|load| {
                load.test_file != *file
                    && load
                        .test_file
                        .parent()
                        .is_some_and(|dir| file.starts_with(dir))
            }) else {
                continue;
            };
            candidates.push((file, source, loader));
            if candidates.len() > MAX_COMPUTED_LOAD_MODULES {
                return Self::default();
            }
        }
        let modules = candidates
            .into_iter()
            .filter_map(|(file, source, loader)| {
                Some(LoadableModule {
                    file: file.clone(),
                    loader,
                    imports: module_imports(file, source)?,
                })
            })
            .collect();
        Self { loads, modules }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    /// The computed load and the module under it that imports `owner`'s own
    /// declaration, if any.
    pub(crate) fn importer_of(
        &self,
        owner: &TypeScriptOwner,
        reexport_index: &ReExportIndex,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<(&ComputedLoad, &Path)> {
        if self.modules.is_empty() {
            return None;
        }
        let target = import_target(owner);
        self.modules.iter().find_map(|module| {
            if module.file == owner.file {
                return None;
            }
            let binds = module.imports.iter().any(|import| {
                reexport_index.import_binds_owner(
                    &module.file,
                    import,
                    &target,
                    alias_map,
                    workspace_root,
                )
            });
            if !binds {
                return None;
            }
            self.loads
                .get(module.loader)
                .map(|load| (load, module.file.as_path()))
        })
    }
}

/// The file's ES and plain `require` import bindings; `None` when it does
/// not parse cleanly.
pub(super) fn module_imports(file: &Path, source: &str) -> Option<Vec<TypeScriptImport>> {
    parse_on_worker(file, source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if ret.panicked || !ret.errors.is_empty() {
            return None;
        }
        Some(super::owners::extract_imports_for_test_file(
            &ret.program.body,
        ))
    })
    .ok()
    .flatten()
}

/// The file lists directory entries: `readdir`/`readdirSync`, or a glob call.
pub(crate) fn lists_files(source: &str) -> bool {
    source.contains("readdir")
        || source.contains("glob(")
        || source.contains("globSync(")
        || source.contains("import.meta.glob")
}

/// The 1-based line of the first `import(...)` or `require(...)` whose
/// argument is not a plain string literal. Read from the text: a mention in
/// a comment or string can only make a finding unknown, never credit one.
pub(crate) fn computed_load_line(source: &str) -> Option<usize> {
    ["import", "require"]
        .into_iter()
        .filter_map(|keyword| first_computed_load_line(source, keyword))
        .min()
}

/// The 1-based line of the first computed `keyword(...)` call.
fn first_computed_load_line(source: &str, keyword: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = source.get(from..).and_then(|rest| rest.find(keyword)) {
        let at = from + found;
        from = at + keyword.len();
        let before = source[..at].chars().next_back();
        if before
            .is_some_and(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$' || c == '.')
        {
            continue;
        }
        let rest = source[from..].trim_start();
        let Some(argument) = rest.strip_prefix('(') else {
            continue;
        };
        if !argument_is_literal(argument.trim_start()) {
            return Some(source[..at].matches('\n').count() + 1);
        }
    }
    None
}

/// `'x'`, `"x"` or a template with no substitution, closed by `)` or `,`.
fn argument_is_literal(argument: &str) -> bool {
    let Some(quote) = argument.chars().next() else {
        return false;
    };
    if !matches!(quote, '\'' | '"' | '`') {
        return false;
    }
    let body = &argument[1..];
    let Some(close) = body.find(quote) else {
        return false;
    };
    let literal = &body[..close];
    if literal.contains('\\') || (quote == '`' && literal.contains("${")) {
        return false;
    }
    let after = body[close + 1..].trim_start();
    after.starts_with(')') || after.starts_with(',')
}

#[cfg(test)]
mod tests;
