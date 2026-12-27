//! Whether a test file ripr relates to no assertion on an owner can still run
//! it (#21299).
//!
//! "No test reads the ref after the write" is a claim about every test, so an
//! import here is skipped only when it is shown to load no workspace code: a
//! package some `package.json` above the importer declares, a Node built-in, or
//! an asset. Any import that is neither found nor shown to be one of these
//! answers yes.

use super::super::admission::NODE_BUILTINS;
use super::super::classifier::ts_references_identifier;
use super::super::discovery::is_test_file;
use super::super::returned_member_effect::is_test_library;
use super::super::types::TypeScriptTest;
use super::*;

/// Imports that a bundler turns into a value, never into code of the project.
const ASSET_EXTENSIONS: &[&str] = &[
    "css", "scss", "sass", "less", "styl", "json", "svg", "png", "jpg", "jpeg", "gif", "webp",
    "avif", "ico", "woff", "woff2", "ttf", "txt", "md", "html", "graphql", "gql", "yaml", "yml",
];

/// Files whose text says that names reach a module without an import.
const AUTO_IMPORT_CONFIGS: &[&str] = &[
    "package.json",
    "nuxt.config.ts",
    "nuxt.config.js",
    "vite.config.ts",
    "vite.config.mts",
    "vite.config.js",
    "vitest.config.ts",
    "vitest.config.mts",
    "vitest.config.js",
];

