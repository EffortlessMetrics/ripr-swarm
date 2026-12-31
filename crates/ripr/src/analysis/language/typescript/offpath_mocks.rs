//! Which related-test module mocks can bear on a changed owner (#17574,
//! RIPR-SPEC-0243 "Static limits").
//!
//! The `mocked_module` limit says a related test file replaces a module the
//! adapter cannot model, so the behaviour under test may be the mock's. That
//! holds only for a mock of a module on the owner's path: the owner's own
//! module, a module it imports (directly or through others), or a module
//! that imports the owner's (a route a test takes to reach it). A mock of a
//! module that is none of these, such as a data source a caller of the
//! owner reads, replaces only an input; the owner's code runs for real.
//!
//! [`retain_owner_path_mocks`] drops such a mock from the owner's mock paths
//! so the finding keeps its own reason. It is fail-closed: a mock is dropped
//! only when it resolves to a workspace module and both import closures (from
//! the owner's module, and from the mocked module) are read completely
//! without reaching the other. An unreadable or bare mock specifier, a module
//! without source, a specifier the adapter cannot resolve that could be an
//! alias, an unresolved bare specifier on either closure whose last segment
//! names the module sought (`@app/store` for `src/store`: a bundler or
//! test-runner alias tsconfig does not carry), a mock matching an owner import
//! (RIPR-SPEC-0243 rule 8), and a walk past [`MAX_CLOSURE_MODULES`] all keep
//! the mock.
//!
//! A mock of a [`MARKER_PACKAGES`] package is dropped too: the package exports
//! nothing, so the mock replaces no value (#21410).
//!
//! Import edges are read from the source text, not the parsed import list:
//! every single-line string literal starting with `.` or `/`, plus every one
//! after `from`, `import`, `import(`, `require(` or `require.resolve(`. That
//! is a superset of the static, side-effect, re-export and dynamic imports
//! (comments included), and an extra edge only keeps more mocks. A module
//! that loads another through a computed specifier (`require(`./h/${kind}`)`,
//! `import(name)`), a glob (`import.meta.glob`) or a directory context
//! (`require.context`) has edges the text cannot name, so a walk that reads
//! one answers unknown and the mock is kept.

use super::paths::{is_relative_specifier, normalized_path};
use super::related_tests::{
    normalized_module_path, normalized_relative_import_module, specifier_mocks_module,
};
use super::static_limit::{mock_names_import_module, unresolved_specifier_tail_matches};
use super::tests_extract::UNRESOLVED_MOCK_SPECIFIER;
use super::tsconfig::TsAliasMap;
use super::types::{TypeScriptOwner, TypeScriptRelatedCandidate};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

mod module_loads;
pub(crate) use module_loads::{
    imported_modules, loads_modules_dynamically, module_loaded_by_other_tests,
};

/// Most modules one import-closure walk reads before it stops and keeps the
/// mock.
const MAX_CLOSURE_MODULES: usize = 512;

/// Longest string literal read as a module specifier.
const MAX_SPECIFIER_LEN: usize = 512;

/// Packages that export nothing. They only throw when a bundler loads them on
/// the wrong side, so server tests mock them to be able to import the owner.
const MARKER_PACKAGES: [&str; 2] = ["server-only", "client-only"];

/// The workspace facts the closure walks read.
pub(crate) struct ModuleGraphInputs<'a> {
    pub(crate) workspace_files: &'a [PathBuf],
    pub(crate) sources: &'a HashMap<PathBuf, String>,
    pub(crate) alias_map: Option<&'a TsAliasMap>,
    pub(crate) workspace_root: Option<&'a Path>,
    /// tsconfig `paths` were read (or there are none to read) and no bundler,
    /// runner or unloaded config can remap a specifier: an unresolved bare
    /// specifier without an alias-like prefix is then a package.
    pub(crate) aliases_modeled: bool,
}

