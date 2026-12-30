//! Workspace package-name resolution for the TypeScript preview adapter (#4554).
//!
//! In a pnpm/npm/yarn/bun monorepo one package's tests import another
//! package by name (`import { toArray } from '@vitest/utils/helpers'`). The
//! package manager links the name to the package directory and the target's
//! `package.json` picks the file. This resolver reproduces that for packages
//! that live inside the analyzed workspace, and only when the manifest names
//! a workspace source file unambiguously:
//!
//! - the package is found by its `name` among the `package.json` files that
//!   own indexed workspace sources; a name two manifests share resolves
//!   nothing;
//! - with an `exports` field, the subpath must match an exact key or a
//!   single-`*` pattern key (`"./*"`); every string target under any
//!   condition is a candidate, and without `exports` the root subpath reads
//!   `source`/`module`/`main`/`types` and a deep subpath probes the file below
//!   the package directory;
//! - a candidate counts only when it is an indexed workspace source file
//!   (build output such as `dist/` is not indexed, `.d.ts` is excluded), and
//!   the distinct counted candidates must be exactly one;
//! - when every candidate is build output, each is mirrored into `src/`
//!   (`./esm/middleware.mjs` or `./middleware.js` → `src/middleware`), the
//!   layout the package's own test runner aliases to (`resolve.alias`,
//!   `moduleNameMapper`); the mirrored sources must again be exactly one;
//! - when no such source exists and every target is a bundle named after the
//!   package (`@xstate/react` → `dist/xstate-react.cjs.js`, as Preconstruct and
//!   Rollup setups name it), the package's one `src/index` is the source, and
//!   `src/utils` for `./utils` → `dist/floating-ui.react.utils.mjs` (#22911).
//!   A bundle with any other name says nothing about its source.
//!
//! The package's own tests importing it by name (#4769, zustand) resolve the
//! same way: the root `package.json` is one of the manifests.
//!
//! Subpath imports (`import { clamp } from '#internal/math'`) resolve through
//! the `imports` field of the importer's NEAREST `package.json`, as Node and
//! `tsc` (`node16`/`nodenext`/`bundler`) do: an exact `#` key or the longest
//! single-`*` pattern key, every string target under any condition a
//! candidate, the same one-indexed-source rule and `src/` mirror as `exports`.
//! A target that is not `./`-relative (a package name) is not a workspace
//! file, so any such target fails the specifier closed. A `tsconfig` `paths`
//! key that claims the specifier keeps precedence (the caller checks that).
//!
//! Anything else fails closed, so the import keeps no relation, as before.

use super::bounded_read::read_config_capped;
use super::related_tests::package_root_for_file_path;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

const SOURCE_EXTENSIONS: [&str; 8] = [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"];

/// One workspace package's resolution-relevant manifest facts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WorkspacePackage {
    name: String,
    /// Package directory, workspace-relative (`.` for the root).
    dir: PathBuf,
    exports: Option<serde_json::Value>,
    /// `source`, `module`, `main`, `types` values, in that order.
    entry_fields: Vec<String>,
}

/// Published runtime entry whose contents are outside the workspace source index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BuildEntry {
    pub(crate) main: String,
    pub(crate) source: Option<String>,
}

/// A package a manifest declares as a dependency.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Dependency {
    Name(String),
    /// `"ui": "file:../ui"`: the package at a path, whatever its name.
    Dir(PathBuf),
}

impl Dependency {
    /// The package a version text names itself, installed under another name:
    /// `workspace:@acme/ui@*`, `npm:@acme/ui@1`, `file:../ui`, `link:../ui`.
    fn renamed(version: &str) -> Option<Self> {
        if let Some(path) = ["file:", "link:", "portal:"]
            .iter()
            .find_map(|protocol| version.strip_prefix(protocol))
        {
            return Some(Self::Dir(PathBuf::from(path)));
        }
        let target = version
            .strip_prefix("workspace:")
            .or_else(|| version.strip_prefix("npm:"))
            .unwrap_or(version);
        if target.starts_with("./") || target.starts_with("../") {
            return Some(Self::Dir(PathBuf::from(target)));
        }
        if target == version {
            return None;
        }
        // The `@` that starts a scope is not the one before a version.
        let name = match target.rfind('@') {
            Some(at) if at > 0 => &target[..at],
            _ => target,
        };
        Some(Self::Name(name.to_string()))
    }
}

