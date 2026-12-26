//! Owners a test reaches only through a component file (#20700).
//!
//! ripr does not read single-file components (`.vue`, `.svelte`). In a Vue or
//! Svelte app most helpers, composables and stores are imported by such a
//! file, and the tests mount the component. No TypeScript import then links a
//! test to the helper, and a confident `no_static_path` with "analysis
//! complete" would be wrong: the tests may well observe the change.
//!
//! [`UnreadComponents`] follows imports from every test file. Component files
//! are read for their imports only. An owner that a component on such a route
//! imports, or that a module below the component imports, reads unknown, and
//! the run is not complete. Nothing here relates a test or credits an oracle.
//! A component no test loads changes nothing: code no test reaches keeps its
//! `no_static_path`.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use super::computed_module_loads::{import_target, module_imports};
use super::offpath_mocks::{Edge, ModuleGraph, ModuleGraphInputs, import_specifiers};
use super::paths::{is_relative_specifier, normalized_path};
use super::related_tests::{
    ImporterAliasMap, ReExportIndex, importer_alias_map, module_entry_stand_ins,
    normalized_module_path, normalized_relative_import_module,
};
use super::types::{TypeScriptImport, TypeScriptOwner};

/// Component file extensions whose imports are followed.
const COMPONENT_EXTENSIONS: &[&str] = &["vue", "svelte"];

/// At most this many files below a component are parsed for their imports.
/// Owners imported only past the bound keep the reading ripr had before.
const MAX_FILES_BELOW_COMPONENTS: usize = 2_000;

/// A test's route into a component.
#[derive(Clone, Debug)]
struct Route {
    test_file: PathBuf,
    /// The component nearest to the importing file on this route.
    component: PathBuf,
}

/// A component, or a module below one, with its imports.
#[derive(Debug)]
struct Importer {
    file: PathBuf,
    route: Route,
    imports: Vec<TypeScriptImport>,
}

/// The component one finding was read unknown for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ComponentReach {
    pub(crate) component: PathBuf,
    /// The finding's `missing` line.
    pub(crate) missing: String,
}

/// The files a test loads through a component, walked on first use.
pub(crate) struct UnreadComponents<'a> {
    inputs: &'a ModuleGraphInputs<'a>,
    test_files: Vec<&'a Path>,
    importers: OnceCell<Vec<Importer>>,
    /// Every reading handed out, so the run can name the components of the
    /// findings that used one.
    given: RefCell<BTreeMap<String, PathBuf>>,
}

impl<'a> UnreadComponents<'a> {
    pub(crate) fn new(
        inputs: &'a ModuleGraphInputs<'a>,
        test_files: impl IntoIterator<Item = &'a Path>,
    ) -> Self {
        let mut test_files: Vec<&Path> = test_files.into_iter().collect();
        test_files.sort_unstable();
        test_files.dedup();
        Self {
            inputs,
            test_files,
            importers: OnceCell::new(),
            given: RefCell::new(BTreeMap::new()),
        }
    }

    /// How a test may reach `owner` through a component, if one does.
    pub(crate) fn reach(
        &self,
        owner: &TypeScriptOwner,
        reexport_index: &ReExportIndex,
    ) -> Option<ComponentReach> {
        let importers = self
            .importers
            .get_or_init(|| importers_below_components(self.inputs, &self.test_files));
        if importers.is_empty() {
            return None;
        }
        let mut targets = vec![import_target(owner)];
        targets.extend(module_entry_stand_ins(owner).iter().map(import_target));
        let owner_module = normalized_module_path(&owner.file);
        let importer = importers.iter().find(|importer| {
            importer.file != owner.file
                && importer.imports.iter().any(|import| {
                    self.binds(importer, import, &targets, &owner_module, reexport_index)
                })
        })?;
        let name = owner.class_name.as_deref().unwrap_or(&owner.name);
        let test = normalized_path(&importer.route.test_file);
        let component = normalized_path(&importer.route.component);
        let through = if importer.file == importer.route.component {
            format!("which reaches `{name}`")
        } else {
            format!(
                "which reaches `{name}` through `{}`",
                normalized_path(&importer.file)
            )
        };
        let missing = format!(
            "`{test}` loads `{component}`, {through}. ripr does not read `.{}` files, so whether that test observes the change is not established either way.",
            component_extension(&component).unwrap_or("vue")
        );
        self.given
            .borrow_mut()
            .insert(missing.clone(), importer.route.component.clone());
        Some(ComponentReach {
            component: importer.route.component.clone(),
            missing,
        })
    }

    fn binds(
        &self,
        importer: &Importer,
        import: &TypeScriptImport,
        targets: &[TypeScriptOwner],
        owner_module: &str,
        reexport_index: &ReExportIndex,
    ) -> bool {
        let ModuleGraphInputs {
            alias_map,
            workspace_root,
            ..
        } = *self.inputs;
        if import.namespace {
            // `import * as labels from './label'` reads any export.
            return normalized_relative_import_module(
                &importer.file,
                &import.source,
                alias_map,
                workspace_root,
            )
            .as_deref()
                == Some(owner_module);
        }
        targets.iter().any(|target| {
            reexport_index.import_binds_owner(
                &importer.file,
                import,
                target,
                alias_map,
                workspace_root,
            )
        })
    }