/// `mock_paths` without the specifiers that every related test file declaring
/// them resolves to a module off `owner`'s path (see the module docs). Order
/// is kept.
pub(crate) fn retain_owner_path_mocks(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    mock_paths: &[String],
    inputs: &ModuleGraphInputs<'_>,
) -> Vec<String> {
    if mock_paths.is_empty() {
        return Vec::new();
    }
    let graph = ModuleGraph::new(inputs);
    let owner_module = normalized_module_path(&owner.file);
    let mut declaring_files: Vec<&Path> = Vec::new();
    for candidate in candidates {
        let file = candidate.test.file.as_path();
        if !candidate.test.mocks_in_file.is_empty() && !declaring_files.contains(&file) {
            declaring_files.push(file);
        }
    }
    mock_paths
        .iter()
        .filter(|mock| {
            declaring_files
                .iter()
                .filter(|file| {
                    candidates.iter().any(|candidate| {
                        candidate.test.file.as_path() == **file
                            && candidate
                                .test
                                .mocks_in_file
                                .iter()
                                .any(|m| m.specifier() == *mock)
                    })
                })
                .any(|file| !mock_is_off_owner_path(owner, &owner_module, mock, file, &graph))
        })
        .cloned()
        .collect()
}

/// Adds to `mock_paths` each mock a test inherits from runner setup that bears
/// on `owner` (#18083). Unlike a mock the test file declares, an inherited one
/// reaches every test, so it is added only when
///
/// - it names the owner's own module, or its specifier cannot be read;
/// - the owner's file imports the module it names, statically or by a literal
///   `import(..)` / `require(..)`; or
/// - it names a workspace module, and the owner module's import closure
///   reaches that module or cannot be read completely (a barrel, another
///   module on the way).
///
/// A package that only another module imports is not added: most apps load a
/// shared package somewhere below every component, and the limit would return
/// to all of them.
pub(crate) fn add_inherited_owner_mocks(
    mock_paths: &mut Vec<String>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    inputs: &ModuleGraphInputs<'_>,
) {
    if candidates
        .iter()
        .all(|candidate| candidate.local_mock_count >= candidate.test.mocks_in_file.len())
    {
        return;
    }
    let graph = ModuleGraph::new(inputs);
    let owner_module = normalized_module_path(&owner.file);
    let owner_specifiers = graph
        .sources
        .get(&normalized_path(&owner.file))
        .map(|source| import_specifiers(source))
        .unwrap_or_default();
    // Tests of one file share its mocks.
    let mut read: HashSet<(&Path, &str)> = HashSet::new();
    for candidate in candidates {
        let test_file = candidate.test.file.as_path();
        let inherited = candidate.test.mocks_in_file.iter();
        for mock in inherited.skip(candidate.local_mock_count) {
            let path = mock.specifier();
            if !read.insert((test_file, path))
                || mock_paths.iter().any(|kept| kept == path)
                || graph.is_marker_package(test_file, path)
            {
                continue;
            }
            let bears = specifier_mocks_module(
                path,
                test_file,
                &owner_module,
                inputs.alias_map,
                inputs.workspace_root,
            ) || owner.imports.iter().any(|import| {
                mock_names_import_module(
                    path,
                    test_file,
                    import,
                    &owner.file,
                    inputs.alias_map,
                    inputs.workspace_root,
                    false,
                )
            }) || match graph.resolve(test_file, path) {
                Edge::Module(mocked) => graph.reaches(&owner_module, &mocked) != Reach::No,
                Edge::Outside | Edge::Opaque(_) => {
                    owner_specifiers.iter().any(|specifier| specifier == path)
                }
            };
            if bears {
                mock_paths.push(path.to_string());
            }
        }
    }
}