/// Workspace packages by `name`; `None` marks a name two manifests share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkspacePackages {
    by_name: BTreeMap<String, Option<WorkspacePackage>>,
    /// The packages each named package declares as a dependency of any kind.
    depends_on: BTreeMap<String, BTreeSet<Dependency>>,
    /// An unread root build entry, and its source only when it is unambiguous.
    build_entries: BTreeMap<PathBuf, BuildEntry>,
    /// Normalized workspace-relative paths of the indexed source files.
    sources: BTreeSet<String>,
    /// Each package directory's `package.json` `imports` object, for `#`
    /// subpath imports (no `name` needed).
    imports_by_dir: BTreeMap<PathBuf, serde_json::Map<String, serde_json::Value>>,
}

impl WorkspacePackages {
    /// Reads the `package.json` that owns each indexed workspace source.
    pub(crate) fn discover(root: &Path, workspace_files: &[PathBuf]) -> Self {
        let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
        for file in workspace_files {
            if let Some(dir) = package_root_for_file_path(file, root) {
                dirs.insert(dir);
            }
        }
        let mut packages = Self {
            sources: workspace_files.iter().map(|file| normalize(file)).collect(),
            ..Self::default()
        };
        for dir in dirs {
            let Ok(text) = read_config_capped(root, &root.join(&dir).join("package.json")) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            if let Some(main) = manifest.get("main").and_then(serde_json::Value::as_str)
                && let Some(stem) = build_entry_stem(main)
                && (!packages.sources.contains(&normalize(&dir.join(main)))
                    // An emitted main the repository ignores and does not
                    // track is build output, not a source (#17559).
                    || super::ignored_emit::is_ignored_emitted_file(
                        root,
                        &normalize(&dir.join(main)),
                    ))
            {
                let source = packages.own_build_source(root, &dir, &manifest, stem);
                packages.build_entries.insert(
                    dir.clone(),
                    BuildEntry {
                        main: main.to_owned(),
                        source,
                    },
                );
            }
            if let Some(imports) = manifest
                .get("imports")
                .and_then(serde_json::Value::as_object)
            {
                packages.imports_by_dir.insert(dir.clone(), imports.clone());
            }
            let Some(name) = manifest.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let declared = [
                "dependencies",
                "devDependencies",
                "optionalDependencies",
                "peerDependencies",
            ]
            .iter()
            .filter_map(|field| manifest.get(*field).and_then(serde_json::Value::as_object))
            .flatten()
            .collect::<Vec<_>>();
            let depends_on = packages.depends_on.entry(name.to_string()).or_default();
            for (installed_as, version) in declared {
                depends_on.insert(Dependency::Name(installed_as.clone()));
                depends_on.extend(
                    version
                        .as_str()
                        .and_then(Dependency::renamed)
                        .map(|renamed| match renamed {
                            Dependency::Dir(path) => Dependency::Dir(dir.join(path)),
                            name => name,
                        }),
                );
            }
            let entry_fields = ["source", "module", "main", "types"]
                .iter()
                .filter_map(|field| manifest.get(*field).and_then(serde_json::Value::as_str))
                .map(str::to_string)
                .collect();
            let package = WorkspacePackage {
                name: name.to_string(),
                dir,
                exports: manifest.get("exports").cloned(),
                entry_fields,
            };
            packages
                .by_name
                .entry(name.to_string())
                .and_modify(|existing| *existing = None)
                .or_insert(Some(package));
        }
        packages.require_tracked_build_sources(root);
        packages
    }

