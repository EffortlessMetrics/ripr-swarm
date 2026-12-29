//! Files that only a type checker reads (#21412).
//!
//! `tsd`, `tsc` or `check-dts` checks such a file and nothing runs it, so a
//! change in it asks for no test. A candidate stands below a type-test
//! directory ([`TYPE_TEST_DIRECTORY_NAMES`]) or is an `errors.ts` with a
//! `// THROWS` comment, and is not a test file already.
//!
//! These files are not test files: no runner is known to collect them, so a
//! `test()` or `expect()` in one earns no credit for the code it calls.
//!
//! The names alone do not decide. A candidate stays product code when any
//! file that is not itself type-check-only may import it, which is read as
//! follows and errs towards product code:
//!
//! - a specifier that resolves (relative, tsconfig `paths`, `package.json`
//!   `imports`, a workspace package) names the module it resolves to;
//! - an unresolved one may name every candidate its last segment names
//!   (`@/errors`), and one without a path (`#errors`, `@err`) that is neither
//!   a declared dependency nor a Node built-in may name any candidate;
//! - an unresolved one that names a workspace package may name every candidate
//!   in it;
//! - a computed load (`import(name)`, `import.meta.glob`) may name every
//!   candidate in the loading file's package;
//! - a workspace file that was not read may import any candidate, except an
//!   importer passed to [`type_check_only_files`] as `intentionally_unread`
//!   (for example a committed Yarn bundle read for importer-graph facts only)
//!   which is not treated as naming every candidate (#21585).
//!
//! A name without a path and a package name count only where the parsed file
//! imports them: `import ky from 'ky'` in a doc example and
//! `Buffer.from('ky')` load nothing. A computed load in a comment does not
//! count either.

use super::classifier::ts_mask_literals_and_comments;
use super::discovery::is_typescript_declaration_file;
use super::offpath_mocks::{has_computed_module_load, import_specifiers};
use super::parse::parse_on_worker;
use super::paths::{is_relative_specifier, normalized_path};
use super::related_tests::{
    normalized_module_path, normalized_relative_import_module, package_root_for_file_path,
};
use super::source_type_for;
use super::static_limit::unresolved_specifier_tail_matches;
use super::tsconfig::TsAliasMap;
use oxc_ast::ast_kind::AstKind;
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// tsd's default directory `test-d/`, and the names projects give the same
/// thing.
const TYPE_TEST_DIRECTORY_NAMES: [&str; 6] = [
    "test-d",
    "test-dts",
    "dts-test",
    "type-tests",
    "typetests",
    "__typetests__",
];

/// Node built-in modules imported without the `node:` prefix.
const NODE_BUILTINS: [&str; 23] = [
    "assert",
    "async_hooks",
    "buffer",
    "cluster",
    "crypto",
    "events",
    "fs",
    "http",
    "https",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "readline",
    "stream",
    "timers",
    "url",
    "util",
    "vm",
    "worker_threads",
    "zlib",
];

