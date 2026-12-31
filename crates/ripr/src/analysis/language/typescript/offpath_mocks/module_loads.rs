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
use crate::analysis::committed_source::read_dir_at;
use std::borrow::Cow;

/// Imports that a bundler turns into a value, never into code of the project.
const ASSET_EXTENSIONS: &[&str] = &[
    "css", "scss", "sass", "less", "styl", "json", "svg", "png", "jpg", "jpeg", "gif", "webp",
    "avif", "ico", "woff", "woff2", "ttf", "txt", "html", "graphql", "gql", "yaml", "yml",
];

/// What an import may leave out of a component file's path.
const COMPONENT_ENDINGS: &[&str] = &["", ".vue", "/index.vue", ".svelte", "/index.svelte"];

/// Bundler and runner configs, which may name aliases and auto-imports.
const CONFIGS: &str = "nuxt.config.ts nuxt.config.js vite.config.ts vite.config.mts vite.config.js \
     vitest.config.ts vitest.config.mts vitest.config.js";

/// Modules Nuxt makes up or brings along. A name of the project that one of
/// them holds is found by the name.
const NUXT_MODULES: &[&str] = &["#app", "#imports", "#components", "#build", "vue-router"];

/// Most directory entries read while looking for component files.
const MAX_ENTRIES: usize = 200_000;

/// Stands between a module path several files share and the file a key means.
const FILE_MARK: &str = "::";

/// The key of each file: its module path, and the file after it where another
/// file has the same module path (`help.js` beside `help.ts`).
fn module_keys_for_workspace_files(files: &[PathBuf]) -> HashMap<PathBuf, String> {
    let mut by_path: HashMap<String, Vec<&PathBuf>> = HashMap::new();
    for file in files {
        by_path
            .entry(normalized_module_path(file))
            .or_default()
            .push(file);
    }
    by_path
        .into_iter()
        .flat_map(|(path, files)| {
            let shared = files.iter().any(|file| *file != files[0]);
            files.into_iter().map(move |file| {
                let key = if shared {
                    format!("{path}{FILE_MARK}{}", normalized_path(file))
                } else {
                    path.clone()
                };
                (file.clone(), key)
            })
        })
        .collect()
}

/// The module path of `key`, which several files may share.
fn module_path(key: &str) -> &str {
    key.split_once(FILE_MARK).map_or(key, |(path, _)| path)
}

