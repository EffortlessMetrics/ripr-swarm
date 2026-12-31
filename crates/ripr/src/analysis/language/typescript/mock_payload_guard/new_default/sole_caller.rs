//! Whether the changed line is the one place that can call the mocked method
//! with the new literal (RIPR-SPEC-0247 rule 7).
//!
//! The mock hears a call on an instance of the class, and the owner keeps its
//! instance to itself. So another module can reach the mock only when it loads
//! the class or the owner. The walk starts at the test file and the owner's
//! module and reads every workspace module they load. None of them may do
//! either. Packages from outside the workspace cannot import workspace code,
//! so they are not read. They can import the class when it is a package's own:
//! then only frameworks and runners may be loaded. Anything unread refuses.

use super::super::super::offpath_mocks::{Edge, ModuleGraph, ModuleGraphInputs};
use super::super::super::related_tests::{normalized_module_path, package_root_for_file_path};
use super::super::super::tsconfig::TsAliasMap;
use super::OwnerModule;
use super::module_scan::{Load, LoadKind, Mention, ModuleScan, Use};
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Most modules one walk reads before it refuses.
const MAX_MODULES: usize = 192;

/// Most re-exports followed to the spied class.
const MAX_REEXPORTS: usize = 6;

/// Files a loader reads that run no workspace code.
const ASSETS: [&str; 9] = [
    "css", "scss", "sass", "less", "svg", "png", "jpg", "json", "woff2",
];

/// Packages that load no class a test replaces.
const FRAMEWORKS: [&str; 15] = [
    "react",
    "react-dom",
    "preact",
    "solid-js",
    "vue",
    "vitest",
    "@jest/globals",
    "bun:test",
    "@testing-library/react",
    "@testing-library/preact",
    "@testing-library/vue",
    "@testing-library/dom",
    "@testing-library/jest-dom",
    "@testing-library/user-event",
    "@solidjs/testing-library",
];

/// The export a file loads: the module's specifier as the file spells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Export {
    pub(super) importer: PathBuf,
    pub(super) specifier: String,
    pub(super) name: String,
    /// What the importer calls it.
    pub(super) local: String,
}

/// The run's sources and how a specifier finds one.
pub(crate) struct Modules<'a> {
    pub(crate) root: &'a Path,
    pub(crate) sources: &'a HashMap<PathBuf, String>,
    pub(crate) alias_map: Option<&'a TsAliasMap>,
    pub(crate) changes: &'a Changes,
}

/// The files a diff changes, by module path.
#[derive(Clone, Debug, Default)]
pub(crate) struct Changes(HashMap<String, ChangedFile>);

impl Changes {
    pub(crate) fn of(files: &[ChangedFile]) -> Self {
        Self(
            files
                .iter()
                .map(|file| (normalized_module_path(&file.path), file.clone()))
                .collect(),
        )
    }

    pub(super) fn get(&self, module: &str) -> Option<&ChangedFile> {
        self.0.get(module)
    }

    /// Every line that the diff removes, in any of its files.
    pub(crate) fn removed_lines(&self) -> impl Iterator<Item = &str> {
        self.0
            .values()
            .flat_map(|file| file.removed_lines.iter().map(|line| line.text.as_str()))
    }

    /// The text of `module` and, when the diff changes it, its old text.
    fn versions<'s>(&self, module: &str, source: &'s str) -> Option<Vec<Cow<'s, str>>> {
        let mut versions = vec![Cow::Borrowed(source)];
        if let Some(changed) = self.get(module) {
            versions.push(Cow::Owned(reconstruct_old_source(source, changed)?));
        }
        Some(versions)
    }
}

impl<'a> Modules<'a> {
    pub(crate) fn new(
        root: &'a Path,
        sources: &'a HashMap<PathBuf, String>,
        alias_map: Option<&'a TsAliasMap>,
        changes: &'a Changes,
    ) -> Self {
        Self {
            root,
            sources,
            alias_map,
            changes,
        }
    }

    /// Whether the workspace holds a `__mocks__` module.
    pub(super) fn has_manual_mocks(&self) -> bool {
        self.sources
            .keys()
            .any(|file| file.iter().any(|part| part == "__mocks__"))
    }