    fn require_tracked_build_sources(&mut self, root: &Path) {
        let mut wanted = BTreeSet::new();
        for (dir, entry) in &self.build_entries {
            if let Some(source) = &entry.source {
                wanted.insert(source.clone());
                wanted.insert(normalize(&dir.join("package.json")));
                wanted.extend(competing_package_modules(dir).map(|path| normalize(&path)));
            }
        }
        if !wanted.is_empty() {
            let tracked = crate::analysis::committed_source::tracked_files_matching(root, |file| {
                wanted.contains(file)
            });
            for (dir, entry) in &mut self.build_entries {
                if let Some(source) = &entry.source
                    && !tracked.as_ref().is_some_and(|files| {
                        files.contains(&normalize(&dir.join("package.json")))
                            && files.contains(source)
                            && !competing_package_modules(dir).any(|path| {
                                files.contains(&normalize(&path))
                                    || !matches!(std::fs::symlink_metadata(root.join(path)),
                                        Err(error) if error.kind() == std::io::ErrorKind::NotFound)
                            })
                    })
                {
                    entry.source = None;
                }
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_name.is_empty() && self.build_entries.is_empty() && self.imports_by_dir.is_empty()
    }

    pub(crate) fn build_source_in(&self, package: &Path) -> Option<&str> {
        self.build_entries.get(package)?.source.as_deref()
    }

    /// Resolve a relative directory import only for the package that owns the importer.
    pub(crate) fn own_build_entry(
        &self,
        root: &Path,
        importer: &Path,
        module: &str,
    ) -> Option<&BuildEntry> {
        let dir = Path::new(if module.is_empty() { "." } else { module });
        let entry = self.build_entries.get(dir)?;
        (package_root_for_file_path(importer, root).as_deref() == Some(dir)).then_some(entry)
    }

    fn own_build_source(
        &self,
        root: &Path,
        dir: &Path,
        manifest: &serde_json::Value,
        stem: &str,
    ) -> Option<String> {
        // A bundler can choose a different entry. Only one output stem across
        // main, module and all root export conditions can support this redirect.
        if let Some(module) = manifest.get("module")
            && build_entry_stem(module.as_str()?) != Some(stem)
        {
            return None;
        }
        if let Some(exports) = manifest.get("exports") {
            let targets = export_targets(exports, ".")?;
            let mut runtime = targets.iter().filter(|target| {
                !super::discovery::is_typescript_declaration_file(Path::new(target))
            });
            if build_entry_stem(runtime.next()?) != Some(stem)
                || runtime.any(|target| build_entry_stem(target) != Some(stem))
            {
                return None;
            }
        }
        let mirror = src_mirror(manifest.get("main")?.as_str()?)?;
        let declared = manifest.get("source");
        let target = match declared {
            Some(value) => value.as_str()?,
            None => &mirror,
        };
        let source = self.source_file_for(dir, target)?;
        // A filename supplied with its extension must match as written.
        // An absent src/entry.ts cannot designate src/entry.ts.ts.
        if declared.is_some()
            && Path::new(target).extension().is_some()
            && source != normalize(&dir.join(target))
        {
            return None;
        }
        let path = Path::new(&source);
        if super::discovery::is_test_file(path)
            || package_root_for_file_path(path, root).as_deref() != Some(dir)
            || crate::analysis::committed_source::snapshot_inputs_differ_in(
                root,
                Path::new(&normalize(dir)),
            )
        {
            return None;
        }
        // Module identity drops extensions. Two indexed sources with the same
        // stem would both get the relation even for a fully specified source.
        let stem = normalize(&path.with_extension(""));
        let siblings = SOURCE_EXTENSIONS
            .iter()
            .filter(|ext| self.sources.contains(&format!("{stem}{ext}")))
            .count();
        (siblings == 1).then_some(source)
    }

    /// Resolves a bare specifier to one workspace-relative source file.
    pub(crate) fn resolve(&self, specifier: &str) -> Option<PathBuf> {
        if specifier.starts_with('.') || specifier.starts_with('/') {
            return None;
        }
        let (package, subpath) = self.package_for(specifier)?;
        let candidates = match &package.exports {
            Some(exports) => export_targets(exports, &subpath)?,
            None if subpath == "." => package.entry_fields.clone(),
            None => vec![subpath.clone()],
        };
        let entry = subpath.trim_start_matches("./");
        let entry = (entry != ".").then_some(entry);
        let bundled = candidates.iter().all(|target| {
            self.source_file_for(&package.dir, target).is_none()
                && src_mirror(target)
                    .is_none_or(|mirror| self.source_file_for(&package.dir, &mirror).is_none())
        }) && are_bundles_of(&package.name, entry, &candidates);
        if bundled {
            return self
                .source_file_for(&package.dir, &format!("src/{}", entry.unwrap_or("index")))
                .map(PathBuf::from);
        }
        self.unique_source(&package.dir, candidates)
    }

    /// Resolves a `#` subpath import through the `imports` field of the
    /// `package.json` nearest to `importer` (workspace-relative or absolute
    /// under `root`) to one workspace-relative source file. Node stops at
    /// the nearest manifest, so a nearer `package.json` without `imports`
    /// resolves nothing rather than consulting an outer one.
    pub(crate) fn resolve_subpath_import(
        &self,
        root: &Path,
        importer: &Path,
        specifier: &str,
    ) -> Option<PathBuf> {
        if !specifier.starts_with('#') {
            return None;
        }
        let dir = package_root_for_file_path(importer, root)?;
        let imports = self.imports_by_dir.get(&dir)?;
        if has_null_leaf(matched_entry(imports, specifier)?.0) {
            return None;
        }
        let candidates = pattern_targets(imports, specifier)?;
        // A bare target is another package, never a file of this one; with
        // several conditions the loaded one is unknown, so fail closed.
        if candidates.is_empty() || !candidates.iter().all(|target| target.starts_with("./")) {
            return None;
        }
        // `tsc` reads a `.js`/`.jsx`/`.mjs`/`.cjs` target's TypeScript source
        // beside it (`./src/x.js` -> `./src/x.ts`); both present stays
        // ambiguous and fails closed.
        let candidates = candidates
            .into_iter()
            .flat_map(|target| {
                let substituted = [
                    (".js", ".ts"),
                    (".js", ".tsx"),
                    (".jsx", ".tsx"),
                    (".mjs", ".mts"),
                    (".cjs", ".cts"),
                ]
                .iter()
                .filter_map(|(js, ts)| target.strip_suffix(js).map(|stem| format!("{stem}{ts}")))
                .collect::<Vec<_>>();
                std::iter::once(target).chain(substituted)
            })
            .collect();
        self.unique_source(&dir, candidates)
    }

    /// The one indexed source the candidates name below `dir`, else the one
    /// their `src/` mirrors name when every candidate is build output.
    fn unique_source(&self, dir: &Path, candidates: Vec<String>) -> Option<PathBuf> {
        let unique = |targets: &mut dyn Iterator<Item = String>| {
            let found: BTreeSet<String> = targets
                .filter_map(|target| self.source_file_for(dir, &target))
                .collect();
            let mut found = found.into_iter();
            match (found.next(), found.next()) {
                (Some(only), None) => Some(PathBuf::from(only)),
                _ => None,
            }
        };
        let any_source = candidates
            .iter()
            .any(|target| self.source_file_for(dir, target).is_some());
        if any_source {
            return unique(&mut candidates.into_iter());
        }
        unique(&mut candidates.iter().filter_map(|target| src_mirror(target)))
    }

    /// The directory of the workspace package `specifier` names, when it
    /// names exactly one (for unresolved-import advice).
    pub(crate) fn package_dir_for(&self, specifier: &str) -> Option<&Path> {
        self.package_for(specifier)
            .map(|(package, _)| package.dir.as_path())
    }

    /// Whether an import of `specifier` may load `file`: the package it names
    /// holds the file, or depends on the package that does, directly or
    /// through other workspace packages. What the manifests leave open (a name
    /// two packages share, a file or a dependency path below no named package)
    /// counts as yes.
    pub(crate) fn may_load(&self, root: &Path, specifier: &str, file: &Path) -> bool {
        let Some((package, _)) = self.package_for(specifier) else {
            return true;
        };
        let Some(holder) = package_root_for_file_path(file, root) else {
            return true;
        };
        let named = |package: &Option<WorkspacePackage>| {
            package
                .as_ref()
                .is_some_and(|package| package.dir == holder)
        };
        if package.dir == holder || !self.by_name.values().any(named) {
            return true;
        }
        let mut waiting: Vec<&str> = self
            .by_name
            .iter()
            .filter(|(_, other)| other.as_ref() == Some(package))
            .map(|(name, _)| name.as_str())
            .collect();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        while let Some(name) = waiting.pop() {
            if !seen.insert(name) {
                continue;
            }
            let Some(package) = self.by_name.get(name) else {
                continue;
            };
            if package.as_ref().is_none_or(|package| package.dir == holder) {
                return true;
            }
            if let Some(declared) = self.depends_on.get(name) {
                for dependency in declared {
                    match dependency {
                        Dependency::Name(name) => waiting.push(name),
                        Dependency::Dir(dir) => {
                            let dir = super::tsconfig::normalize_lexically(dir);
                            let at_dir = self.by_name.iter().find(|(_, package)| {
                                package
                                    .as_ref()
                                    .is_some_and(|package| Some(&package.dir) == dir.as_ref())
                            });
                            let Some((name, _)) = at_dir else {
                                return true;
                            };
                            waiting.push(name);
                        }
                    }
                }
            }
        }
        false
    }

    /// Whether `specifier` is, or lies below, any workspace package name,
    /// including a name several packages share (which resolves to none).
    pub(crate) fn names_package(&self, specifier: &str) -> bool {
        self.by_name.keys().any(|name| {
            specifier == name
                || specifier
                    .strip_prefix(name.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    /// The package whose name is the longest `/`-bounded prefix of
    /// `specifier`, with the remaining subpath in exports form (`.`, `./x`).
    fn package_for(&self, specifier: &str) -> Option<(&WorkspacePackage, String)> {
        let mut best: Option<(&str, &Option<WorkspacePackage>)> = None;
        for (name, package) in &self.by_name {
            let matches = specifier == name
                || specifier
                    .strip_prefix(name.as_str())
                    .is_some_and(|rest| rest.starts_with('/'));
            if matches && best.is_none_or(|(current, _)| name.len() > current.len()) {
                best = Some((name.as_str(), package));
            }
        }
        let (name, package) = best?;
        let rest = specifier.get(name.len()..)?;
        let subpath = if rest.is_empty() {
            ".".to_string()
        } else {
            format!(".{rest}")
        };
        Some((package.as_ref()?, subpath))
    }

    /// The indexed source file `target` names below `dir`, if any: the path
    /// itself, or the one file a source extension or `/index` suffix yields.
    fn source_file_for(&self, dir: &Path, target: &str) -> Option<String> {
        if target.ends_with(".d.ts") || target.ends_with(".d.mts") || target.ends_with(".d.cts") {
            return None;
        }
        let joined = dir.join(target.trim_start_matches("./"));
        if joined
            .components()
            .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
        {
            return None;
        }
        let base = normalize(&joined);
        if self.sources.contains(&base) {
            return Some(base);
        }
        // Extensionless: `x.ts` and `x/index.ts` (or `x.ts` and `x.tsx`) both
        // present is a resolver-order question this does not model, so it
        // needs exactly one probe to hit.
        let mut hits = SOURCE_EXTENSIONS
            .iter()
            .flat_map(|ext| [format!("{base}{ext}"), format!("{base}/index{ext}")])
            .filter(|probe| self.sources.contains(probe));
        match (hits.next(), hits.next()) {
            (Some(only), None) => Some(only),
            _ => None,
        }
    }
}

/// Build-output directory names a mirrored target drops before `src/`.
const BUILD_DIRS: [&str; 8] = ["dist", "esm", "cjs", "lib", "build", "out", "es", "module"];

/// A runner may prefer a sibling file or fall back to the directory index.
/// Include TypeScript loader extensions as well as Node's JSON and native
/// alternatives. At the workspace root we can inspect only its index.
fn competing_package_modules(dir: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    let module = normalize(dir);
    SOURCE_EXTENSIONS
        .into_iter()
        .chain([".json", ".node"])
        .flat_map(move |extension| {
            let index = dir.join(format!("index{extension}"));
            let sibling =
                (!module.is_empty()).then(|| PathBuf::from(format!("{module}{extension}")));
            std::iter::once(index).chain(sibling)
        })
}

/// Only ordinary package-local build paths have a source counterpart.
fn build_entry_stem(target: &str) -> Option<&str> {
    let path = target.strip_prefix("./").unwrap_or(target);
    let (dir, _) = path.split_once('/')?;
    if !BUILD_DIRS.contains(&dir)
        || path.contains(['\\', ':'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    let (stem, ext) = path.rsplit_once('.')?;
    matches!(ext, "js" | "jsx" | "mjs" | "cjs").then_some(stem)
}

/// The `src/` counterpart of a JavaScript build-output target:
/// `./esm/middleware.mjs` → `src/middleware`, `./index.js` → `src/index`.
/// Declaration files and non-JavaScript targets have none.
fn src_mirror(target: &str) -> Option<String> {
    let path = target.trim_start_matches("./");
    let stem = [".mjs", ".cjs", ".js", ".jsx"]
        .iter()
        .find_map(|ext| path.strip_suffix(ext))?;
    let stem = match stem.split_once('/') {
        Some((first, rest)) if BUILD_DIRS.contains(&first) => rest,
        _ => stem,
    };
    // `dist/src/index.js`: the build kept the source folder (tRPC).
    let stem = stem.strip_prefix("src/").unwrap_or(stem);
    Some(format!("src/{stem}"))
}

/// Words a bundler adds to a bundle's name for its format or build mode.
const BUNDLE_KINDS: [&str; 16] = [
    "browser",
    "bundler",
    "cjs",
    "dev",
    "development",
    "es",
    "esm",
    "global",
    "iife",
    "legacy",
    "min",
    "mjs",
    "module",
    "prod",
    "production",
    "umd",
];

/// Whether every runtime target is a bundle named after the package, scope
/// included or not, and then the subpath `entry`: `dist/xstate-react.cjs.js`,
/// `dist/floating-ui.react.utils.mjs`.
fn are_bundles_of(package: &str, entry: Option<&str>, targets: &[String]) -> bool {
    let words = |text: &str| -> Vec<String> {
        text.split(['@', '/', '-', '.', '_'])
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    };
    let named = |package: &str| [words(package), words(entry.unwrap_or_default())].concat();
    let full = named(package);
    let short = named(package.rsplit('/').next().unwrap_or(package));
    let mut runtime = targets
        .iter()
        .filter(|target| !super::discovery::is_typescript_declaration_file(Path::new(target)))
        .peekable();
    runtime.peek().is_some()
        && runtime.all(|target| {
            let Some((dirs, file)) =
                build_entry_stem(target).and_then(|stem| stem.rsplit_once('/'))
            else {
                return false;
            };
            let file = words(file);
            dirs.split('/').all(|dir| BUILD_DIRS.contains(&dir))
                && [&full, &short].into_iter().any(|name| {
                    file.strip_prefix(name.as_slice()).is_some_and(|rest| {
                        rest.iter()
                            .all(|word| BUNDLE_KINDS.contains(&word.as_str()))
                    })
                })
        })
}

/// Every string target an `exports` value gives `subpath`, across all
/// conditions. `None` when `exports` does not export the subpath.
fn export_targets(exports: &serde_json::Value, subpath: &str) -> Option<Vec<String>> {
    let object = match exports {
        serde_json::Value::Object(object) => object,
        // `"exports": "./src/index.ts"` or an array exports only the root.
        other => return (subpath == ".").then(|| string_leaves(other)),
    };
    let has_subpath_keys = object.keys().any(|key| key.starts_with('.'));
    if !has_subpath_keys {
        // A conditions object for the root entry.
        return (subpath == ".").then(|| string_leaves(exports));
    }
    pattern_targets(object, subpath)
}

/// Every string target the `exports`/`imports` key matching `subpath` gives,
/// the capture substituted into every `*` of each target, as Node does.
/// `None` when no key matches.
fn pattern_targets(
    object: &serde_json::Map<String, serde_json::Value>,
    subpath: &str,
) -> Option<Vec<String>> {
    let (value, captured) = matched_entry(object, subpath)?;
    Some(
        string_leaves(value)
            .into_iter()
            .map(|target| match &captured {
                Some(captured) => target.replace('*', captured),
                None => target,
            })
            .collect(),
    )
}

/// The `exports`/`imports` value whose key matches `subpath`, with the `*`
/// capture for a pattern key: an exact key, else the single-`*` key Node's
/// `patternKeyCompare` ranks first (longest prefix, then longest key). A
/// pattern needs a non-empty capture, as Node's length check requires.
fn matched_entry<'a>(
    object: &'a serde_json::Map<String, serde_json::Value>,
    subpath: &str,
) -> Option<(&'a serde_json::Value, Option<String>)> {
    if let Some(value) = object.get(subpath) {
        return Some((value, None));
    }
    let mut best: Option<(usize, usize, String, &serde_json::Value)> = None;
    for (key, value) in object {
        let Some((prefix, suffix)) = key.split_once('*') else {
            continue;
        };
        if suffix.contains('*') || subpath.len() < key.len() {
            continue;
        }
        let Some(captured) = subpath
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(suffix))
        else {
            continue;
        };
        let rank = (prefix.len(), key.len());
        if best
            .as_ref()
            .is_none_or(|(best_prefix, best_key, _, _)| rank > (*best_prefix, *best_key))
        {
            best = Some((rank.0, rank.1, captured.to_string(), value));
        }
    }
    best.map(|(_, _, captured, value)| (value, Some(captured)))
}

/// Whether a `null` sits anywhere in a matched value: Node stops at the
/// first condition that applies, so a `null` under any condition may be
/// the one that does, and the import is then not resolvable.
fn has_null_leaf(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => true,
        serde_json::Value::Array(items) => items.iter().any(has_null_leaf),
        serde_json::Value::Object(conditions) => conditions.values().any(has_null_leaf),
        _ => false,
    }
}

fn string_leaves(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(target) => vec![target.clone()],
        serde_json::Value::Array(items) => items.iter().flat_map(string_leaves).collect(),
        serde_json::Value::Object(conditions) => {
            conditions.values().flat_map(string_leaves).collect()
        }
        _ => Vec::new(),
    }
}

fn normalize(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests;