/// Whether a test file other than `read_files` loads the owner's module, or
/// code that names the owner: through a helper, a component, or a mount of its
/// own. Its assertions may see an edit the files in `read_files` do not.
/// An import that does not resolve is followed to every module whose path ends
/// with it. In a project with auto-imports, a name counts as an import of each
/// module that exports it, and a component's tag as an import of its file.
///
/// For a static method of the class `owner_name`, `true` also when a module
/// that the class's file loads may load it back: it could put another function
/// in the method's place.
pub(crate) fn module_loaded_by_other_tests(
    (owner_module, owner_name): (&str, &str),
    is_method: bool,
    all_tests: &[TypeScriptTest],
    read_files: &HashSet<&Path>,
    inputs: &ModuleGraphInputs<'_>,
) -> bool {
    let Some(project) = Project::new(inputs) else {
        return true;
    };
    let mut seen: HashSet<String> = inputs
        .workspace_files
        .iter()
        .filter(|file| {
            let source = || project.graph.sources.get(&normalized_path(file));
            is_test_file(file) || is_run_by_tests(file, source)
        })
        .map(PathBuf::as_path)
        .chain(all_tests.iter().map(|test| test.file.as_path()))
        .filter(|file| !read_files.contains(file))
        .map(|file| project.module_key(file))
        .chain(project.setup_files())
        .collect();
    if is_method {
        // A mock under `__mocks__` stands in for a module the class loads.
        seen.extend(project.in_folder("__mocks__").map(str::to_string));
        for owner_key in project.keys_of(owner_module) {
            if !seen.insert(owner_key) {
                return true;
            }
        }
    }
    // A related test may still use a wrapper of the owner it does not import.
    for file in read_files {
        let text = project.texts.get(&project.module_key(file));
        let Some(used) =
            text.and_then(|(file, source)| project.auto_imported(file, source, owner_name))
        else {
            return true;
        };
        seen.extend(
            used.into_iter()
                .filter(|used| module_path(used) != owner_module)
                .map(str::to_string),
        );
    }
    let mut queue: Vec<String> = seen.iter().cloned().collect();
    while let Some(module) = queue.pop() {
        let Some((file, source)) = project.texts.get(&module) else {
            return true;
        };
        let auto_imports = project.manifests.auto_imports(file);
        let (Some(loaded), Some(globbed), Some(auto), Some(config_auto)) = (
            actual_modules(source),
            project.globbed(source),
            project.auto_imported(file, source, ""),
            project.config_auto_imported(file, source),
        ) else {
            return true;
        };
        if has_computed_import(source) && !imports_listed_paths(source)
            || !(is_method && module_path(&module) == owner_module)
                && words(source).any(|word| word == owner_name)
        {
            return true;
        }
        let imported = imported_modules(source);
        let mut next: Vec<String> = globbed
            .into_iter()
            .map(str::to_string)
            .chain(auto.into_iter().map(str::to_string))
            .chain(config_auto)
            .chain(project.manual_mock_modules(file, source))
            .chain(project.middleware_modules(source))
            .collect();
        // A file does not import its own names.
        next.retain(|next| *next != module);
        for specifier in import_specifiers(source).into_iter().chain(loaded.clone()) {
            let path = specifier.split(['?', '#']).next().unwrap_or_default();
            let is_asset = Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| ASSET_EXTENSIONS.contains(&extension));
            if specifier.starts_with("vue-router/") {
                // `vue-router/auto-routes` holds every page.
                let known = next.len();
                next.extend(project.in_folder("pages").map(str::to_string));
                if next.len() == known {
                    return true;
                }
                continue;
            }
            if is_asset
                || auto_imports
                    && NUXT_MODULES.contains(&specifier.split('/').next().unwrap_or_default())
            {
                continue;
            }
            let named = project.modules(file, &specifier);
            let is_package = || project.manifests.is_package(file, &specifier);
            let is_import = imported.contains(specifier.as_str()) || loaded.contains(&specifier);
            if !is_relative_specifier(&specifier)
                && (unresolved_specifier_tail_matches(&specifier, owner_module)
                    || is_import
                        && !is_package()
                        && project.manifests.is_configured(file, &specifier))
                || named.is_empty() && is_import && !is_package()
            {
                return true;
            }
            next.extend(named.into_iter().map(str::to_string));
        }
        if next
            .iter()
            .any(|module| module_path(module) == owner_module)
        {
            return true;
        }
        for next in next {
            if seen.insert(next.clone()) {
                queue.push(next);
            }
        }
    }
    false
}

/// Whether a file runs with the tests though it is not named as one: a setup
/// file may register components, and a story may check what it renders.
fn is_run_by_tests<'s>(file: &Path, source: impl Fn() -> Option<&'s &'s String>) -> bool {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    stem.to_lowercase().contains("setup")
        || stem.ends_with(".stories") && source().is_some_and(|source| source.contains("play"))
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
            && !source.contains(&format!(".{key} = "))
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

/// What `source` imports for more than its types, in code. [`import_specifiers`]
/// also gives strings that only look like a path (`'/api/users'`).
pub(crate) fn imported_modules(source: &str) -> HashSet<&str> {
    source
        .match_indices(['"', '\'', '`'])
        .filter_map(|(at, quote)| {
            let before = &source[..at];
            let is_comment = || {
                let line = before.lines().next_back().unwrap_or_default();
                line.trim_start().starts_with("//")
            };
            (is_loaded_at(source, at) && !is_type_import(before, quote) && !is_comment())
                .then(|| source[at + 1..].split(quote).next())
                .flatten()
        })
        .collect()
}