    /// The files with a module path of their own. Of `run.js` beside `run.ts`
    /// the loader takes one, by its own order.
    fn files(&self) -> Vec<PathBuf> {
        let mut by_module: HashMap<String, Vec<&PathBuf>> = HashMap::new();
        for file in self.sources.keys() {
            by_module
                .entry(normalized_module_path(file))
                .or_default()
                .push(file);
        }
        by_module
            .into_values()
            .filter_map(|files| match files.as_slice() {
                [only] => Some((*only).clone()),
                _ => None,
            })
            .collect()
    }

    fn inputs<'f>(&'f self, files: &'f [PathBuf]) -> ModuleGraphInputs<'f> {
        ModuleGraphInputs {
            workspace_files: files,
            sources: self.sources,
            alias_map: self.alias_map,
            workspace_root: Some(self.root),
            aliases_modeled: true,
        }
    }

    /// Runs `ask` over the graph of these modules.
    pub(super) fn with_walk<T>(
        &self,
        method: &str,
        owner: &OwnerModule<'_>,
        ask: impl FnOnce(&Walk<'_>) -> T,
    ) -> T {
        let files = self.files();
        let inputs = self.inputs(&files);
        ask(&Walk {
            graph: ModuleGraph::new(&inputs),
            modules: self,
            method,
            owner: normalized_module_path(owner.file),
            read: RefCell::default(),
        })
    }

    /// Whether `specifier` names a package installed from outside the
    /// workspace: the importer's manifest or the root one declares it with a
    /// version, or it belongs to Node or to a test runner.
    fn is_outside_package(&self, importer: &Path, specifier: &str) -> bool {
        if specifier.starts_with("node:")
            || ["vitest", "@jest/globals", "bun:test"].contains(&specifier)
        {
            return true;
        }
        if self.alias_map.is_some_and(|map| {
            map.paths_key_matches(specifier) || map.workspace_package_dir_for(specifier).is_some()
        }) {
            return false;
        }
        let package = package_of(specifier);
        let mut dirs = vec![PathBuf::from(".")];
        dirs.extend(package_root_for_file_path(importer, self.root));
        let mut declared = false;
        for dir in dirs {
            let path = self.root.join(dir).join("package.json");
            let Some(manifest) =
                super::super::super::bounded_read::read_config_capped(self.root, &path)
                    .ok()
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            else {
                continue;
            };
            for field in [
                "dependencies",
                "devDependencies",
                "peerDependencies",
                "optionalDependencies",
            ] {
                let Some(version) = manifest
                    .get(field)
                    .and_then(|list| list.get(package))
                    .and_then(serde_json::Value::as_str)
                else {
                    continue;
                };
                if ["workspace:", "file:", "link:", "portal:", "."]
                    .iter()
                    .any(|local| version.starts_with(local))
                {
                    return false;
                }
                declared = true;
            }
        }
        declared
    }
}

/// One question about the graph.
pub(super) struct Walk<'a> {
    graph: ModuleGraph<'a>,
    modules: &'a Modules<'a>,
    method: &'a str,
    /// The module path of the owner's file.
    owner: String,
    /// The scans of each module read so far.
    read: RefCell<HashMap<String, Option<Scans>>>,
}

/// A module's scan and, when the diff changes it, that of its old text.
type Scans = Rc<Vec<ModuleScan>>;