/// The changed files that only a type checker reads, as normalized paths.
/// The workspace is read only when a changed file is a candidate.
pub(crate) fn type_check_only_files<'c>(
    changed: impl Iterator<Item = &'c Path>,
    workspace_files: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
    is_test: impl Fn(&Path) -> bool,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
    intentionally_unread: impl Fn(&Path) -> bool,
) -> BTreeSet<String> {
    let changed: BTreeSet<String> = changed
        .filter(|path| has_type_check_name(path))
        .map(normalized_path)
        .collect();
    if changed.is_empty() {
        return changed;
    }
    // Module path -> the candidate files that load as it.
    let mut candidates: BTreeMap<String, Vec<&PathBuf>> = BTreeMap::new();
    let mut importers: Vec<&PathBuf> = Vec::new();
    for file in workspace_files {
        let candidate = has_type_check_name(file)
            && !is_typescript_declaration_file(file)
            && !is_test(file)
            && sources
                .get(file)
                .is_some_and(|source| has_type_test_directory(file) || expects_type_error(source));
        if candidate {
            candidates
                .entry(normalized_module_path(file))
                .or_default()
                .push(file);
        } else {
            importers.push(file);
        }
    }
    let mut packages = Dependencies {
        root,
        by_dir: HashMap::new(),
    };
    // A candidate that turns out to be product code is an importer too.
    while let Some(importer) = importers.pop() {
        if candidates.is_empty() {
            break;
        }
        let Some(source) = sources.get(importer) else {
            if intentionally_unread(importer) {
                continue;
            }
            return BTreeSet::new();
        };
        let mut named: BTreeSet<String> = BTreeSet::new();
        let code = std::cell::OnceCell::new();
        let code = || {
            code.get_or_init(|| {
                let masked = ts_mask_literals_and_comments(source);
                (masked.len() == source.len()).then_some(masked)
            })
            .as_deref()
        };
        if has_computed_module_load(source) && code().is_none_or(has_computed_module_load) {
            let package = package_root_for_file_path(importer, root);
            named.extend(
                candidates
                    .iter()
                    .filter(|(_, files)| {
                        files.iter().any(|file| {
                            package.as_deref().is_none_or(|package| {
                                package == Path::new(".") || file.starts_with(package)
                            })
                        })
                    })
                    .map(|(module, _)| module.clone()),
            );
        }
        let loaded = std::cell::OnceCell::new();
        let loads = |specifier: &str| {
            loaded
                .get_or_init(|| loaded_specifiers(importer, source))
                .as_ref()
                .is_none_or(|loaded| loaded.contains(specifier))
        };
        let mut specifiers = import_specifiers(source);
        // `vi.importActual("#errors")` is no import to the text scan.
        if source.contains("Actual")
            && let Some(loaded) = loaded_specifiers(importer, source)
        {
            specifiers.extend(loaded);
        }
        for written in specifiers {
            let specifier = written.split('?').next().unwrap_or_default();
            match normalized_relative_import_module(importer, specifier, alias_map, Some(root)) {
                Some(module) => {
                    named.insert(format!("{module}/index"));
                    named.insert(module);
                }
                None => {
                    let any = names_no_path(specifier)
                        && !packages.external(importer, package_name(specifier))
                        && loads(&written);
                    let package = alias_map
                        .and_then(|map| map.workspace_package_dir_for(specifier))
                        .filter(|_| loads(&written));
                    named.extend(
                        candidates
                            .iter()
                            .filter(|(module, files)| {
                                any || unresolved_specifier_tail_matches(specifier, module)
                                    || package.is_some_and(|dir| {
                                        files.iter().any(|file| file.starts_with(dir))
                                    })
                            })
                            .map(|(module, _)| module.clone()),
                    );
                }
            }
        }
        for module in named {
            importers.extend(candidates.remove(&module).into_iter().flatten());
        }
    }
    candidates
        .into_values()
        .flatten()
        .map(|file| normalized_path(file))
        .filter(|file| changed.contains(file))
        .collect()
}

/// The specifiers `source` imports, re-exports or passes to a loading call
/// (`import()`, `require()`, `vi.importActual()`), or `None` when it does not
/// parse.
fn loaded_specifiers(file: &Path, source: &str) -> Option<BTreeSet<String>> {
    parse_on_worker(file, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut reader = LoadReader {
            source,
            specifiers: BTreeSet::new(),
        };
        oxc_ast_visit::Visit::visit_program(&mut reader, &parsed.program);
        Some(reader.specifiers)
    })
    .ok()
    .flatten()
}

struct LoadReader<'s> {
    source: &'s str,
    specifiers: BTreeSet<String>,
}

impl LoadReader<'_> {
    fn add(&mut self, literal: Span) {
        if let Some(text) = text_at(self.source, literal) {
            self.specifiers
                .insert(text.trim_matches(['"', '\'', '`']).to_string());
        }
    }
}

fn text_at(source: &str, span: Span) -> Option<&str> {
    source.get(span.start as usize..span.end as usize)
}