/// Whether `before`, the text up to a specifier's quote, leaves no import at
/// run time: `import type { A } from`, or prose such as "from `stores`".
fn is_type_import(before: &str, quote: &str) -> bool {
    let Some(clause) = before.trim_end().strip_suffix("from") else {
        return false;
    };
    let clause = ["import", "export"]
        .iter()
        .filter_map(|keyword| clause.rfind(keyword).map(|at| at + keyword.len()))
        .max()
        .map_or("", |at| clause[at..].trim_start());
    quote == "`" || clause.starts_with("type {") || clause.starts_with("type *")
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
    module_keys: HashMap<PathBuf, String>,
    /// The keys of the files behind each module path that several share.
    shared: HashMap<String, Vec<String>>,
    /// The names each set of configs imports for the code below it.
    aliases: std::cell::RefCell<HashMap<Vec<PathBuf>, std::rc::Rc<NamedModules>>>,
    manifests: Manifests<'a>,
    /// The modules behind each exported name, and behind each component's own
    /// name in small letters. A default export goes by its file's, like that.
    names: std::cell::OnceCell<(NamedModules, NamedModules)>,
}

type NamedModules = HashMap<String, Vec<String>>;

impl<'a> Project<'a> {
    /// `None` when the component files cannot all be listed.
    fn new(inputs: &'a ModuleGraphInputs<'a>) -> Option<Self> {
        let graph = ModuleGraph::new(inputs);
        let module_keys = module_keys_for_workspace_files(inputs.workspace_files);
        let mut texts: HashMap<_, _> = module_keys
            .iter()
            .filter_map(|(file, key)| {
                let source: &'a String = graph.sources.get(&normalized_path(file))?;
                Some((key.clone(), (file.clone(), Cow::Borrowed(source.as_str()))))
            })
            .collect();
        let root = inputs.workspace_root?;
        let mut members = HashSet::new();
        for file in inputs.workspace_files {
            if file.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            if file.file_name().and_then(|name| name.to_str()) != Some("package.json") {
                continue;
            }
            if let Some(source) = graph.sources.get(&normalized_path(file))
                && let Ok(json) = serde_json::from_str::<serde_json::Value>(source)
                && let Some(name) = json["name"].as_str()
            {
                members.insert(name.to_string());
            }
        }
        for file in component_files(root)? {
            let text = super::super::read_source_text(&root.join(&file))?;
            if file.ends_with("package.json") {
                let manifest = serde_json::from_str::<serde_json::Value>(&text).ok();
                members.extend(manifest.and_then(|json| Some(json["name"].as_str()?.to_string())));
                continue;
            }
            let key = module_keys
                .get(&file)
                .cloned()
                .unwrap_or_else(|| normalized_path(&file));
            texts.insert(key, (file, Cow::Owned(text)));
        }
        let mut shared: HashMap<String, Vec<String>> = HashMap::new();
        for key in texts.keys() {
            if let Some((path, _)) = key.split_once(FILE_MARK) {
                shared
                    .entry(path.to_string())
                    .or_default()
                    .push(key.clone());
            }
        }
        Some(Self {
            graph,
            texts,
            module_keys,
            shared,
            aliases: std::cell::RefCell::new(HashMap::new()),
            manifests: Manifests {
                root: inputs.workspace_root,
                members,
                texts: std::cell::RefCell::new(HashMap::new()),
            },
            names: std::cell::OnceCell::new(),
        })
    }

    fn module_key(&self, file: &Path) -> String {
        self.module_keys
            .get(file)
            .cloned()
            .unwrap_or_else(|| normalized_module_path(file))
    }