impl Walk<'_> {
    fn scans(&self, module: &str) -> Option<(&Path, Scans)> {
        let (file, source) = self.graph.module(module)?;
        if let Some(known) = self.read.borrow().get(module) {
            return Some((file, known.clone()?));
        }
        let read = || {
            let versions = self.modules.changes.versions(module, source)?;
            let scans = versions
                .iter()
                .map(|version| ModuleScan::read(file, version, self.method));
            Some(Rc::new(scans.collect::<Option<Vec<_>>>()?))
        };
        let scans = read();
        self.read
            .borrow_mut()
            .insert(module.to_string(), scans.clone());
        Some((file, scans?))
    }

    /// Whether a runner config in a directory above `test` speaks of concurrent
    /// tests. The package `concurrently` is something else.
    pub(super) fn config_runs_tests_together(&self, test: &Path) -> bool {
        let root = self.modules.root;
        let test = root.join(test);
        test.ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(root))
            .any(|dir| {
                let Ok(entries) = std::fs::read_dir(dir) else {
                    return true;
                };
                entries.flatten().any(|entry| {
                    is_runner_config(&entry.file_name().to_string_lossy())
                        && super::super::super::bounded_read::read_config_capped(
                            root,
                            &entry.path(),
                        )
                        .map_or(true, |text| {
                            text.replace("concurrently", "").contains("concurrent")
                        })
                })
            })
    }

    /// Whether `specifier` in `importer` names a module of this workspace.
    pub(super) fn is_workspace(&self, importer: &Path, specifier: &str) -> bool {
        matches!(self.graph.resolve(importer, specifier), Edge::Module(_))
    }

    pub(super) fn loads_owner(&self, importer: &Path, specifier: &str) -> bool {
        self.graph.resolve(importer, specifier) == Edge::Module(self.owner.clone())
    }

    /// Whether `specifier` in `importer` loads the module of `export`.
    pub(super) fn same_module(&self, export: &Export, importer: &Path, specifier: &str) -> bool {
        match self.graph.resolve(&export.importer, &export.specifier) {
            Edge::Module(module) => self.graph.resolve(importer, specifier) == Edge::Module(module),
            // One package name can stand for two installed copies only when
            // the files sit in different packages.
            Edge::Opaque(_) => {
                specifier == export.specifier
                    && package_root_for_file_path(importer, self.modules.root)
                        == package_root_for_file_path(&export.importer, self.modules.root)
            }
            Edge::Outside => false,
        }
    }

    /// Whether no module that `roots` load, and none those load, can run the
    /// owner or make an instance of the class. The `test` file and the owner's
    /// module are read by the caller. `declared_in` is the module of the class,
    /// or `None` when the test file replaces the module it is loaded from.
    pub(super) fn is_closed(
        &self,
        test: &Path,
        roots: &[(PathBuf, Vec<Load>)],
        class: &Export,
        declared_in: Option<&str>,
    ) -> bool {
        let mut seen: HashSet<String> = HashSet::new();
        // Modules that hand out the owner or the class under its own name.
        let mut carriers: HashSet<String> = HashSet::new();
        // `(importer, loaded module, whether it only passes exports on)` for
        // the modules this walk reads.
        let mut edges: Vec<(String, String, bool)> = Vec::new();
        let mut queue: VecDeque<(PathBuf, Load)> = roots
            .iter()
            .flat_map(|(file, loads)| loads.iter().map(|load| (file.clone(), load.clone())))
            .collect();
        let package_class = matches!(
            self.graph.resolve(&class.importer, &class.specifier),
            Edge::Opaque(_)
        );
        while let Some((importer, load)) = queue.pop_front() {
            let from = normalized_module_path(&importer);
            let read_by_caller = importer == test || from == self.owner;
            let resolved = self.graph.resolve(&importer, &load.specifier);
            // Every loader of a replaced module gets the replacement.
            let holds_class = match &resolved {
                Edge::Module(module) if declared_in == Some(module.as_str()) => true,
                _ => declared_in.is_none() && self.same_module(class, &importer, &load.specifier),
            };
            if holds_class || resolved == Edge::Module(self.owner.clone()) {
                if read_by_caller {
                    continue;
                }
                if !passes_on_as_is(&load.kind) {
                    return false;
                }
                carriers.insert(from);
                continue;
            }
            let module = match resolved {
                Edge::Module(module) => module,
                Edge::Outside if load.specifier.starts_with("node:") => continue,
                Edge::Outside => {
                    if is_asset(&load.specifier) {
                        continue;
                    }
                    return false;
                }
                Edge::Opaque(_) => {
                    if self.modules.is_outside_package(&importer, &load.specifier)
                        && (!package_class
                            || is_asset(&load.specifier)
                            || FRAMEWORKS.contains(&package_of(&load.specifier)))
                    {
                        continue;
                    }
                    return false;
                }
            };
            if !read_by_caller {
                edges.push((from, module.clone(), passes_on_as_is(&load.kind)));
            }
            if !seen.insert(module.clone()) {
                continue;
            }
            if seen.len() > MAX_MODULES {
                return false;
            }
            // The old code ran the old text of a changed module.
            let Some((file, scans)) = self.scans(&module) else {
                return false;
            };
            for scan in scans.iter() {
                if scan.opaque_load || scan.rebuilds_elements {
                    return false;
                }
                queue.extend(
                    scan.loads
                        .iter()
                        .map(|load| (file.to_path_buf(), load.clone())),
                );
            }
        }
        // A module that takes something from a carrier may take the owner or
        // the class.
        loop {
            let known = carriers.len();
            for (importer, module, passes_on) in &edges {
                if carriers.contains(module) {
                    if !passes_on {
                        return false;
                    }
                    carriers.insert(importer.clone());
                }
            }
            if carriers.len() == known {
                return true;
            }
        }
    }

    /// The module that declares the spied class and what it loads, when only a
    /// caller of the class can reach the method: the class extends nothing,
    /// keeps `this` to itself, and its file names the method once.
    pub(super) fn plain_class(&self, class: &Export) -> Option<(String, PathBuf, Vec<Load>)> {
        let mut importer = class.importer.clone();
        let mut specifier = class.specifier.clone();
        let mut name = class.name.clone();
        for _ in 0..MAX_REEXPORTS {
            let Edge::Module(module) = self.graph.resolve(&importer, &specifier) else {
                return None;
            };
            let (file, scans) = self.scans(&module)?;
            if name == "default"
                && let Some(local) = scans.first().and_then(|scan| scan.default_name.clone())
                && scans
                    .iter()
                    .all(|scan| scan.default_name.as_ref() == Some(&local))
                && scans
                    .iter()
                    .any(|scan| scan.classes.iter().any(|(class, _)| *class == local))
            {
                name = local;
            }
            let declares =
                |scan: &ModuleScan| scan.classes.iter().any(|(declared, _)| *declared == name);
            if scans.iter().any(declares) {
                let plain = scans.iter().all(|scan| {
                    scan.classes.contains(&(name.clone(), false))
                        && scan.bound_once(&name)
                        && scan.uses_of(&name).all(|how| *how == Use::Exported)
                        && scan.mentions == [Mention::Definition]
                        && !scan.this_escapes
                        && !scan.opaque
                        && !scan.opaque_load
                });
                let loads = scans.iter().flat_map(|scan| scan.loads.clone()).collect();
                return plain.then(|| (module, file.to_path_buf(), loads));
            }
            // A changed barrel may have passed on another class.
            let [scan] = scans.as_slice() else {
                return None;
            };
            let next = scan.loads.iter().find_map(|load| match &load.kind {
                LoadKind::ReExport(names) => names
                    .iter()
                    .find(|(_, exported)| *exported == name)
                    .map(|(local, _)| (load.specifier.clone(), local.clone())),
                _ => None,
            })?;
            importer = file.to_path_buf();
            (specifier, name) = next;
        }
        None
    }
}

