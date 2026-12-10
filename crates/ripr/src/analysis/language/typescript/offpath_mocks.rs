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
//! alias, an unresolved bare specifier on either closure that names neither a
//! Node built-in nor a package a `package.json` at or above the importer
//! declares (`@app/store`, `datastore`: a bundler or test-runner alias
//! tsconfig does not carry, #19022), a mock matching an owner import
//! (RIPR-SPEC-0243 rule 8), and a walk past [`MAX_CLOSURE_MODULES`] all keep
//! the mock.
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
use super::related_tests::{normalized_module_path, normalized_relative_import_module};
use super::static_limit::mock_names_import_module;
use super::tests_extract::UNRESOLVED_MOCK_SPECIFIER;
use super::tsconfig::TsAliasMap;
use super::types::{TypeScriptOwner, TypeScriptRelatedCandidate};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// Most modules one import-closure walk reads before it stops and keeps the
/// mock.
const MAX_CLOSURE_MODULES: usize = 512;

/// Longest string literal read as a module specifier.
const MAX_SPECIFIER_LEN: usize = 512;

/// The workspace facts the closure walks read.
pub(crate) struct ModuleGraphInputs<'a> {
    pub(crate) workspace_files: &'a [PathBuf],
    pub(crate) sources: &'a HashMap<PathBuf, String>,
    pub(crate) alias_map: Option<&'a TsAliasMap>,
    pub(crate) workspace_root: Option<&'a Path>,
    /// tsconfig `paths` were read (or there are none to read): an unresolved
    /// bare specifier without an alias-like prefix is then a package.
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
                            && candidate.test.mocks_in_file.iter().any(|m| m == *mock)
                    })
                })
                .any(|file| !mock_is_off_owner_path(owner, &owner_module, mock, file, &graph))
        })
        .cloned()
        .collect()
}

/// `true` only when `mock`, declared in `test_file`, is shown to name a
/// workspace module off the owner's path.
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
    /// directory -> package names its `package.json` declares (empty when it
    /// has none or it does not parse).
    declared: RefCell<HashMap<PathBuf, HashSet<String>>>,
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
            declared: RefCell::new(HashMap::new()),
        }
    }

    /// Whether bare `specifier`, imported by `importer`, names a Node built-in
    /// or a package a `package.json` at or above the importer (up to the
    /// workspace root) declares. Any other bare specifier may be a bundler or
    /// test-runner alias (`resolve.alias`, `moduleNameMapper`) for workspace
    /// code (#19022).
    fn names_declared_package(&self, importer: &Path, specifier: &str) -> bool {
        let Some(name) = bare_package_name(specifier) else {
            return false;
        };
        if is_node_builtin(name) {
            return true;
        }
        let Some(root) = self.inputs.workspace_root else {
            return false;
        };
        let importer = if importer.is_absolute() {
            importer.to_path_buf()
        } else {
            root.join(importer)
        };
        let mut dir = importer.parent();
        while let Some(current) = dir {
            if !current.starts_with(root) {
                break;
            }
            let mut cache = self.declared.borrow_mut();
            let names = cache
                .entry(current.to_path_buf())
                .or_insert_with(|| declared_package_names(&current.join("package.json")));
            if names.contains(name) {
                return true;
            }
            drop(cache);
            if current == root {
                break;
            }
            dir = current.parent();
        }
        false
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
            // A bare specifier tsconfig does not resolve is a package only
            // when a manifest declares it (or it is a Node built-in); any
            // other (`@app/store`, `datastore`) may be a bundler or
            // test-runner alias for workspace code (#19022).
            None if self.inputs.aliases_modeled
                && self.names_declared_package(importer, specifier) =>
            {
                Edge::Outside
            }
            None => Edge::Opaque(specifier.to_string()),
        }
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
                    // An edge the text cannot place may reach `target`.
                    Edge::Opaque(_) => return Reach::Unknown,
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

/// The package a bare specifier names: `x` for `x` or `x/sub`, `@scope/x`
/// for `@scope/x/sub`. `None` for a relative, absolute or malformed one.
fn bare_package_name(specifier: &str) -> Option<&str> {
    if specifier.is_empty() || is_relative_specifier(specifier) || alias_like(specifier) {
        return None;
    }
    let mut ends = specifier.match_indices('/').map(|(at, _)| at);
    let end = if specifier.starts_with('@') {
        ends.nth(1)
    } else {
        ends.next()
    };
    let name = &specifier[..end.unwrap_or(specifier.len())];
    (!name.ends_with('/') && name != "@").then_some(name)
}

/// Node built-in modules importable without the `node:` prefix.
fn is_node_builtin(name: &str) -> bool {
    const BUILTINS: &[&str] = &[
        "assert",
        "async_hooks",
        "buffer",
        "child_process",
        "cluster",
        "console",
        "constants",
        "crypto",
        "dgram",
        "diagnostics_channel",
        "dns",
        "domain",
        "events",
        "fs",
        "http",
        "http2",
        "https",
        "inspector",
        "module",
        "net",
        "os",
        "path",
        "perf_hooks",
        "process",
        "punycode",
        "querystring",
        "readline",
        "repl",
        "stream",
        "string_decoder",
        "sys",
        "timers",
        "tls",
        "trace_events",
        "tty",
        "url",
        "util",
        "v8",
        "vm",
        "wasi",
        "worker_threads",
        "zlib",
    ];
    BUILTINS.contains(&name)
}

/// Package names `manifest` declares in `dependencies`, `devDependencies`,
/// `peerDependencies` or `optionalDependencies`. Empty when it is missing or
/// does not parse, so nothing is taken for a package.
fn declared_package_names(manifest: &Path) -> HashSet<String> {
    let Ok(text) = std::fs::read_to_string(manifest) else {
        return HashSet::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return HashSet::new();
    };
    [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ]
    .iter()
    .filter_map(|section| value.get(section).and_then(serde_json::Value::as_object))
    .flat_map(|deps| deps.keys().cloned())
    .collect()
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