    /// The keys of every file that `path` may mean.
    fn keys_of(&self, path: &str) -> Vec<String> {
        match self.shared.get(path) {
            Some(keys) => keys.clone(),
            None => vec![path.to_string()],
        }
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
        let shared = resolved.as_ref().and_then(|module| self.shared.get(module));
        if let Some(keys) = shared {
            return keys.iter().map(String::as_str).collect();
        }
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
                [module_path(module), bare_module(module)]
                    .iter()
                    .any(|module| {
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
            let arguments = call.split_once('(')?.1.trim_start();
            if folder.is_empty() || arguments.starts_with('[') {
                return None;
            }
            let folder = format!("{folder}/");
            let known = out.len();
            let modules = self.texts.keys().map(String::as_str);
            out.extend(modules.filter(|module| module_path(module).contains(&folder)));
            if out.len() == known {
                return None;
            }
        }
        Some(out)
    }

    /// The modules whose path has the folder `name`, itself in any folder.
    fn in_folder(&self, name: &str) -> impl Iterator<Item = &str> {
        self.texts.keys().map(String::as_str).filter(move |module| {
            module_path(module)
                .rsplit('/')
                .skip(1)
                .any(|part| part == name)
        })
    }

    /// The files a test runner config names under `setupFiles`.
    fn setup_files(&self) -> impl Iterator<Item = String> + '_ {
        let literal_setup_files = self
            .texts
            .iter()
            .filter(|(module, _)| {
                module_path(module).ends_with(".config") || module.contains("vitest")
            })
            .flat_map(|(_, (file, source))| {
                source
                    .split("setupFiles")
                    .skip(1)
                    .flat_map(|list| {
                        let mut lines = list.lines();
                        let first = lines.next().into_iter();
                        first.chain(lines.take_while(|line| !starts_with_key(line)))
                    })
                    .flat_map(|line| {
                        let mut end = line.len();
                        for marker in ["coverage:", "exclude:"] {
                            if let Some(at) = line.find(marker) {
                                end = end.min(at);
                            }
                        }
                        line[..end].split(['"', '\'', '`'])
                    })
                    .flat_map(|path| self.modules(file, path).into_iter().map(str::to_string))
            });
        let bound_setup_files = self.texts.iter().flat_map(|(_, (file, source))| {
            setup_files_from_bindings(source)
                .into_iter()
                .flat_map(|path| self.modules(file, &path))
                .map(str::to_string)
        });
        literal_setup_files.chain(bound_setup_files)
    }

    /// Aliased names from `unplugin-auto-import`, including preset packages.
    fn config_auto_imported(&self, file: &Path, source: &str) -> Option<Vec<String>> {
        let root = self.manifests.root?;
        let configs = self.manifests.configs_above(file);
        if configs.is_empty() {
            return Some(Vec::new());
        }
        let known = self.aliases.borrow().get(&configs).cloned();
        let aliases = known.unwrap_or_else(|| {
            let read = std::rc::Rc::new(self.config_aliases(root, &configs));
            self.aliases.borrow_mut().insert(configs, read.clone());
            read
        });
        if aliases.is_empty() {
            return Some(Vec::new());
        }
        let words: HashSet<&str> = words(source).collect();
        let named = words.into_iter().filter_map(|word| aliases.get(word));
        Some(
            named
                .flatten()
                .flat_map(|path| self.keys_of(path))
                .collect(),
        )
    }

    /// The names `configs` and the preset packages they load import for the
    /// code, with the module path of each.
    fn config_aliases(&self, root: &Path, configs: &[PathBuf]) -> NamedModules {
        let mut texts: Vec<Cow<'_, str>> = configs
            .iter()
            .map(|config| Cow::Owned(self.manifests.text(root, config)))
            .collect();
        for package in preset_packages(root, &texts) {
            let known = self.texts.get(&normalized_module_path(&package));
            let text = known
                .map(|(_, source)| source.clone())
                .or_else(|| super::super::read_source_text(&root.join(&package)).map(Cow::Owned));
            texts.extend(text);
        }
        let mut out = NamedModules::new();
        for text in &texts {
            for (name, paths) in parse_auto_import_aliases(text) {
                out.entry(name).or_default().extend(paths);
            }
        }
        out
    }

    /// Vitest manual mocks (`vi.mock` without a factory) under `__mocks__/`.
    fn manual_mock_modules(&self, importer: &Path, source: &str) -> Vec<String> {
        manual_mock_specifiers(source)
            .into_iter()
            .flat_map(|specifier| self.modules(importer, &specifier))
            .flat_map(|module| manual_mock_keys(&self.texts, module))
            .collect()
    }

    /// Nuxt route middleware files named from a page's `middleware:` value.
    fn middleware_modules(&self, source: &str) -> Vec<String> {
        page_middleware_names(source)
            .into_iter()
            .flat_map(|name| self.middleware_keys(&name))
            .collect()
    }

