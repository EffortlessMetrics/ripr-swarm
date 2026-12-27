//! Whether a test file ripr relates to no assertion on an owner can still run
//! it (#21299).
//!
//! "No test reads the ref after the write" is a claim about every test, so an
//! import here is skipped only when it is shown to load no workspace code: a
//! package some `package.json` above the importer declares, a Node built-in, or
//! an asset. Any import that is neither found nor shown to be one of these
//! answers yes. Component files are read as text, for their imports and names.

use super::super::admission::NODE_BUILTINS;
use super::super::discovery::is_test_file;
use super::super::returned_member_effect::is_test_library;
use super::super::types::TypeScriptTest;
use super::*;
use std::borrow::Cow;

/// Imports that a bundler turns into a value, never into code of the project.
const ASSET_EXTENSIONS: &[&str] = &[
    "css", "scss", "sass", "less", "styl", "json", "svg", "png", "jpg", "jpeg", "gif", "webp",
    "avif", "ico", "woff", "woff2", "ttf", "txt", "html", "graphql", "gql", "yaml", "yml",
];

/// What an import may leave out of a component file's path.
const COMPONENT_ENDINGS: &[&str] = &["", ".vue", "/index.vue", ".svelte", "/index.svelte"];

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

/// Modules Nuxt makes up or brings along. A name of the project one of them
/// holds is found by the name.
const NUXT_MODULES: &[&str] = &["#app", "#imports", "#components", "#build", "vue-router"];

/// Most directory entries read while looking for component files.
const MAX_ENTRIES: usize = 200_000;