/// The import specifiers of the owner's file that can bring one of the mocked
/// modules in `mock_paths` with them (#21731), or `None` when that cannot be
/// told: a specifier that is unread or not resolved, the owner's own module, or
/// a module that imports it, which is then the test's route to the owner.
///
/// A mocked package can sit below any import, so every specifier carries it. A
/// mocked workspace module is carried by an import that is it, that reaches
/// it, or whose closure cannot be read; a package cannot reach it.
pub(crate) fn mock_carriers(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    mock_paths: &[String],
    inputs: &ModuleGraphInputs<'_>,
) -> Option<Vec<String>> {
    let graph = ModuleGraph::new(inputs);
    let owner_module = normalized_module_path(&owner.file);
    let source = graph.sources.get(&normalized_path(&owner.file))?;
    if has_computed_module_load(source) {
        return None;
    }
    let specifiers = import_specifiers(source);
    let mut mocks: HashSet<(&Path, &str)> = HashSet::new();
    for candidate in candidates {
        for mock in &candidate.test.mocks_in_file {
            if mock_paths.iter().any(|kept| kept == mock.specifier()) {
                mocks.insert((candidate.test.file.as_path(), mock.specifier()));
            }
        }
    }
    let mut carriers: Vec<String> = Vec::new();
    for (test_file, mock) in mocks {
        if mock == UNRESOLVED_MOCK_SPECIFIER {
            return None;
        }
        let mocked = match graph.resolve(test_file, mock) {
            Edge::Module(mocked) => mocked,
            // A relative path that names no file this run read.
            Edge::Outside if is_relative_specifier(mock) => return None,
            Edge::Outside => return Some(specifiers),
            Edge::Opaque(text) if graph.may_be_workspace(&text) => return None,
            Edge::Opaque(_) => return Some(specifiers),
        };
        if mocked == owner_module || graph.reaches(&mocked, &owner_module) != Reach::No {
            return None;
        }
        for specifier in &specifiers {
            let carries = match graph.resolve(&owner.file, specifier) {
                Edge::Module(module) => {
                    module == mocked || graph.reaches(&module, &mocked) != Reach::No
                }
                Edge::Outside => false,
                Edge::Opaque(text) => {
                    graph.may_be_workspace(&text)
                        || unresolved_specifier_tail_matches(&text, &mocked)
                }
            };
            if carries && !carriers.contains(specifier) {
                carriers.push(specifier.clone());
            }
        }
    }
    Some(carriers)
}