    fn middleware_keys(&self, name: &str) -> Vec<String> {
        let stem = format!("middleware/{name}");
        self.texts
            .keys()
            .filter(|key| bare_module(key) == stem)
            .cloned()
            .collect()
    }

    /// The modules `source` can use without an import, by any name but `known`.
    fn auto_imported(&self, file: &Path, source: &str, known: &str) -> Option<Vec<&str>> {
        let enabled =
            self.manifests.auto_imports(file) || self.manifests.uses_auto_import_preset(file);
        if !enabled {
            return Some(Vec::new());
        }
        if bare_text(source).contains("lang=pug") {
            return None;
        }
        let (exports, components) = self.names.get_or_init(|| {
            let mut names = (NamedModules::new(), NamedModules::new());
            for (module, (file, source)) in &self.texts {
                if is_test_file(file) {
                    continue;
                }
                let stem = bare_module(module).rsplit('/').next().unwrap_or_default();
                for name in exported_names(source) {
                    names.0.entry(name).or_default().push(module.clone());
                }
                if source.contains("export default") && !is_component(module) {
                    let modules = names.0.entry(tag_name(stem)).or_default();
                    modules.push(module.clone());
                }
                let is_page = ["pages/", "layouts/"]
                    .iter()
                    .any(|part| module.contains(part));
                if module.contains("components/") || !is_page && is_component(module) {
                    // `Counter.client.vue` is `Counter`.
                    let name = stem.split('.').next().unwrap_or_default();
                    let modules = names.1.entry(tag_name(name)).or_default();
                    modules.push(module.clone());
                }
                if module.contains("plugins/") {
                    for (alias, binding) in plugin_component_registrations(source) {
                        let mut resolved = Vec::new();
                        for line in source.lines() {
                            if line.contains("import") && line.contains(&binding) {
                                for specifier in super::import_specifiers(line) {
                                    resolved.extend(
                                        self.modules(file, &specifier)
                                            .into_iter()
                                            .map(str::to_string),
                                    );
                                }
                            }
                        }
                        names
                            .1
                            .entry(tag_name(&alias))
                            .or_default()
                            .extend(resolved);
                    }
                }
            }
            names
        });
        let mut out: Vec<&str> = Vec::new();
        for word in words(source).collect::<HashSet<_>>() {
            if word == known {
                continue;
            }
            let named = [exports.get(word), exports.get(&tag_name(word))];
            out.extend(named.into_iter().flatten().flatten().map(String::as_str));
            if word.len() > 1 && word.starts_with('$') {
                // Nuxt runs every plugin, and `$name` is what one provides.
                out.extend(self.in_folder("plugins"));
            }
        }
        for tag in tags(source) {
            match tag.as_str() {
                "nuxtpage" | "routerview" => out.extend(self.in_folder("pages")),
                "nuxtlayout" => out.extend(self.in_folder("layouts")),
                _ => {}
            }
            // `components/user/Card.vue` is `UserCard`, and `LazyUserCard`.
            for (at, _) in tag.char_indices() {
                let named = components.get(&tag[at..]);
                out.extend(named.into_iter().flatten().map(String::as_str));
            }
        }
        Some(out)
    }
}

/// Whether a line of an object starts with `key:`.
fn starts_with_key(line: &str) -> bool {
    line.split_once(':')
        .is_some_and(|(key, _)| words(key).eq([key.trim()]))
}

fn is_component(module: &str) -> bool {
    module.ends_with(".vue") || module.ends_with(".svelte")
}

/// A module's path without a component extension and a last `index`.
fn bare_module(module: &str) -> &str {
    let module = module_path(module);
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
        for entry in read_dir_at(&root.join(&folder)).ok()? {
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

/// Every word of `source` that may name a component, as [`tag_name`] spells it:
/// `SideBar`, `side-bar` or `<counter`.
fn tags(source: &str) -> HashSet<String> {
    let mut before = ' ';
    source
        .split_inclusive(|ch: char| !(ch.is_alphanumeric() || ch == '-' || ch == '_'))
        .filter_map(|word| {
            let opens = std::mem::replace(&mut before, word.chars().next_back()?) == '<';
            (opens || word.contains('-') || word.starts_with(char::is_uppercase))
                .then(|| tag_name(word))
        })
        .collect()
}

fn tag_name(name: &str) -> String {
    name.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn words(source: &str) -> impl Iterator<Item = &str> {
    source
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .filter(|word| !word.is_empty())
}

/// The names that `source` exports, but for a default export.
fn exported_names(source: &str) -> Vec<String> {
    const LEADING: &[&str] = &[
        "async", "const", "let", "var", "function", "class", "declare", "abstract", "enum",
    ];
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
                (None, Some("default" | "type" | "interface" | "namespace" | "from") | None) => {
                    Vec::new()
                }
                (None, Some(name)) => more_declarators(rest).chain([name.to_string()]).collect(),
            }
        })
        .collect()
}

