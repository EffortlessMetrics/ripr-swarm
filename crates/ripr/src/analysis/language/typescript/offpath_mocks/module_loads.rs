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

/// Bundler and runner configs, which may name aliases and auto-imports.
const CONFIGS: &str = "nuxt.config.ts nuxt.config.js vite.config.ts vite.config.mts vite.config.js \
     vitest.config.ts vitest.config.mts vitest.config.js";

/// Modules Nuxt makes up or brings along. A name of the project that one of
/// them holds is found by the name.
const NUXT_MODULES: &[&str] = &["#app", "#imports", "#components", "#build", "vue-router"];

/// Most directory entries read while looking for component files.
const MAX_ENTRIES: usize = 200_000;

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
fn source_names_any_member(source: &str, member_keys: &HashSet<&str>) -> bool {
    member_keys
        .iter()
        .any(|key| words(source).any(|word| word == *key))
}

/// Like [`module_loaded_by_other_tests`], but requires an intermediary file on
/// the path from another test to the owner to name one of `member_keys`
/// (#22201). Fail-open edges answer `false`.
pub(crate) fn module_loaded_by_other_tests_naming_members(
    (owner_module, owner_name): (&str, &str),
    is_method: bool,
    all_tests: &[TypeScriptTest],
    read_files: &HashSet<&Path>,
    inputs: &ModuleGraphInputs<'_>,
    member_keys: &HashSet<&str>,
) -> bool {
    module_loaded_by_other_tests_impl(
        (owner_module, owner_name),
        is_method,
        all_tests,
        read_files,
        inputs,
        Some(member_keys),
    )
}

pub(crate) fn module_loaded_by_other_tests(
    (owner_module, owner_name): (&str, &str),
    is_method: bool,
    all_tests: &[TypeScriptTest],
    read_files: &HashSet<&Path>,
    inputs: &ModuleGraphInputs<'_>,
) -> bool {
    module_loaded_by_other_tests_impl(
        (owner_module, owner_name),
        is_method,
        all_tests,
        read_files,
        inputs,
        None,
    )
}

fn module_loaded_by_other_tests_impl(
    (owner_module, owner_name): (&str, &str),
    is_method: bool,
    all_tests: &[TypeScriptTest],
    read_files: &HashSet<&Path>,
    inputs: &ModuleGraphInputs<'_>,
    require_member_names: Option<&HashSet<&str>>,
) -> bool {
    let fail_open = || require_member_names.is_none();
    let Some(project) = Project::new(inputs) else {
        return fail_open();
    };
    let mut path_names_member = false;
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
        .map(normalized_module_path)
        .chain(project.setup_files().map(str::to_string))
        .collect();
    if is_method {
        // A mock under `__mocks__` stands in for a module the class loads.
        seen.extend(project.in_folder("__mocks__").map(str::to_string));
        if !seen.insert(owner_module.to_string()) {
            return fail_open();
        }
    }
    // A related test may still use a wrapper of the owner it does not import.
    for file in read_files {
        let text = project.texts.get(&normalized_module_path(file));
        let used = text.and_then(|(file, text)| project.auto_imported(file, text, owner_name));
        let Some(used) = used else {
            return fail_open();
        };
        seen.extend(used.into_iter().map(str::to_string));
    }
    let mut queue: Vec<String> = seen.iter().cloned().collect();
    while let Some(module) = queue.pop() {
        let Some((file, source)) = project.texts.get(&module) else {
            return fail_open();
        };
        if let Some(member_keys) = require_member_names
            && module != owner_module
            && source_names_any_member(source, member_keys)
        {
            path_names_member = true;
        }
        let auto_imports = project.manifests.auto_imports(file);
        let (Some(loaded), Some(globbed), Some(auto)) = (
            actual_modules(source),
            project.globbed(source),
            project.auto_imported(file, source, ""),
        ) else {
            return fail_open();
        };
        if has_computed_import(source) && !imports_listed_paths(source)
            || !(is_method && module == owner_module)
                && words(source).any(|word| word == owner_name)
        {
            return fail_open();
        }
        let imported = imported_modules(source);
        let mut next = [globbed, auto].concat();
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
                let pages: Vec<&str> = project.in_folder("pages").collect();
                if pages.is_empty() {
                    return fail_open();
                }
                next.extend(pages);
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
                return fail_open();
            }
            next.extend(named);
        }
        if next.iter().any(|module| *module == owner_module) {
            return require_member_names.is_some_and(|_| path_names_member) || fail_open();
        }
        for next in next {
            if seen.insert(next.to_string()) {
                queue.push(next.to_string());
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
        let mut texts: HashMap<_, _> = graph
            .files
            .iter()
            .filter_map(|(module, file)| {
                let source: &'a String = graph.sources.get(&normalized_path(file))?;
                let text = Cow::Borrowed(source.as_str());
                Some((module.clone(), ((*file).clone(), text)))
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
            names: std::cell::OnceCell::new(),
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
            let before = call.split(['"', '\'', '`']).next()?;
            if folder.is_empty() || before.split_once('(')?.1.contains('[') {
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

    /// The modules whose path has the folder `name`, itself in any folder.
    fn in_folder(&self, name: &str) -> impl Iterator<Item = &str> {
        self.texts
            .keys()
            .map(String::as_str)
            .filter(move |module| module.rsplit('/').skip(1).any(|part| part == name))
    }

    /// The files a test runner config names after `setupFiles`, up to a line that
    /// starts with another key.
    fn setup_files(&self) -> impl Iterator<Item = &str> {
        self.texts
            .iter()
            .filter(|(module, _)| module.ends_with(".config") || module.contains("vitest"))
            .flat_map(|(_, (file, source))| {
                source
                    .split("setupFiles")
                    .skip(1)
                    .flat_map(|list| {
                        let mut lines = list.lines();
                        let first = lines.next().into_iter();
                        first.chain(lines.take_while(|line| !starts_with_key(line)))
                    })
                    .flat_map(|line| line.split(['"', '\'', '`']))
                    .flat_map(|path| self.modules(file, path))
            })
    }

    /// The modules `source` can use without an import, by any name but `known`.
    /// `None` when its tags cannot be read.
    fn auto_imported(&self, file: &Path, source: &str, known: &str) -> Option<Vec<&str>> {
        if !self.manifests.auto_imports(file) {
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
            let name = name.to_string_lossy();
            if entry.file_type().ok()?.is_dir() {
                if !name.starts_with('.') && !["node_modules", "dist"].contains(&name.as_ref()) {
                    folders.push(path);
                }
            } else if name == "package.json" || is_component(&name) {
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
        if is_relative_specifier(specifier) || self.members.contains(&name) {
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
}