/// Whether a test file other than `read_files` loads the owner's module, or
/// code that names the owner: through a helper, a component, or a mount of its
/// own. Its assertions may see an edit the files in `read_files` do not.
///
/// An import that does not resolve is followed to every module whose path ends
/// with it. In a project with auto-imports, a name a module exports counts as
/// an import of that module, and a component's tag as an import of its file.
pub(crate) fn module_loaded_by_other_tests(
    (owner_module, owner_name): (&str, &str),
    all_tests: &[TypeScriptTest],
    read_files: &HashSet<&Path>,
    inputs: &ModuleGraphInputs<'_>,
) -> bool {
    let Some(project) = Project::new(inputs) else {
        return true;
    };
    let auto_imports = project.manifests.auto_imports(owner_module);
    let names = if auto_imports {
        project.names_reaching(owner_name)
    } else {
        HashSet::from([owner_name.to_string()])
    };
    // A test file ripr lists no test of (`test.skipIf(..)` alone) runs too, and
    // a setup file may register components for every test.
    let is_setup = |file: &Path| {
        file.file_stem()
            .is_some_and(|stem| stem.to_string_lossy().contains("setup"))
    };
    let mut seen: HashSet<String> = inputs
        .workspace_files
        .iter()
        .map(PathBuf::as_path)
        .filter(|file| is_test_file(file) || is_setup(file))
        .chain(all_tests.iter().map(|test| test.file.as_path()))
        .filter(|file| !read_files.contains(file))
        .map(normalized_module_path)
        .collect();
    let mut queue: Vec<String> = seen.iter().cloned().collect();
    while let Some(module) = queue.pop() {
        let Some((file, source)) = project.texts.get(&module) else {
            return true;
        };
        let (Some(loaded), Some(mut next)) = (actual_modules(source), project.globbed(source))
        else {
            return true;
        };
        if has_computed_import(source) && !imports_listed_paths(source)
            || words(source).any(|word| names.contains(word))
        {
            return true;
        }
        for specifier in import_specifiers(source).into_iter().chain(loaded.clone()) {
            let path = specifier.split(['?', '#']).next().unwrap_or_default();
            let is_asset = Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| ASSET_EXTENSIONS.contains(&extension));
            if is_asset
                || auto_imports
                    && NUXT_MODULES.contains(&specifier.split('/').next().unwrap_or_default())
            {
                continue;
            }
            let named = project.modules(file, &specifier);
            if !is_relative_specifier(&specifier)
                && (unresolved_specifier_tail_matches(&specifier, owner_module)
                    || project.manifests.is_alias(file, &specifier))
            {
                return true;
            }
            if named.is_empty()
                && (is_import(source, &specifier) || loaded.contains(&specifier))
                && !project.manifests.is_package(file, &specifier)
            {
                return true;
            }
            next.extend(named);
        }
        if next.contains(&owner_module) {
            return true;
        }
        for next in next {
            if seen.insert(next.to_string()) {
                queue.push(next.to_string());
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

/// Whether each `import(row.key)` takes a path the file itself lists: every
/// `key:` in it opens a relative path, which [`import_specifiers`] gives.
fn imports_listed_paths(source: &str) -> bool {
    let is_listed = |key: &str| {
        let mut values = source
            .match_indices(key)
            .filter(|(at, _)| !source[..*at].ends_with(|ch: char| ch.is_alphanumeric()))
            .filter_map(|(at, _)| source[at + key.len()..].strip_prefix(':'))
            .map(str::trim_start)
            .filter(|value| !value.starts_with("string"))
            .peekable();
        values.peek().is_some()
            && values.all(|value| value.starts_with("\".") || value.starts_with("'."))
    };
    !source.contains("require")
        && !source.contains("import (")
        && source.split("import(").skip(1).all(|argument| {
            let argument = argument.split(')').next().unwrap_or_default().trim();
            let is_literal = argument.chars().next().is_some_and(|quote| {
                matches!(quote, '"' | '\'')
                    && argument.ends_with(quote)
                    && argument.matches(quote).count() == 2
            });
            is_literal
                || argument.starts_with('\\')
                || matches!(argument.split_once('.'), Some((_, key)) if is_listed(key))
        })
}

/// Whether `source` imports `specifier` for more than its types, in code.
/// [`import_specifiers`] also gives strings that only look like a path
/// (`'/api/users'`).
fn is_import(source: &str, specifier: &str) -> bool {
    source.match_indices(specifier).any(|(at, _)| {
        at > 0
            && source[..at].ends_with(['"', '\'', '`'])
            && source[at + specifier.len()..].starts_with(['"', '\'', '`'])
            && is_loaded_at(source, at - 1)
            && !source[..at]
                .lines()
                .next_back()
                .is_some_and(|line| line.trim_start().starts_with("//"))
            && !source[at - 1..].starts_with(|quote| is_type_import(&source[..at - 1], quote))
    })
}

/// Whether `before`, the text up to a specifier's quote, leaves no import at
/// run time: `import type { A } from`, or prose such as "from `stores`".
fn is_type_import(before: &str, quote: char) -> bool {
    let Some(clause) = before.trim_end().strip_suffix("from") else {
        return false;
    };
    let clause = ["import", "export"]
        .iter()
        .filter_map(|keyword| clause.rfind(keyword).map(|at| at + keyword.len()))
        .max()
        .map_or("", |at| clause[at..].trim_start());
    quote == '`' || clause.starts_with("type {") || clause.starts_with("type *")
}

/// The modules `vi.importActual(..)` and its like load, or `None` when one of
/// them is computed.
fn actual_modules(source: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for call in ["importActual", "importMock", "requireActual"] {
        for (at, _) in source.match_indices(call) {
            let rest = source[at + call.len()..].trim_start();
            let argument = match rest.strip_prefix('<') {
                Some(types) => types.split_once(">(")?.1,
                None => match rest.strip_prefix('(') {
                    Some(argument) => argument,
                    None => continue,
                },
            };
            let argument = argument.trim_start();
            let quote = argument.chars().next()?;
            let (literal, _) = argument[quote.len_utf8()..].split_once(quote)?;
            if !matches!(quote, '"' | '\'' | '`') || literal.contains("${") {
                return None;
            }
            out.push(literal.to_string());
        }
    }
    Some(out)
}

/// The text of every module of the workspace, component files included.
struct Project<'a> {
    graph: ModuleGraph<'a>,
    texts: HashMap<String, (PathBuf, Cow<'a, str>)>,
    manifests: Manifests<'a>,
}

impl<'a> Project<'a> {
    /// `None` when the component files cannot all be listed.
    fn new(inputs: &'a ModuleGraphInputs<'a>) -> Option<Self> {
        let graph = ModuleGraph::new(inputs);
        let mut texts: HashMap<_, _> = graph
            .files
            .iter()
            .filter_map(|(module, file)| {
                let source: &'a String = graph.sources.get(&normalized_path(file))?;
                Some((module.clone(), ((*file).clone(), with_tag_names(source))))
            })
            .collect();
        let root = inputs.workspace_root?;
        let mut members = HashSet::new();
        for file in component_files(root)? {
            let text = super::super::read_source_text(&root.join(&file))?;
            if file.ends_with("package.json") {
                let manifest = serde_json::from_str::<serde_json::Value>(&text).ok();
                members.extend(manifest.and_then(|json| Some(json["name"].as_str()?.to_string())));
                continue;
            }
            let text = with_tag_names(&text).into_owned();
            texts.insert(normalized_path(&file), (file, Cow::Owned(text)));
        }
        Some(Self {
            graph,
            texts,
            manifests: Manifests {
                root: inputs.workspace_root,
                members,
                texts: std::cell::RefCell::new(HashMap::new()),
            },
        })
    }

    /// The workspace modules `specifier` may name. One that does not resolve
    /// may name each module whose path ends with it (`src/help`), or with what
    /// follows its first segment (`@/help`, `@app/help`).
    fn modules(&self, importer: &Path, specifier: &str) -> Vec<&str> {
        let resolved = match self.graph.resolve(importer, specifier) {
            Edge::Module(module) => Some(module),
            _ => normalized_relative_import_module(
                importer,
                specifier.split('?').next().unwrap_or_default(),
                self.graph.inputs.alias_map,
                self.graph.inputs.workspace_root,
            ),
        };
        let exact = resolved.and_then(|module| {
            COMPONENT_ENDINGS
                .iter()
                .find_map(|ending| self.texts.get_key_value(&format!("{module}{ending}")))
        });
        if let Some((module, _)) = exact {
            return vec![module];
        }
        if is_relative_specifier(specifier) {
            return Vec::new();
        }
        let ends: Vec<String> = [
            Some(specifier),
            specifier.split_once('/').map(|(_, rest)| rest),
        ]
        .into_iter()
        .flatten()
        .filter(|end| !end.is_empty())
        .map(|end| normalized_module_path(Path::new(end)))
        .collect();
        self.texts
            .keys()
            .map(String::as_str)
            .filter(|module| {
                [module, bare_module(module)].iter().any(|module| {
                    ends.iter().any(|end| {
                        module
                            .strip_suffix(end.as_str())
                            .is_some_and(|head| head.is_empty() || head.ends_with('/'))
                    })
                })
            })
            .collect()
    }

    /// The modules in each folder that `import.meta.glob(..)` lists, or `None`
    /// when a pattern names no folder.
    fn globbed(&self, source: &str) -> Option<Vec<&str>> {
        if source.contains("require.context") {
            return None;
        }
        let mut out = Vec::new();
        for call in source.split("import.meta.glob").skip(1) {
            let pattern = call.split(['"', '\'', '`']).nth(1)?;
            let (folder, _) = pattern.split_once('*')?;
            let (folder, _) = folder.rsplit_once('/')?;
            let folder = folder.trim_start_matches(['.', '/', '~', '@']);
            if folder.is_empty() || call.trim_start_matches(|ch| ch != '(').starts_with("([") {
                return None;
            }
            let folder = format!("{folder}/");
            let known = out.len();
            let modules = self.texts.keys().map(String::as_str);
            out.extend(modules.filter(|module| module.contains(&folder)));
            if out.len() == known {
                return None;
            }
        }
        Some(out)
    }

    /// `owner_name`, and every name exported by a module that uses one of
    /// these names: what an auto-import can reach the owner through.
    fn names_reaching(&self, owner_name: &str) -> HashSet<String> {
        let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
        for (module, (file, source)) in &self.texts {
            if !is_test_file(file) {
                for word in words(source).collect::<HashSet<_>>() {
                    users.entry(word).or_default().push(module);
                }
            }
        }
        let mut names = HashSet::from([owner_name.to_string()]);
        let mut queue = vec![owner_name.to_string()];
        while let Some(name) = queue.pop() {
            for module in users.remove(name.as_str()).unwrap_or_default() {
                let exported = self.texts.get(module).map(|(_, source)| source);
                for name in exported.map_or_else(Vec::new, |text| exported_names(module, text)) {
                    if names.insert(name.clone()) {
                        queue.push(name);
                    }
                }
            }
        }
        names
    }
}

/// A module's path without a component extension and a last `index`.
fn bare_module(module: &str) -> &str {
    let module = [".vue", ".svelte"]
        .iter()
        .find_map(|extension| module.strip_suffix(extension))
        .unwrap_or(module);
    module.strip_suffix("/index").unwrap_or(module)
}

/// Every `.vue`, `.svelte` and `package.json` file under `root`, outside
/// installed packages and build output.
fn component_files(root: &Path) -> Option<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut folders = vec![PathBuf::new()];
    let mut entries = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(root.join(&folder)).ok()? {
            let entry = entry.ok()?;
            entries += 1;
            if entries > MAX_ENTRIES {
                return None;
            }
            let name = entry.file_name();
            let path = folder.join(&name);
            if entry.file_type().ok()?.is_dir() {
                let name = name.to_string_lossy();
                if !name.starts_with('.') && !["node_modules", "dist"].contains(&name.as_ref()) {
                    folders.push(path);
                }
            } else if name == "package.json"
                || path
                    .extension()
                    .is_some_and(|extension| extension == "vue" || extension == "svelte")
            {
                out.push(path);
            }
        }
    }
    Some(out)
}

/// `text`, with the component name of each tag that spells it another way:
/// `<side-bar>` and `<LazySideBar>` are `SideBar`.
fn with_tag_names(text: &str) -> Cow<'_, str> {
    let names: String = text
        .split('<')
        .skip(1)
        .filter_map(|rest| {
            let end = rest.find(|ch: char| !(ch.is_alphanumeric() || ch == '-'));
            let tag = &rest[..end.unwrap_or(rest.len())];
            match tag.strip_prefix("Lazy") {
                Some(name) => Some(format!("\n{name}")),
                None => tag.contains('-').then(|| format!("\n{}", pascal(tag))),
            }
        })
        .collect();
    if names.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(format!("{text}{names}"))
    }
}