fn bare_text(source: &str) -> String {
    source.replace(['"', '\'', ' ', '\t'], "")
}

/// The names after the first in `const a = 0, b = 1`.
fn more_declarators(rest: &str) -> impl Iterator<Item = String> {
    let mut depth = 0;
    rest.char_indices().filter_map(move |(at, ch)| {
        depth += i32::from("([{".contains(ch)) - i32::from(")]}".contains(ch));
        let after = (ch == ',' && depth == 0).then(|| rest[at + 1..].trim_start())?;
        let name = words(after).next()?;
        let value = after.strip_prefix(name)?.trim_start();
        value.starts_with(['=', ':']).then(|| name.to_string())
    })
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
        let is_dependency = self.any_above(importer, "package.json", |text| {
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
        });
        is_dependency && !self.is_aliased(importer, &name)
    }

    /// Whether a config gives a dependency another place: `lib: '/src/lib.ts'`.
    fn is_aliased(&self, importer: &Path, name: &str) -> bool {
        let gives_place = |text: &str| {
            let text = bare_text(text);
            text.contains(&format!("find:{name}"))
                || text.match_indices(&format!("{name}:")).any(|(at, key)| {
                    let value = &text[at + key.len()..];
                    let own = ["{", "true", "false", name];
                    text[..at].ends_with(['{', ',', '\n'])
                        && !own.iter().any(|own| value.starts_with(own))
                })
        };
        CONFIGS
            .split(' ')
            .any(|config| self.any_above(importer, config, gives_place))
    }

    /// Whether a bundler or runner config names `specifier`: it may be an alias
    /// for a file whose path need not end like it.
    fn is_configured(&self, importer: &Path, specifier: &str) -> bool {
        CONFIGS
            .split(' ')
            .any(|config| self.any_above(importer, config, |text| text.contains(specifier)))
    }

    /// Whether the project that holds `file` imports some names for its code.
    fn auto_imports(&self, file: &Path) -> bool {
        ["package.json"]
            .into_iter()
            .chain(CONFIGS.split(' '))
            .any(|config| {
                self.any_above(file, config, |text| {
                    ["nuxt", "Nuxt", "wxt", "auto-import", "vue-components"]
                        .iter()
                        .any(|tool| text.contains(tool))
                })
            })
    }

    /// Whether a runner config spreads a preset that wires auto-imports.
    fn uses_auto_import_preset(&self, file: &Path) -> bool {
        CONFIGS.split(' ').any(|config| {
            self.any_above(file, config, |text| {
                text.contains("...preset")
                    || text.contains("unplugin-auto-import")
                    || text.contains("AutoImport(")
            })
        })
    }

    /// For each config name, the nearest file above `file` that holds text.
    fn configs_above(&self, file: &Path) -> Vec<PathBuf> {
        let Some(root) = self.root else {
            return Vec::new();
        };
        let nearest = |name: &str| {
            file.ancestors()
                .skip(1)
                .map(|folder| folder.join(name))
                .find(|path| self.holds_text(root, path))
        };
        CONFIGS.split(' ').filter_map(nearest).collect()
    }

    fn holds_text(&self, root: &Path, path: &Path) -> bool {
        if let Some(text) = self.texts.borrow().get(path) {
            return !text.is_empty();
        }
        !self.text(root, path).is_empty()
    }

    fn text(&self, root: &Path, path: &Path) -> String {
        let mut texts = self.texts.borrow_mut();
        let text = texts.entry(path.to_path_buf()).or_insert_with_key(|path| {
            super::super::read_source_text(&root.join(path)).unwrap_or_default()
        });
        text.clone()
    }
}