/// `vitest.config.unit.ts`, `vite.config.js`, `vitest.workspace.json`.
fn is_runner_config(name: &str) -> bool {
    ["package.json", "bunfig.toml"].contains(&name)
        || name.starts_with("vitest.")
        || name.starts_with("vite.")
}

/// A file that a loader reads and that runs no workspace code;
/// `./styles.css?inline` too.
fn is_asset(specifier: &str) -> bool {
    let file = specifier.split('?').next().unwrap_or_default();
    file.rsplit_once('.')
        .is_some_and(|(_, extension)| ASSETS.contains(&extension))
}

/// `@scope/name` of `@scope/name/part`, `name` of `name/part`.
fn package_of(specifier: &str) -> &str {
    let parts = if specifier.starts_with('@') { 2 } else { 1 };
    specifier
        .match_indices('/')
        .nth(parts - 1)
        .and_then(|(end, _)| specifier.get(..end))
        .unwrap_or(specifier)
}

/// A re-export under the same name: whoever loads it says which export it
/// takes, so the test file's own scan still sees each use.
fn passes_on_as_is(kind: &LoadKind) -> bool {
    match kind {
        LoadKind::ReExportAll => true,
        LoadKind::ReExport(names) => names
            .iter()
            .all(|(local, exported)| local == exported && local != "default"),
        LoadKind::Import => false,
    }
}
