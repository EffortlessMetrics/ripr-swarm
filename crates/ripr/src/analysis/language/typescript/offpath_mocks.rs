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

use super::classifier::ts_references_identifier;
use super::discovery::is_test_file;
use super::paths::{is_relative_specifier, normalized_path};
use super::related_tests::{
    normalized_module_path, normalized_relative_import_module, specifier_mocks_module,
};
use super::static_limit::{mock_names_import_module, unresolved_specifier_tail_matches};
use super::tests_extract::UNRESOLVED_MOCK_SPECIFIER;
use super::tsconfig::TsAliasMap;
use super::types::{TypeScriptOwner, TypeScriptRelatedCandidate, TypeScriptTest};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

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

/// Whether a test file other than `read_files` loads the owner's module, or
/// code that names the owner: through a helper, a component, or a mount of its
/// own (#21299). Its assertions may see an edit the files in `read_files` do
/// not.
///
/// An import that does not resolve (`@/help`, `src/help`, `@app/help`) is
/// followed to every module whose path ends that way. When there is none, one
/// spelled like an alias (`@/`, `~`, `#`) counts and any other is a package.
/// An unresolved import also counts when its last segment is the owner module's
/// name. A single-file
/// component (`.vue`, `.svelte`) is not read, so a test that loads one counts,
/// and so does a test that loads a module by a computed path.
pub(crate) fn module_loaded_by_other_tests(
    (owner_module, owner_name): (&str, &str),
    all_tests: &[TypeScriptTest],
    read_files: &HashSet<&Path>,
    inputs: &ModuleGraphInputs<'_>,
) -> bool {
    let graph = ModuleGraph::new(inputs);
    // A test file ripr lists no test of (`test.skipIf(..)` alone) runs too.
    let mut seen: HashSet<String> = inputs
        .workspace_files
        .iter()
        .map(PathBuf::as_path)
        .filter(|file| is_test_file(file))
        .chain(all_tests.iter().map(|test| test.file.as_path()))
        .filter(|file| !read_files.contains(file))
        .map(normalized_module_path)
        .collect();
    let mut queue: Vec<String> = seen.iter().cloned().collect();
    while let Some(module) = queue.pop() {
        let Some(file) = graph.files.get(&module) else {
            continue;
        };
        let Some(source) = graph.sources.get(&normalized_path(file)) else {
            continue;
        };
        if has_computed_module_load(source) || ts_references_identifier(source, owner_name) {
            return true;
        }
        for specifier in import_specifiers(source) {
            let path = specifier.split(['?', '#']).next().unwrap_or_default();
            if path.ends_with(".vue") || path.ends_with(".svelte") {
                return true;
            }
            match graph.resolve(file, &specifier) {
                Edge::Module(next) if next == owner_module => return true,
                Edge::Module(next) => {
                    if seen.insert(next.clone()) {
                        queue.push(next);
                    }
                }
                Edge::Opaque(text) if unresolved_specifier_tail_matches(&text, owner_module) => {
                    return true;
                }
                Edge::Opaque(text) => {
                    let named = graph.modules_ending(&text);
                    if named.is_empty() && alias_like(&text) || named.contains(&owner_module) {
                        return true;
                    }
                    for next in named {
                        if seen.insert(next.to_string()) {
                            queue.push(next.to_string());
                        }
                    }
                }
                Edge::Outside => {}
            }
        }
    }
    false
}

/// Whether a test file loads a module other than by a static import, so its
/// import list does not show all the code its tests run.
pub(crate) fn loads_modules_dynamically(source: &str) -> bool {
    has_computed_module_load(source)
        || ["import", "require", "importActual", "importMock"]
            .iter()
            .any(|call| {
                source.match_indices(call).any(|(at, _)| {
                    source[at + call.len()..]
                        .trim_start()
                        .starts_with(['(', '<'])
                })
            })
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
enum Edge {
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

struct ModuleGraph<'a> {
    inputs: &'a ModuleGraphInputs<'a>,
    /// module path -> workspace file.
    files: HashMap<String, &'a PathBuf>,
    /// workspace file (normalized) -> source.
    sources: HashMap<String, &'a String>,
}

impl<'a> ModuleGraph<'a> {
    fn new(inputs: &'a ModuleGraphInputs<'a>) -> Self {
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

    fn resolve(&self, importer: &Path, specifier: &str) -> Edge {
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

    /// The workspace modules an unresolved import may name: those whose path
    /// ends with it (`src/help`), or with what follows its first segment
    /// (`@/help`, `@app/help`).
    fn modules_ending(&self, specifier: &str) -> Vec<&str> {
        let ends: Vec<String> = [
            Some(specifier),
            specifier.split_once('/').map(|(_, rest)| rest),
        ]
        .into_iter()
        .flatten()
        .filter(|end| !end.is_empty())
        .map(|end| normalized_module_path(Path::new(end)))
        .collect();
        self.files
            .keys()
            .map(String::as_str)
            .filter(|module| {
                let module = module.strip_suffix("/index").unwrap_or(module);
                ends.iter().any(|end| {
                    module
                        .strip_suffix(end.as_str())
                        .is_some_and(|head| head.is_empty() || head.ends_with('/'))
                })
            })
            .collect()
    }

    /// Whether `specifier` names a [`MARKER_PACKAGES`] package. A project that
    /// maps the name to a file of its own can export values from it.
    fn is_marker_package(&self, importer: &Path, specifier: &str) -> bool {
        MARKER_PACKAGES.contains(&specifier)
            && !matches!(self.resolve(importer, specifier), Edge::Module(_))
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
                        if is_relative_specifier(&text)
                            || text.contains('*')
                            || alias_like(&text)
                            || !self.inputs.aliases_modeled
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
fn has_computed_module_load(source: &str) -> bool {
    // Bundler loaders that take a directory or glob, not one module.
    if source.contains("import.meta.glob") || source.contains("require.context") {
        return true;
    }
    ["require", "require.resolve", "import"]
        .iter()
        .any(|keyword| {
            source.match_indices(keyword).any(|(at, _)| {
                let head_is_word = source[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$' || ch == '.');
                if head_is_word {
                    return false;
                }
                let Some(rest) = source[at + keyword.len()..].trim_start().strip_prefix('(') else {
                    return false;
                };
                let rest = rest.trim_start();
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

/// Every candidate module specifier in `source` (see the module docs).
///
/// Each quote character starts a candidate literal that runs to the same
/// quote on the same line, so the scan keeps no lexer state and cannot lose
/// a literal to a quote in a comment or a regex; the false candidates it
/// also yields only add edges.
fn import_specifiers(source: &str) -> Vec<String> {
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
        if literal.is_empty()
            || literal.len() > MAX_SPECIFIER_LEN
            || literal.contains(char::is_whitespace)
            || literal.contains('\\')
            || literal.contains("${")
        {
            continue;
        }
        let keyword_led = || {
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
        };
        if (literal.starts_with('.') || literal.starts_with('/') || keyword_led())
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