/// The entry files of the workspace packages that `configs` import.
fn preset_packages(root: &Path, configs: &[Cow<'_, str>]) -> std::collections::BTreeSet<PathBuf> {
    configs
        .iter()
        .flat_map(|text| super::import_specifiers(text))
        .filter(|specifier| !is_relative_specifier(specifier))
        .filter_map(|specifier| preset_index_in_workspace(root, &specifier))
        .collect()
}

/// The preset entry file for a workspace package `name`, when it exists.
fn preset_index_in_workspace(root: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty()
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || Path::new(name).is_absolute()
    {
        return None;
    }
    let root = root.canonicalize().ok()?;
    for stem in ["index.ts", "index.js", "index.mjs", "index.cjs"] {
        let path = PathBuf::from("packages").join(name).join(stem);
        let full = root.join(&path);
        if !full.is_file() {
            continue;
        }
        let full = full.canonicalize().ok()?;
        if full.starts_with(&root) {
            return Some(path);
        }
    }
    None
}

/// The paths of `const names = ['./a.ts']` lists that a `setupFiles: names`
/// of the same file uses.
fn setup_files_from_bindings(source: &str) -> Vec<String> {
    let used: HashSet<&str> = source
        .match_indices("setupFiles")
        .filter_map(|(at, key)| {
            let value = source[at + key.len()..].trim_start().strip_prefix(':')?;
            value
                .trim_start()
                .split(|ch: char| ch.is_whitespace() || matches!(ch, '}' | ']' | ','))
                .next()
        })
        .filter(|name| !name.is_empty() && !name.starts_with('['))
        .collect();
    if used.is_empty() {
        return Vec::new();
    }
    let mut lists: HashMap<&str, Vec<String>> = HashMap::new();
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let Some((left, right)) = line.split_once('=') else {
            continue;
        };
        let Some((_, name)) = left.split_once("const ") else {
            continue;
        };
        let name = name.split(':').next().unwrap_or_default().trim();
        if !used.contains(name) {
            continue;
        }
        let Some(open) = right.find('[') else {
            continue;
        };
        let paths: Vec<String> = bracket_literal(&source[start + left.len() + 1 + open..])
            .split(['"', '\'', '`'])
            .skip(1)
            .step_by(2)
            .filter(|path| path.starts_with(['.', '/']))
            .map(str::to_string)
            .collect();
        if !paths.is_empty() {
            lists.insert(name, paths);
        }
    }
    lists.into_values().flatten().collect()
}

fn manual_mock_specifiers(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for call in ["vi.mock", "jest.mock", "jest.doMock"] {
        for (at, _) in source.match_indices(call) {
            let rest = source[at + call.len()..].trim_start();
            let Some(rest) = rest.strip_prefix('(') else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(quote) = rest
                .chars()
                .next()
                .filter(|ch| matches!(ch, '"' | '\'' | '`'))
            else {
                continue;
            };
            let body = &rest[quote.len_utf8()..];
            let Some(end) = body.find(quote) else {
                continue;
            };
            let specifier = &body[..end];
            let tail = body[end + quote.len_utf8()..].trim_start();
            let has_factory = tail
                .strip_prefix(',')
                .map(str::trim_start)
                .is_some_and(|arg| {
                    let end = arg.find(')').unwrap_or(arg.len());
                    !arg[..end].trim().is_empty()
                });
            if !has_factory {
                out.push(specifier.to_string());
            }
        }
    }
    out
}