impl<'a> oxc_ast_visit::Visit<'a> for LoadReader<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::ImportDeclaration(node) => self.add(node.source.span),
            AstKind::ExportAllDeclaration(node) => self.add(node.source.span),
            AstKind::ExportNamedDeclaration(node) => {
                if let Some(source) = &node.source {
                    self.add(source.span);
                }
            }
            AstKind::TSExternalModuleReference(node) => self.add(node.expression.span),
            AstKind::ImportExpression(node) => self.add(node.source.span()),
            AstKind::CallExpression(node) => {
                if text_at(self.source, node.callee.span())
                    .is_some_and(|callee| callee.contains("require") || callee.contains("import"))
                    && let Some(argument) = node.arguments.first()
                {
                    self.add(argument.span());
                }
            }
            _ => {}
        }
    }
}

fn has_type_check_name(file: &Path) -> bool {
    has_type_test_directory(file)
        || file
            .file_name()
            .is_some_and(|name| name == "errors.ts" || name == "errors.tsx")
}

fn has_type_test_directory(file: &Path) -> bool {
    file.parent().is_some_and(|parent| {
        parent.iter().any(|part| {
            part.to_str()
                .is_some_and(|name| TYPE_TEST_DIRECTORY_NAMES.contains(&name))
        })
    })
}

/// Whether `source` marks a line that must not compile, as `check-dts` reads
/// it (`// THROWS Type 'string' is not assignable`).
fn expects_type_error(source: &str) -> bool {
    source
        .lines()
        .any(|line| line.trim_start().starts_with("// THROWS "))
}

/// Whether an unresolved specifier is one name with no path after it
/// (`#errors`, `@err`, `@scope/lib`), so its text says nothing about the file.
fn names_no_path(specifier: &str) -> bool {
    !is_relative_specifier(specifier)
        && !specifier.starts_with('/')
        && !specifier.contains(':')
        && specifier == package_name(specifier)
}

/// `lib` of `lib/sub`, `@scope/lib` of `@scope/lib/sub`. The `@` of the common
/// alias `@/lib` is no scope.
fn package_name(specifier: &str) -> &str {
    let scope = if specifier.starts_with('@') && !specifier.starts_with("@/") {
        specifier.find('/').map_or(0, |at| at + 1)
    } else {
        0
    };
    specifier[scope..]
        .find('/')
        .map_or(specifier, |at| &specifier[..scope + at])
}

/// Dependency names per package directory, read once each.
struct Dependencies<'r> {
    root: &'r Path,
    by_dir: HashMap<PathBuf, BTreeSet<String>>,
}

impl Dependencies<'_> {
    /// Whether `package`, imported by `importer`, is a Node built-in or a
    /// dependency its own or the root `package.json` declares.
    fn external(&mut self, importer: &Path, package: &str) -> bool {
        if NODE_BUILTINS.contains(&package) {
            return true;
        }
        let own = package_root_for_file_path(importer, self.root);
        own.into_iter()
            .chain([PathBuf::from(".")])
            .any(|dir| self.declared(dir).contains(package))
    }

    fn declared(&mut self, dir: PathBuf) -> &BTreeSet<String> {
        let root = self.root;
        self.by_dir.entry(dir).or_insert_with_key(|dir| {
            let manifest = root.join(dir).join("package.json");
            let Some(manifest) = super::bounded_read::read_config_capped(root, &manifest)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            else {
                return BTreeSet::new();
            };
            [
                "dependencies",
                "devDependencies",
                "peerDependencies",
                "optionalDependencies",
            ]
            .iter()
            .filter_map(|section| manifest.get(section)?.as_object())
            .flatten()
            // `workspace:*` and `file:../x` name code of this repository.
            .filter(|(_, version)| {
                !version.as_str().is_some_and(|version| {
                    ["workspace:", "file:", "link:", "portal:"]
                        .iter()
                        .any(|local| version.starts_with(local))
                })
            })
            .map(|(name, _)| name.clone())
            .collect()
        })
    }
}