    /// The components behind the findings that kept a reading from
    /// [`Self::reach`], each with how many findings it covers.
    pub(crate) fn components_of<'f>(
        &self,
        missing_lines: impl IntoIterator<Item = &'f [String]>,
    ) -> BTreeMap<PathBuf, u64> {
        let given = self.given.borrow();
        let mut components = BTreeMap::new();
        if given.is_empty() {
            return components;
        }
        for lines in missing_lines {
            if let Some(component) = lines.iter().find_map(|line| given.get(line)) {
                *components.entry(component.clone()).or_default() += 1;
            }
        }
        components
    }
}

/// `vue` or `svelte` when `path` names a component file.
fn component_extension(path: &str) -> Option<&'static str> {
    COMPONENT_EXTENSIONS.iter().copied().find(|extension| {
        path.strip_suffix(extension)
            .is_some_and(|stem| stem.ends_with('.'))
    })
}

/// Every file a test loads through a component, nearest first. A module two
/// routes reach keeps the first.
fn importers_below_components(
    inputs: &ModuleGraphInputs<'_>,
    test_files: &[&Path],
) -> Vec<Importer> {
    let mentions_component = |source: &String| {
        COMPONENT_EXTENSIONS
            .iter()
            .any(|extension| source.contains(&format!(".{extension}")))
    };
    if !inputs.sources.values().any(mentions_component) {
        return Vec::new();
    }
    let graph = ModuleGraph::new(inputs);
    let mut importers = Vec::new();
    // A file reached without a component may be reached through one as well.
    let mut plain: HashSet<PathBuf> = HashSet::new();
    let mut below: HashSet<PathBuf> = HashSet::new();
    let mut queue: VecDeque<(PathBuf, PathBuf, Option<Route>)> = test_files
        .iter()
        .map(|file| (file.to_path_buf(), file.to_path_buf(), None))
        .collect();
    while let Some((file, test_file, route)) = queue.pop_front() {
        let seen = if route.is_some() {
            &mut below
        } else {
            &mut plain
        };
        if !seen.insert(file.clone()) {
            continue;
        }
        let read_component;
        let source = match graph.module(&normalized_module_path(&file)) {
            Some((_, source)) => source,
            None => match component_script(inputs, &file) {
                Some(script) => {
                    read_component = script;
                    read_component.as_str()
                }
                None => continue,
            },
        };
        for specifier in import_specifiers(source) {
            if let Some(component) = component_file(inputs, &file, &specifier) {
                let route = Route {
                    test_file: test_file.clone(),
                    component: component.clone(),
                };
                queue.push_back((component, test_file.clone(), Some(route)));
            } else if let Edge::Module(module) = graph.resolve(&file, &specifier)
                && let Some((next, _)) = graph.module(&module)
            {
                queue.push_back((next.to_path_buf(), test_file.clone(), route.clone()));
            }
        }
        if let Some(route) = route {
            // A component's script block parses as the TypeScript module it is.
            let parsed_as = if file == route.component {
                file.with_extension("ts")
            } else {
                file.clone()
            };
            let imports = module_imports(&parsed_as, source)
                .or_else(|| module_imports(&parsed_as.with_extension("tsx"), source));
            if let Some(imports) = imports {
                importers.push(Importer {
                    file,
                    route,
                    imports,
                });
            }
            if below.len() >= MAX_FILES_BELOW_COMPONENTS {
                break;
            }
        }
    }
    importers
}

/// The component file `specifier` names from `importer`, when it is a regular
/// file in the workspace.
fn component_file(
    inputs: &ModuleGraphInputs<'_>,
    importer: &Path,
    specifier: &str,
) -> Option<PathBuf> {
    // A bundler query (`./Icon.vue?raw`) loads the same file.
    let specifier = specifier.split('?').next().unwrap_or(specifier);
    component_extension(specifier)?;
    let root = inputs.workspace_root?;
    if !is_relative_specifier(specifier) {
        let alias_map = inputs.alias_map?;
        return match importer_alias_map(alias_map, root, importer) {
            ImporterAliasMap::Nested(nested) => nested.exact_file(specifier),
            ImporterAliasMap::Root | ImporterAliasMap::NestedUnavailable(_) => {
                alias_map.exact_file(specifier)
            }
        };
    }
    let module =
        normalized_relative_import_module(importer, specifier, inputs.alias_map, Some(root))?;
    let file = PathBuf::from(module);
    let on_disk = std::fs::symlink_metadata(root.join(&file)).ok()?;
    on_disk.is_file().then_some(file)
}

/// The text of a component's `<script>` blocks.
fn component_script(inputs: &ModuleGraphInputs<'_>, file: &Path) -> Option<String> {
    component_extension(&normalized_path(file))?;
    let source = super::read_source_text(&inputs.workspace_root?.join(file))?;
    Some(script_blocks(&source))
}

/// The `>` that closes an opening tag. A quoted attribute value may hold one
/// (`generic="T extends Record<string, number>"`).
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (at, ch) in tag.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None if matches!(ch, '"' | '\'') => quote = Some(ch),
            None if ch == '>' => return Some(at),
            None => {}
        }
    }
    None
}

fn script_blocks(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(at) = rest.find("<script") {
        let tag = &rest[at + "<script".len()..];
        let Some(open) = tag_end(tag) else {
            break;
        };
        let body = &tag[open + 1..];
        let Some(close) = body.find("</script") else {
            break;
        };
        out.push_str(&body[..close]);
        out.push('\n');
        rest = &body[close..];
    }
    out
}

#[cfg(test)]
mod tests;