/// `true` only when `mock`, declared in `test_file`, is shown to name a
/// workspace module off the owner's path or a marker package.
fn mock_is_off_owner_path(
    owner: &TypeScriptOwner,
    owner_module: &str,
    mock: &str,
    test_file: &Path,
    graph: &ModuleGraph<'_>,
) -> bool {
    if mock == UNRESOLVED_MOCK_SPECIFIER {
        return false;
    }
    if graph.is_marker_package(test_file, mock) {
        return true;
    }
    let Edge::Module(mocked) = graph.resolve(test_file, mock) else {
        return false;
    };
    if mocked == owner_module {
        return false;
    }
    // Rule 8 reads a mock of a module the changed line calls; never drop one
    // its matcher would accept.
    if owner.imports.iter().any(|import| {
        mock_names_import_module(
            mock,
            test_file,
            import,
            &owner.file,
            graph.inputs.alias_map,
            graph.inputs.workspace_root,
            true,
        )
    }) {
        return false;
    }
    graph.reaches(owner_module, &mocked) == Reach::No
        && graph.reaches(&mocked, owner_module) == Reach::No
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Edge {
    /// A workspace module with a module path.
    Module(String),
    /// Not a workspace TypeScript/JavaScript module: a package, a Node
    /// built-in, or a non-code asset.
    Outside,
    /// The target cannot be told; the specifier text is kept for the tail
    /// match.
    Opaque(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Yes,
    No,
    Unknown,
}

pub(super) struct ModuleGraph<'a> {
    pub(super) inputs: &'a ModuleGraphInputs<'a>,
    /// module path -> workspace file.
    pub(super) files: HashMap<String, &'a PathBuf>,
    /// workspace file (normalized) -> source.
    pub(super) sources: HashMap<String, &'a String>,
}

impl<'a> ModuleGraph<'a> {
    pub(super) fn new(inputs: &'a ModuleGraphInputs<'a>) -> Self {
        let files = inputs
            .workspace_files
            .iter()
            .map(|file| (normalized_module_path(file), file))
            .collect();
        let sources = inputs
            .sources
            .iter()
            .map(|(file, source)| (normalized_path(file), source))
            .collect();
        Self {
            inputs,
            files,
            sources,
        }
    }

    pub(super) fn resolve(&self, importer: &Path, specifier: &str) -> Edge {
        if specifier.contains('*') {
            // A glob (`import.meta.glob("./h/*.ts")`) names many modules.
            return Edge::Opaque(specifier.to_string());
        }
        let relative = is_relative_specifier(specifier);
        match normalized_relative_import_module(
            importer,
            specifier,
            self.inputs.alias_map,
            self.inputs.workspace_root,
        ) {
            Some(module) => {
                if self.files.contains_key(&module) {
                    return Edge::Module(module);
                }
                let index = format!("{module}/index");
                if self.files.contains_key(&index) {
                    return Edge::Module(index);
                }
                if relative {
                    // A relative file that is not workspace code (an asset).
                    Edge::Outside
                } else {
                    Edge::Opaque(specifier.to_string())
                }
            }
            None if specifier.starts_with("node:") => Edge::Outside,
            // A bare specifier tsconfig does not resolve may still be a
            // bundler or test-runner alias (`@app/store`, `src/store`), so
            // its text is kept for the tail match in [`ModuleGraph::reaches`].
            None => Edge::Opaque(specifier.to_string()),
        }
    }

    /// The file and text of a module path, when the run read it.
    pub(super) fn module(&self, module: &str) -> Option<(&'a Path, &'a str)> {
        let file = *self.files.get(module)?;
        let source = *self.sources.get(&normalized_path(file))?;
        Some((file.as_path(), source.as_str()))
    }

    /// Whether `specifier` names a [`MARKER_PACKAGES`] package. A project that
    /// maps the name to a file of its own can export values from it.
    fn is_marker_package(&self, importer: &Path, specifier: &str) -> bool {
        MARKER_PACKAGES.contains(&specifier)
            && !matches!(self.resolve(importer, specifier), Edge::Module(_))
    }

    /// An unresolved specifier that may still name workspace code, not a
    /// package.
    fn may_be_workspace(&self, specifier: &str) -> bool {
        is_relative_specifier(specifier)
            || specifier.contains('*')
            || alias_like(specifier)
            || !self.inputs.aliases_modeled
    }

    /// Whether `from`'s import closure reaches `target`.
    fn reaches(&self, from: &str, target: &str) -> Reach {
        let mut seen: HashSet<String> = HashSet::from([from.to_string()]);
        let mut queue: VecDeque<String> = VecDeque::from([from.to_string()]);
        while let Some(module) = queue.pop_front() {
            let Some(file) = self.files.get(&module) else {
                return Reach::Unknown;
            };
            let Some(source) = self.sources.get(&normalized_path(file)) else {
                return Reach::Unknown;
            };
            if has_computed_module_load(source) {
                return Reach::Unknown;
            }
            for specifier in import_specifiers(source) {
                match self.resolve(file, &specifier) {
                    Edge::Module(next) => {
                        if next == target {
                            return Reach::Yes;
                        }
                        if seen.insert(next.clone()) {
                            if seen.len() > MAX_CLOSURE_MODULES {
                                return Reach::Unknown;
                            }
                            queue.push_back(next);
                        }
                    }
                    Edge::Outside => {}
                    Edge::Opaque(text) => {
                        if self.may_be_workspace(&text)
                            || unresolved_specifier_tail_matches(&text, target)
                        {
                            return Reach::Unknown;
                        }
                    }
                }
            }
        }
        Reach::No
    }
}

/// Whether `source` calls `require(`, `require.resolve(` or `import(` with a
/// first argument that is not one plain string literal, so the module it
/// loads cannot be read from the text. Over-matching (a comment, a local
/// function named `require`) only keeps more mocks.
pub(super) fn has_computed_module_load(source: &str) -> bool {
    // Bundler loaders that take a directory or glob, not one module.
    if source.contains("import.meta.glob") || source.contains("require.context") {
        return true;
    }
    has_computed_import(source)
}

/// Whether an `import(..)` or `require(..)` takes something other than a literal.
fn has_computed_import(source: &str) -> bool {
    ["require", "require.resolve", "import"]
        .iter()
        .any(|keyword| {
            source.match_indices(keyword).any(|(at, _)| {
                let head_is_word = source[..at].chars().next_back().is_some_and(|ch| {
                    crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.'
                });
                if head_is_word {
                    return false;
                }
                let Some(rest) = source[at + keyword.len()..].trim_start().strip_prefix('(') else {
                    return false;
                };
                let rest = rest.trim_start();
                if rest.starts_with('\\') {
                    // `"import(\"a\")"` is code inside a string.
                    return false;
                }
                let Some(quote) = rest
                    .chars()
                    .next()
                    .filter(|ch| matches!(ch, '"' | '\'' | '`'))
                else {
                    return true;
                };
                let body = &rest[quote.len_utf8()..];
                match body.find([quote, '\n']) {
                    Some(end) if body[end..].starts_with(quote) => {
                        let literal = &body[..end];
                        (quote == '`' && literal.contains("${"))
                            || !body[end + quote.len_utf8()..]
                                .trim_start()
                                .starts_with([')', ','])
                    }
                    _ => true,
                }
            })
        })
}

/// A bare specifier spelled like a bundler or `package.json` `imports`
/// alias, which the tsconfig alias map may not model.
fn alias_like(specifier: &str) -> bool {
    specifier.starts_with("@/")
        || specifier.starts_with('~')
        || specifier.starts_with('#')
        || specifier.starts_with('$')
        || specifier.starts_with('/')
}

/// Whether the literal that opens at `start` follows `from`, `import` or
/// `require`.
fn is_loaded_at(source: &str, start: usize) -> bool {
    let before = source[..start].trim_end();
    let before = before.strip_suffix('(').map_or(before, str::trim_end);
    ["from", "import", "require", "require.resolve"]
        .iter()
        .any(|keyword| {
            before.strip_suffix(keyword).is_some_and(|head| {
                !head
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
            })
        })
}

/// Every candidate module specifier in `source` (see the module docs).
///
/// Each quote character starts a candidate literal that runs to the same
/// quote on the same line, so the scan keeps no lexer state and cannot lose
/// a literal to a quote in a comment or a regex; the false candidates it
/// also yields only add edges.
pub(super) fn import_specifiers(source: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (start, quote) in source
        .char_indices()
        .filter(|(_, ch)| matches!(ch, '"' | '\'' | '`'))
    {
        let body_start = start + quote.len_utf8();
        let Some(rest) = source.get(body_start..) else {
            continue;
        };
        let Some(len) = rest.find([quote, '\n']) else {
            continue;
        };
        if !rest[len..].starts_with(quote) {
            continue;
        }
        let literal = &rest[..len];
        let path_like = (literal.starts_with('.') || literal.starts_with('/'))
            && literal.contains('/')
            && literal
                .rsplit('/')
                .next()
                .is_some_and(|leaf| leaf.contains('.'));
        if literal.is_empty()
            || literal.len() > MAX_SPECIFIER_LEN
            || (!path_like && literal.contains(char::is_whitespace))
            || literal.contains('\\')
            || literal.contains("${")
        {
            continue;
        }
        if (literal.starts_with('.') || literal.starts_with('/') || is_loaded_at(source, start))
            && !out.iter().any(|seen| seen == literal)
        {
            out.push(literal.to_string());
        }
    }
    out
}

#[cfg(test)]
#[path = "offpath_mocks_tests.rs"]
mod tests;