/// `side-bar`, `side_bar` and `sideBar` as `SideBar`.
fn pascal(name: &str) -> String {
    name.split(|ch: char| !ch.is_alphanumeric())
        .flat_map(|part| {
            let mut letters = part.chars();
            letters
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .chain(letters)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn words(source: &str) -> impl Iterator<Item = &str> {
    source
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .filter(|word| !word.is_empty())
}

/// The names other code can use `module` by without an import: those it
/// exports, its file's name for a default export, and a component's tags.
fn exported_names(module: &str, source: &str) -> Vec<String> {
    const LEADING: &[&str] = &[
        "async", "const", "let", "var", "function", "class", "declare", "abstract", "enum",
    ];
    let bare = bare_module(module);
    let stem = bare.rsplit('/').next().unwrap_or(bare);
    if module.ends_with(".vue") || module.ends_with(".svelte") {
        // Nuxt picks a layout and a page by the route, not by a name.
        for (folder, name) in [("layouts/", "NuxtLayout"), ("pages/", "NuxtPage")] {
            if bare.contains(folder) && !bare.contains("components/") {
                return vec![name.to_string()];
            }
        }
        // `components/base/Button.vue` is `BaseButton` or `Button`.
        let path = bare
            .rsplit_once("components/")
            .map_or(stem, |(_, path)| path);
        let mut tag = String::new();
        return path
            .rsplit('/')
            .map(|part| {
                tag.insert_str(0, &pascal(part));
                tag.clone()
            })
            .collect();
    }
    source
        .split("export ")
        .skip(1)
        .flat_map(|rest| {
            let mut rest = rest.trim_start();
            while let Some(after) = LEADING.iter().find_map(|word| {
                rest.strip_prefix(word)
                    .filter(|after| after.starts_with([' ', '*']))
            }) {
                rest = after.trim_start_matches([' ', '*']);
            }
            let list = rest.strip_prefix(['{', '[']);
            let list = list.and_then(|list| list.split(['}', ']']).next());
            match (list, words(rest).next()) {
                (Some(list), _) => words(list)
                    .filter(|word| !["type", "as", "default"].contains(word))
                    .map(str::to_string)
                    .collect(),
                (None, Some("default")) => {
                    let name = pascal(stem);
                    let mut letters = name.chars();
                    let first = letters.next().into_iter().flat_map(char::to_lowercase);
                    vec![first.chain(letters).collect(), name, stem.to_string()]
                }
                (None, Some("type" | "interface" | "namespace" | "from") | None) => Vec::new(),
                (None, Some(name)) => vec![name.to_string()],
            }
        })
        .collect()
}

/// The project files that say which imports are packages, read once each.
struct Manifests<'a> {
    root: Option<&'a Path>,
    /// The names of the workspace's own packages.
    members: HashSet<String>,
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
        if is_relative_specifier(specifier) {
            return false;
        }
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
        if self.members.contains(&name) {
            return false;
        }
        let key = format!("\"{name}\"");
        self.any_above(importer, "package.json", |text| {
            text.match_indices(&key).any(|(at, _)| {
                text[at + key.len()..]
                    .trim_start()
                    .strip_prefix(':')
                    .map(|value| value.trim_start().trim_start_matches('"'))
                    .is_some_and(|version| {
                        !["workspace:", "file:", "link:", "portal:", ".", "/", "src/"]
                            .iter()
                            .any(|local| version.starts_with(local))
                    })
            })
        })
    }

    /// Whether a bundler or runner config has `specifier` as a key: an alias,
    /// for a file whose path need not end like it.
    fn is_alias(&self, importer: &Path, specifier: &str) -> bool {
        AUTO_IMPORT_CONFIGS.iter().skip(1).any(|config| {
            self.any_above(importer, config, |text| {
                ['"', '\''].iter().any(|quote| {
                    text.split(&format!("{quote}{specifier}{quote}"))
                        .skip(1)
                        .any(|rest| rest.trim_start().starts_with(':'))
                })
            })
        })
    }

    /// Whether the project that holds `module` imports some names for its code.
    fn auto_imports(&self, module: &str) -> bool {
        AUTO_IMPORT_CONFIGS.iter().any(|config| {
            self.any_above(Path::new(module), config, |text| {
                ["nuxt", "Nuxt", "auto-import", "vue-components"]
                    .iter()
                    .any(|tool| text.contains(tool))
            })
        })
    }
}