fn manual_mock_keys(texts: &HashMap<String, (PathBuf, Cow<'_, str>)>, module: &str) -> Vec<String> {
    let module = module_path(module);
    let parent = module.rsplit_once('/').map_or("", |(parent, _)| parent);
    let leaf = module.rsplit('/').next().unwrap_or(module);
    let mock_base = if parent.is_empty() {
        format!("__mocks__/{leaf}")
    } else {
        format!("{parent}/__mocks__/{leaf}")
    };
    texts
        .keys()
        .filter(|key| bare_module(key) == mock_base)
        .cloned()
        .collect()
}

fn page_middleware_names(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in source.match_indices("middleware") {
        let tail = source[at + "middleware".len()..].trim_start();
        let Some(tail) = tail.strip_prefix(':') else {
            continue;
        };
        let tail = tail.trim_start();
        if let Some(inner) = tail
            .strip_prefix('[')
            .map(|rest| rest.split(']').next().unwrap_or_default())
        {
            for literal in inner.split(['"', '\'', '`']).skip(1).step_by(2) {
                if !literal.is_empty() {
                    out.push(literal.to_string());
                }
            }
        } else if let Some(quote) = tail
            .chars()
            .next()
            .filter(|ch| matches!(ch, '"' | '\'' | '`'))
        {
            let body = &tail[quote.len_utf8()..];
            if let Some(end) = body.find(quote) {
                let name = &body[..end];
                if !name.is_empty() {
                    out.push(name.to_string());
                }
            }
        }
    }
    out
}

fn plugin_component_registrations(source: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (at, _) in source.match_indices(".component(") {
        let args = source[at + ".component(".len()..]
            .split(')')
            .next()
            .unwrap_or_default();
        let mut parts = args.split(',').map(str::trim);
        let alias = parts.next().and_then(strip_string_literal);
        let binding = parts
            .next()
            .map(|binding| {
                binding
                    .trim_matches(|ch: char| ch.is_whitespace() || ch == ')')
                    .to_string()
            })
            .filter(|binding| !binding.is_empty());
        if let (Some(alias), Some(binding)) = (alias, binding) {
            out.push((alias, binding));
        }
    }
    out
}

fn strip_string_literal(token: &str) -> Option<String> {
    let quote = token.chars().next()?;
    if !matches!(quote, '"' | '\'' | '`') {
        return None;
    }
    token
        .strip_prefix(quote)?
        .strip_suffix(quote)
        .map(str::to_string)
}

fn parse_auto_import_aliases(text: &str) -> NamedModules {
    let mut out = NamedModules::new();
    let mut search_at = 0;
    while let Some(from_at) = text[search_at..].find("from:") {
        let from_at = search_at + from_at;
        let Some(from) = text[from_at..].split(['\"', '\'', '`']).nth(1) else {
            search_at = from_at + 5;
            continue;
        };
        let module = auto_import_module_path(from);
        let region_end = text[from_at..]
            .find('}')
            .map(|at| from_at + at)
            .unwrap_or(text.len());
        let region = &text[from_at..region_end];
        for (at, _) in region.match_indices("['") {
            let tail = &region[at + 2..];
            let end = tail.find(']').unwrap_or(0);
            let pair = &tail[..end];
            if let Some(local) = auto_import_tuple_local(pair) {
                out.entry(local).or_default().push(module.clone());
            }
        }
        search_at = region_end;
    }
    out
}

/// The local binding from an `unplugin-auto-import` `[export, local]` tuple fragment.
fn auto_import_tuple_local(pair: &str) -> Option<String> {
    let parts = pair
        .split(',')
        .filter_map(|part| strip_string_literal(part.trim()))
        .collect::<Vec<_>>();
    match parts.as_slice() {
        [] => None,
        [only] => Some(only.clone()),
        [_, local, ..] => Some(local.clone()),
    }
}

/// Longest list read, in characters: a file may open many it never closes.
const MAX_LIST: usize = 20_000;

/// The list that `source` starts with, or nothing when it is not closed.
fn bracket_literal(source: &str) -> &str {
    let mut depth = 0usize;
    for (at, ch) in source.char_indices().take(MAX_LIST) {
        match ch {
            '[' => depth += 1,
            ']' if depth <= 1 => return &source[..=at],
            ']' => depth -= 1,
            _ => {}
        }
    }
    ""
}

fn auto_import_module_path(from: &str) -> String {
    let trimmed = from
        .trim()
        .trim_start_matches(['.', '/'])
        .trim_end_matches(".ts");
    normalized_module_path(Path::new(trimmed))
}

#[cfg(test)]
#[path = "other_tests/tests.rs"]
mod tests;