/// Whether a test file other than `read_files` loads the owner's module, or
/// code that names the owner: through a helper, a component, or a mount of its
/// own. Its assertions may see an edit the files in `read_files` do not.
///
/// An import that does not resolve is followed to every module whose path ends
/// with it. In a project with auto-imports, a name a module exports counts as
/// an import of that module.
pub(crate) fn module_loaded_by_other_tests(
    (owner_module, owner_name): (&str, &str),
    all_tests: &[TypeScriptTest],
    read_files: &HashSet<&Path>,
    inputs: &ModuleGraphInputs<'_>,
) -> bool {
    let graph = ModuleGraph::new(inputs);
    let manifests = Manifests {
        root: inputs.workspace_root,
        texts: std::cell::RefCell::new(HashMap::new()),
    };
    let names = if manifests.auto_imports(owner_module) {
        graph.names_reaching(owner_name)
    } else {
        HashSet::from([owner_name.to_string()])
    };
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
    let mut packages: HashSet<String> = HashSet::new();
    while let Some(module) = queue.pop() {
        let Some((file, source)) = graph.files.get(&module).and_then(|file| {
            let source = graph.sources.get(&normalized_path(file))?;
            Some((*file, *source))
        }) else {
            return true;
        };
        if has_computed_module_load(source)
            || names
                .iter()
                .any(|name| ts_references_identifier(source, name))
        {
            return true;
        }
        for specifier in import_specifiers(source) {
            let path = specifier.split(['?', '#']).next().unwrap_or_default();
            let extension = Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str());
            if extension.is_some_and(|extension| matches!(extension, "vue" | "svelte")) {
                return true;
            }
            if packages.contains(&specifier)
                || extension.is_some_and(|extension| ASSET_EXTENSIONS.contains(&extension))
            {
                continue;
            }
            let resolved = graph.resolve(file, &specifier);
            let next = match &resolved {
                Edge::Module(next) => vec![next.as_str()],
                Edge::Outside => Vec::new(),
                Edge::Opaque(text) if unresolved_specifier_tail_matches(text, owner_module) => {
                    return true;
                }
                Edge::Opaque(text) => graph.modules_ending(text),
            };
            if next.contains(&owner_module) {
                return true;
            }
            if next.is_empty() {
                if !is_import(source, &specifier) || manifests.is_package(file, &specifier) {
                    packages.insert(specifier);
                    continue;
                }
                return true;
            }
            for next in next {
                if seen.insert(next.to_string()) {
                    queue.push(next.to_string());
                }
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

/// Whether `source` imports `specifier`. [`import_specifiers`] also gives
/// strings that only look like a path (`'/api/users'`).
fn is_import(source: &str, specifier: &str) -> bool {
    source.match_indices(specifier).any(|(at, _)| {
        at > 0
            && source[..at].ends_with(['"', '\'', '`'])
            && source[at + specifier.len()..].starts_with(['"', '\'', '`'])
            && is_loaded_at(source, at - 1)
    })
}

impl ModuleGraph<'_> {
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

    /// `owner_name`, and every name exported by a module that uses one of
    /// these names: what an auto-import can reach the owner through.
    fn names_reaching(&self, owner_name: &str) -> HashSet<String> {
        let mut names = HashSet::from([owner_name.to_string()]);
        let mut left: Vec<(HashSet<&str>, Vec<String>)> = self
            .files
            .iter()
            .filter(|(_, file)| !is_test_file(file))
            .filter_map(|(module, file)| {
                let source = self.sources.get(&normalized_path(file))?;
                let mut exported = exported_names(source);
                // A default export goes by its file's name.
                let stem = module.strip_suffix("/index").unwrap_or(module);
                exported.extend(stem.rsplit('/').next().map(str::to_string));
                Some((words(source).collect(), exported))
            })
            .collect();
        loop {
            let before = left.len();
            left.retain(|(used, exported)| {
                let reaches = names.iter().any(|name| used.contains(name.as_str()));
                if reaches {
                    names.extend(exported.iter().cloned());
                }
                !reaches
            });
            if left.len() == before {
                return names;
            }
        }
    }
}

fn words(source: &str) -> impl Iterator<Item = &str> {
    source
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .filter(|word| !word.is_empty())
}

/// The names `source` exports by `export const name`, `export function name`
/// and `export { name }`.
fn exported_names(source: &str) -> Vec<String> {
    const LEADING: &[&str] = &[
        "default", "async", "const", "let", "var", "function", "class", "declare", "abstract",
    ];
    source
        .split("export ")
        .skip(1)
        .flat_map(|rest| {
            let list = rest
                .trim_start()
                .strip_prefix('{')
                .and_then(|list| list.split_once('}'))
                .map(|(list, _)| list);
            match list {
                Some(list) => words(list).map(str::to_string).collect::<Vec<_>>(),
                None => words(rest)
                    .find(|word| !LEADING.contains(word))
                    .map(str::to_string)
                    .into_iter()
                    .collect(),
            }
        })
        .collect()
}

/// The project files that say which imports are packages, read once each.
struct Manifests<'a> {
    root: Option<&'a Path>,
    texts: std::cell::RefCell<HashMap<PathBuf, String>>,
}

impl Manifests<'_> {
    /// Whether `test` holds for the text of `name` in a folder above `file`.
    fn any_above(&self, file: &Path, name: &str, test: impl Fn(&str) -> bool) -> bool {
        let Some(root) = self.root else {
            return false;
        };
        file.ancestors().skip(1).any(|folder| {
            let path = folder.join(name);
            let mut texts = self.texts.borrow_mut();
            let text = texts.entry(path).or_insert_with_key(|path| {
                super::super::read_source_text(&root.join(path)).unwrap_or_default()
            });
            test(text)
        })
    }

    /// Whether `specifier` loads a package from outside the workspace.
    fn is_package(&self, importer: &Path, specifier: &str) -> bool {
        if specifier.starts_with("node:")
            || NODE_BUILTINS.contains(&specifier)
            || is_test_library(specifier)
        {
            return true;
        }
        let segments = if specifier.starts_with('@') { 2 } else { 1 };
        let name = specifier
            .split('/')
            .take(segments)
            .collect::<Vec<_>>()
            .join("/");
        let key = format!("\"{name}\"");
        self.any_above(importer, "package.json", |text| {
            text.match_indices(&key).any(|(at, _)| {
                text[at + key.len()..]
                    .trim_start()
                    .strip_prefix(':')
                    .map(|value| value.trim_start().trim_start_matches('"'))
                    .is_some_and(|version| {
                        !["workspace:", "file:", "link:", "portal:"]
                            .iter()
                            .any(|local| version.starts_with(local))
                    })
            })
        })
    }

    /// Whether the project that holds `module` imports some names for its code.
    fn auto_imports(&self, module: &str) -> bool {
        AUTO_IMPORT_CONFIGS.iter().any(|config| {
            self.any_above(Path::new(module), config, |text| {
                text.contains("nuxt") || text.contains("auto-import")
            })
        })
    }
}
