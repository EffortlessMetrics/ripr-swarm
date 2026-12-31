//! Which source file a relative import of build output came from (#21707).
//!
//! Tests of a compiled package often import what the build wrote
//! (`../dist/core`, `../dist/esm/node/index.js`). The build tree is not part
//! of the workspace walk, so unless the import is tied to its source every
//! change reads `no_static_path`. Three layouts are tied, each from the
//! project's own configuration:
//!
//! - `tsc` with an explicit `rootDir` ([`TsOutDirMap`], #4551);
//! - `tsc` without one. The `rootDir` it uses then depends on the TypeScript
//!   version and on every input, imported ones included. None of that is
//!   guessed: whichever directory it is, it contains every input, so it is the
//!   common directory of the files `include` surely selects or one of that
//!   directory's ancestors. The import is tied only when exactly one of those
//!   directories holds a source for it;
//! - `tshy`, which always builds `src/` into `dist/esm`, `dist/commonjs` and
//!   one more directory per configured dialect.
//!
//! Anything else is [`BuildOutput::Unmapped`] with the cause, never a guess.

use super::bounded_read::read_config_capped;
use super::paths::{is_relative_specifier, normalized_path, relative_import_base};
use super::related_tests::{package_root_for_file_path, strip_typescript_module_extension};
use super::tests_extract::byte_preserving_code_mask;
use super::tsconfig::{TsOutDirMap, normalize_config_dir, strip_jsonc};
use super::types::TypeScriptImport;
use crate::analysis::committed_source::{
    entry_kind_at, exists_at, is_dir_at, is_file_at, read_dir_at,
};
use crate::analysis::path_glob::path_glob_matches;
use scripts::{BuildScripts, Scripts, steps};
use std::path::Path;
use std::sync::OnceLock;

mod scripts;

/// Entries listed while looking for the files `include` selects. Stopping
/// early only leaves more candidate directories, never a wrong one.
const MAX_LISTED_ENTRIES: usize = 20_000;

/// Directory names read as build output when no configuration names one.
const BUILD_DIRS: [&str; 4] = ["dist", "build", "out", "lib"];

/// What a relative import's workspace-relative join says about build output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum BuildOutput {
    /// The join is not under a directory the build writes.
    #[default]
    Elsewhere,
    /// The one source module (workspace-relative, extension stripped).
    Source(String),
    /// Build output whose source is not established.
    Unmapped(UnmappedCause),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum UnmappedCause {
    /// No configuration read here says what the build directory is made from.
    NoLayout { directory: String },
    /// `outDir` without `rootDir`, and the inputs or what a base config adds
    /// are not established.
    InputsUnknown,
    /// The config sets an option under which `tsc` writes no such file.
    NoJavaScript { option: &'static str },
    /// No package script runs `tsc`, so nothing shows what wrote the output.
    NotBuilt,
    /// The only fitting source is JavaScript, and whether the config compiles
    /// JavaScript is not established.
    MaybeJavaScript { source: String },
    /// A package script runs a command that can write there and is not `tsc`
    /// on this config.
    OtherBuild { script: String, tool: String },
    /// Several source files could have been emitted there.
    Ambiguous { sources: Vec<String> },
    /// The layout is known and no source file is where it points.
    NoSource,
    /// Files that differ only in extension, which ripr reads as one module.
    SharedName { sources: Vec<String> },
    /// tshy replaces the plain source with a per-dialect file.
    DialectOverride { source: String },
    /// A directory below `dist/esm` or `dist/commonjs` that is neither a
    /// configured tshy dialect nor a directory of `src/`.
    UnlistedDialect { directory: String },
    /// The loading file puts the path together from string pieces.
    Computed { file: String },
}

impl UnmappedCause {
    /// Why the import was not tied to a source file, and what to do about it.
    pub(super) fn parts(&self) -> (String, &'static str) {
        const SET_ROOT_DIR: &str =
            "set `compilerOptions.rootDir` in tsconfig.json, or import the source file";
        const IMPORT_SOURCE: &str = "import the source file in the test";
        match self {
            Self::NoLayout { directory } => (
                format!(
                    "the project's own tsconfig.json does not set `outDir` to a directory holding `{directory}/` (ripr does not take one from a base config), and its package.json has no `tshy` build"
                ),
                "set `compilerOptions.outDir` and `rootDir` in the project's own tsconfig.json if `tsc` writes that directory, or import the source file",
            ),
            Self::InputsUnknown => (
                "ripr could not settle which `rootDir` `tsc` uses with the project's tsconfig.json"
                    .to_string(),
                SET_ROOT_DIR,
            ),
            Self::NoJavaScript { option } => (
                format!(
                    "the project's tsconfig.json sets `{option}`, so `tsc` does not write that file from one source file"
                ),
                IMPORT_SOURCE,
            ),
            Self::NotBuilt => (
                "no script in the project's package.json runs `tsc` on its tsconfig.json, so nothing shows what wrote that file".to_string(),
                "add a `build` script that runs `tsc`, or import the source file",
            ),
            Self::MaybeJavaScript { source } => (
                format!(
                    "it may be a copy of `{source}`, but ripr could not tell whether `tsc` compiles JavaScript here"
                ),
                "set `compilerOptions.allowJs` in the project's own tsconfig.json, or import the source file",
            ),
            Self::OtherBuild { script, tool } => (
                format!(
                    "package.json's `{script}` script runs `{tool}`, which may have written that file and which ripr does not trace to a source file"
                ),
                IMPORT_SOURCE,
            ),
            Self::Ambiguous { sources } => (
                format!("it could have been built from {}", quoted(sources, " or ")),
                SET_ROOT_DIR,
            ),
            Self::SharedName { sources } => (
                format!(
                    "{} differ only in extension, which ripr reads as one module",
                    quoted(sources, " and ")
                ),
                "give those files different names",
            ),
            Self::NoSource => (
                "no source file is where the build layout points".to_string(),
                IMPORT_SOURCE,
            ),
            Self::UnlistedDialect { directory } => (
                format!("`{directory}` is not a dialect that package.json's `tshy` config lists"),
                "list the dialect in `tshy.esmDialects` or `tshy.commonjsDialects` if the build writes it, or import the source file",
            ),
            Self::Computed { file } => (
                format!("`{file}` builds the path from string pieces, which ripr does not follow"),
                "load the built file there by its path in one plain string",
            ),
            Self::DialectOverride { source } => (
                format!("tshy builds that file from `{source}` for this dialect"),
                IMPORT_SOURCE,
            ),
        }
    }
}

fn quoted(sources: &[String], joiner: &str) -> String {
    let names: Vec<String> = sources.iter().map(|name| format!("`{name}`")).collect();
    names.join(joiner)
}

/// Layout read from one tsconfig project file.
#[derive(Debug, Default)]
struct TsProjectLayout {
    explicit: Option<TsOutDirMap>,
    inferred: Option<InferredOutDir>,
    no_javascript: Option<&'static str>,
}

/// One project directory's build layouts, read once per analysis run.
#[derive(Debug, Default)]
pub(super) struct BuildOutputLayouts {
    tshy: Option<TshyLayout>,
    by_project: std::collections::BTreeMap<String, TsProjectLayout>,
    scripts: BuildScripts,
}

/// `outDir` with no usable `rootDir`.
#[derive(Debug)]
struct InferredOutDir {
    out_dir: String,
    /// Every directory `rootDir` can be, relative to the workspace, deepest
    /// first. An input can import a file above the project, which moves
    /// `rootDir` there. Read on the first import that needs it, because that
    /// walks the project's files.
    roots: OnceLock<Result<Vec<String>, UnmappedCause>>,
    config: serde_json::Value,
    /// Which tsconfig file `config` came from, relative to the workspace.
    config_path: String,
    /// Whether the compiler takes JavaScript sources too, when that is known.
    javascript: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TshyLayout {
    esm: Vec<String>,
    commonjs: Vec<String>,
}

impl BuildOutputLayouts {
    /// The layouts of the project in the workspace-relative `directory`.
    pub(super) fn load(workspace: &Path, directory: &str) -> Self {
        let json = |name: &str| read_json(workspace, &join(directory, name));
        let package = json("package.json");
        let scripts_map = package
            .as_ref()
            .and_then(|package| package.get("scripts")?.as_object());
        let scripts = scripts_map.map_or_else(BuildScripts::default, |scripts| {
            BuildScripts::read(workspace, directory, scripts)
        });
        let mut by_project = std::collections::BTreeMap::new();
        if !scripts.layout_refused() {
            for project in scripts.layout_projects() {
                if let Some(layout) =
                    load_ts_project_layout(workspace, directory, &project, scripts_map)
                {
                    let _ = by_project.insert(project, layout);
                }
            }
        }
        Self {
            tshy: package.as_ref().and_then(TshyLayout::read),
            by_project,
            scripts,
        }
    }

    fn layout_for(
        &self,
        workspace: &Path,
        directory: &str,
        joined: &str,
    ) -> Option<(&TsProjectLayout, String)> {
        let project = self
            .scripts
            .resolved_layout_project(workspace, directory, joined)?;
        let layout = self.by_project.get(&project)?;
        Some((layout, project))
    }

    /// Read `joined`, an import target relative to the project in the
    /// workspace-relative `directory`. The caller checks that nothing the
    /// repository keeps exists there.
    pub(super) fn locate(&self, workspace: &Path, directory: &str, joined: &str) -> BuildOutput {
        let root = workspace.join(directory);
        let refused = BuildOutput::Unmapped;
        if self.scripts.layout_refused()
            && joined
                .split('/')
                .next()
                .is_some_and(|first| BUILD_DIRS.contains(&first))
        {
            return refused(
                self.scripts
                    .writer_refusal(workspace, directory, joined)
                    .unwrap_or(UnmappedCause::OtherBuild {
                        script: "build".to_string(),
                        tool: "tsc with unreadable project configuration".to_string(),
                    }),
            );
        }
        // tshy overrides the project's own `outDir` and `rootDir`.
        if let Some(tshy) = &self.tshy
            && let Some(rest) = joined.strip_prefix("dist/")
            && tshy.builds(rest)
        {
            return match self.scripts.refusal(workspace, directory, joined, true) {
                Some(cause) => refused(cause),
                None => in_project(directory, tshy.locate(&root, rest)),
            };
        }
        if let Some((layout, ref project)) = self.layout_for(workspace, directory, joined) {
            if let Some(map) = &layout.explicit
                && let Some(rest) = map
                    .relative(joined)
                    .or_else(|| index_of(map.out_dir(), joined))
            {
                if let Some(option) = layout.no_javascript {
                    return refused(UnmappedCause::NoJavaScript { option });
                }
                // At the workspace root the stated layout was always taken at its
                // word for the default tsconfig; alternate project files stay strict.
                let root_default = directory.is_empty() && project.as_str() == "tsconfig.json";
                let mut cause = if root_default {
                    self.scripts
                        .writer_refusal_stated(workspace, directory, joined)
                } else {
                    self.scripts.writer_refusal(workspace, directory, joined)
                };
                if cause.is_none() {
                    cause = if root_default {
                        self.scripts.bundled(joined)
                    } else {
                        self.scripts.refusal(workspace, directory, joined, false)
                    };
                }
                if let Some(cause) = cause {
                    return refused(cause);
                }
                let roots = std::slice::from_ref(map.root_dir());
                return in_project(directory, only_source(&root, roots, rest, Some(false)));
            }
            if let Some(inferred) = &layout.inferred
                && let Some(rest) =
                    under(&inferred.out_dir, joined).or_else(|| index_of(&inferred.out_dir, joined))
            {
                if let Some(option) = layout.no_javascript {
                    return refused(UnmappedCause::NoJavaScript { option });
                }
                if let Some(cause) = self.scripts.refusal(workspace, directory, joined, false) {
                    return refused(cause);
                }
                return match inferred.roots(workspace, directory) {
                    Ok(roots) => unshared(
                        workspace,
                        only_source(workspace, roots, rest, inferred.javascript),
                    ),
                    Err(cause) => refused(cause.clone()),
                };
            }
        }
        if self.tshy.is_some() && (joined == "dist" || under("dist", joined).is_some()) {
            return refused(UnmappedCause::NoSource);
        }
        match joined.split('/').next() {
            Some(first) if BUILD_DIRS.contains(&first) => refused(
                self.scripts
                    .writer_refusal(workspace, directory, joined)
                    .unwrap_or_else(|| UnmappedCause::NoLayout {
                        directory: first.to_string(),
                    }),
            ),
            _ => self
                .scripts
                .naming(joined)
                .map_or(BuildOutput::Elsewhere, refused),
        }
    }
}

/// `../dist` loads `dist/index.js`.
fn index_of(out_dir: &str, joined: &str) -> Option<&'static str> {
    (joined == out_dir).then_some("index")
}

/// `located`, a module of the project in `directory`, relative to the
/// workspace.
fn in_project(directory: &str, located: BuildOutput) -> BuildOutput {
    match located {
        BuildOutput::Source(module) => BuildOutput::Source(join(directory, &module)),
        other => other,
    }
}

fn load_ts_project_layout(
    workspace: &Path,
    directory: &str,
    config_path: &str,
    scripts_map: Option<&Scripts>,
) -> Option<TsProjectLayout> {
    let config = read_json(workspace, &join(directory, config_path))?;
    let bases = LocalBases::read(workspace, directory, &config, config_path);
    let merged = finalize_merged_layout_config(merged_project_config(&config, &bases, config_path));
    let explicit = TsOutDirMap::from_config(&config).or_else(|| {
        if config_path != "tsconfig.json" {
            return TsOutDirMap::from_config(&merged);
        }
        let options = config
            .get("compilerOptions")
            .and_then(serde_json::Value::as_object);
        let inherit_layout = options.is_none_or(|options| {
            !options.contains_key("outDir") && !options.contains_key("rootDir")
        });
        inherit_layout
            .then(|| TsOutDirMap::from_config(&merged))
            .flatten()
    });
    let inferred = InferredOutDir::read(config.clone(), config_path.to_string()).or_else(|| {
        let inherits_out_dir = config
            .get("compilerOptions")
            .and_then(|options| options.get("outDir"))
            .is_none()
            && config.get("extends").is_some();
        inherits_out_dir.then(|| InferredOutDir::read(merged, config_path.to_string()))?
    });
    Some(TsProjectLayout {
        explicit,
        inferred,
        no_javascript: writes_no_javascript(&config, &bases, scripts_map, config_path),
    })
}

/// The option under which `tsc` writes no JavaScript file per source file,
/// unless a script turns it off (`tsc --noEmit false`).
fn writes_no_javascript(
    config: &serde_json::Value,
    bases: &LocalBases,
    scripts: Option<&Scripts>,
    project_path: &str,
) -> Option<&'static str> {
    let turned_off = |name: &str| {
        scripts
            .into_iter()
            .flat_map(Scripts::values)
            .filter_map(serde_json::Value::as_str)
            .flat_map(steps)
            .any(|step| {
                step.windows(2).any(|pair| {
                    pair[1] == "false"
                        && pair[0].starts_with('-')
                        && pair[0].trim_start_matches('-').eq_ignore_ascii_case(name)
                })
            })
    };
    let merged = merged_compiler_options(config, bases, project_path);
    let on = |name: &&str| {
        merged.get(*name) == Some(&serde_json::Value::Bool(true)) && !turned_off(name)
    };
    ["noEmit", "emitDeclarationOnly"]
        .into_iter()
        .find(on)
        .or_else(|| merged.get("outFile").is_some().then_some("outFile"))
}

impl InferredOutDir {
    fn read(config: serde_json::Value, config_path: String) -> Option<Self> {
        let options = config.get("compilerOptions")?;
        let on = |name: &str| options.get(name).and_then(serde_json::Value::as_bool);
        let out_dir = normalize_config_dir(options.get("outDir")?.as_str()?)?;
        if out_dir.is_empty() {
            return None;
        }
        // An option a base config may set is unknown unless it is set here.
        let javascript = match (on("allowJs"), on("checkJs")) {
            (Some(allowed), _) => Some(allowed),
            (None, Some(true)) => Some(true),
            (None, _) => config.get("extends").is_none().then_some(false),
        };
        Some(Self {
            out_dir,
            roots: OnceLock::new(),
            javascript,
            config,
            config_path,
        })
    }

    fn roots(&self, workspace: &Path, directory: &str) -> Result<&[String], &UnmappedCause> {
        self.roots
            .get_or_init(|| self.read_roots(workspace, directory))
            .as_deref()
    }

    fn read_roots(&self, workspace: &Path, directory: &str) -> Result<Vec<String>, UnmappedCause> {
        let options = &self.config["compilerOptions"];
        // Merged alternate-project configs drop `extends`; package `tsconfig.json` still uses bases.
        let bases = if self.config.get("extends").is_some() {
            LocalBases::read(workspace, directory, &self.config, &self.config_path)
        } else {
            LocalBases {
                found: Vec::new(),
                complete: true,
            }
        };
        // A `rootDir` read as explicit never gets here.
        if options.get("rootDir").is_some() || !bases.leave_layout_unset(options) {
            return Err(UnmappedCause::InputsUnknown);
        }
        if options.get("composite") == Some(&serde_json::Value::Bool(true)) {
            // `composite` puts `rootDir` where the config is.
            return Ok(vec![config_file_directory(directory, &self.config_path)]);
        }
        let config_home = config_file_directory(directory, &self.config_path);
        let common =
            sure_common_directory(workspace, &config_home, &self.config, &bases, &self.out_dir)
                .ok_or(UnmappedCause::InputsUnknown)?;
        Ok(with_ancestors(match common.as_str() {
            "" => config_home,
            common => join(&config_home, common),
        }))
    }
}

fn read_json(workspace: &Path, path: &str) -> Option<serde_json::Value> {
    let text = read_config_capped(workspace, &workspace.join(path)).ok()?;
    serde_json::from_str(&strip_jsonc(&text).ok()?).ok()
}

/// The strings listed under `name`, when it is set. `None` for anything else.
fn string_list(object: &serde_json::Value, name: &str) -> Option<Option<Vec<String>>> {
    let Some(value) = object.get(name) else {
        return Some(None);
    };
    let entries = value.as_array()?.iter();
    let strings = entries.map(|entry| entry.as_str().map(str::to_string));
    strings.collect::<Option<Vec<_>>>().map(Some)
}

fn join(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_string()
    } else {
        format!("{directory}/{name}")
    }
}

fn merge_compiler_options_layer(
    merged: &mut serde_json::Map<String, serde_json::Value>,
    options: Option<&serde_json::Value>,
    config_path: &str,
) {
    let Some(options) = options.and_then(serde_json::Value::as_object) else {
        return;
    };
    for (name, value) in options {
        let value = relocate_compiler_option(name, value, config_path);
        merged.insert(name.clone(), value);
    }
}

fn relocate_compiler_option(
    name: &str,
    value: &serde_json::Value,
    config_path: &str,
) -> serde_json::Value {
    if matches!(name, "outDir" | "rootDir")
        && let Some(raw) = value.as_str()
        && let Some(relocated) = relocate_dir_from_project(config_path, raw)
    {
        return serde_json::Value::String(relocated);
    }
    value.clone()
}

/// `compilerOptions` from local `extends` bases, then the project file.
fn merged_compiler_options(
    config: &serde_json::Value,
    bases: &LocalBases,
    project_path: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let mut merged = serde_json::Map::new();
    for layer in &bases.found {
        merge_compiler_options_layer(
            &mut merged,
            layer.config.get("compilerOptions"),
            &layer.config_path,
        );
    }
    merge_compiler_options_layer(&mut merged, config.get("compilerOptions"), project_path);
    merged
}

fn relocate_config_list(
    config: &serde_json::Value,
    name: &str,
    config_path: &str,
) -> Option<Option<Vec<String>>> {
    let items = string_list(config, name)??;
    let relocated = items
        .into_iter()
        .filter_map(|entry| relocate_config_path(config_path, &entry))
        .collect::<Vec<_>>();
    Some(Some(relocated))
}

fn relocate_config_path(config_path: &str, entry: &str) -> Option<String> {
    if entry.contains("${") {
        return None;
    }
    let home = config_path
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent);
    let entry = entry.replace('\\', "/");
    let combined = if home.is_empty() {
        entry
    } else {
        format!("{home}/{entry}")
    };
    canonicalize_relative_path(&combined)
}

/// Include/exclude/files as the project file and its readable local bases merge
/// them for layout, without package `extends`.
fn merged_list(
    config: &serde_json::Value,
    bases: &LocalBases,
    name: &str,
    project_path: &str,
) -> Option<Option<Vec<String>>> {
    if config.get(name).is_some() {
        return relocate_config_list(config, name, project_path);
    }
    if !bases.complete {
        return None;
    }
    let mut chosen = None;
    for layer in &bases.found {
        if layer.config.get(name).is_some() {
            chosen = relocate_config_list(&layer.config, name, &layer.config_path);
        }
    }
    chosen.or(Some(None))
}

/// Joins path segments relative to the workspace without escaping above it.
fn canonicalize_relative_path(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    if path.starts_with('/') || path.contains(':') {
        return None;
    }
    let mut stack: Vec<&str> = Vec::new();
    for part in path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
    {
        match part {
            ".." => {
                stack.pop()?;
            }
            part => stack.push(part),
        }
    }
    Some(stack.join("/"))
}

/// `outDir` / `rootDir` relative to the package root for a project file path.
pub(super) fn relocate_dir_from_project(project: &str, dir: &str) -> Option<String> {
    let home = project.rsplit_once('/').map_or("", |(home, _)| home);
    let combined = if home.is_empty() {
        dir.replace('\\', "/")
    } else {
        format!("{home}/{}", dir.replace('\\', "/"))
    };
    canonicalize_relative_path(&combined)
}

fn config_file_directory(package: &str, config_path: &str) -> String {
    let parent = config_path
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent);
    if package.is_empty() {
        parent.to_string()
    } else if parent.is_empty() {
        package.to_string()
    } else {
        join(package, parent)
    }
}

fn finalize_merged_layout_config(mut config: serde_json::Value) -> serde_json::Value {
    if let Some(object) = config.as_object_mut() {
        object.remove("extends");
        object.remove("references");
    }
    config
}

fn merged_project_config(
    config: &serde_json::Value,
    bases: &LocalBases,
    project_path: &str,
) -> serde_json::Value {
    let mut merged = config.clone();
    if let Some(options) = merged.get_mut("compilerOptions") {
        *options = serde_json::Value::Object(merged_compiler_options(config, bases, project_path));
    } else if let Some(object) = merged.as_object_mut() {
        object.insert(
            "compilerOptions".to_string(),
            serde_json::Value::Object(merged_compiler_options(config, bases, project_path)),
        );
    }
    for name in ["include", "exclude", "files"] {
        if let Some(Some(list)) = merged_list(config, bases, name, project_path)
            && let Some(object) = merged.as_object_mut()
        {
            object.insert(
                name.to_string(),
                serde_json::Value::Array(
                    list.into_iter()
                        .map(serde_json::Value::String)
                        .collect::<Vec<_>>(),
                ),
            );
        }
    }
    merged
}

/// Workspace-relative path of a `-p` / `-b` project argument.
pub(super) fn normalize_project_file(argument: &str) -> String {
    let argument = argument.strip_prefix("./").unwrap_or(argument);
    if argument.is_empty() || argument == "." {
        "tsconfig.json".to_string()
    } else if argument.ends_with(".json") {
        argument.to_string()
    } else {
        join(argument, "tsconfig.json")
    }
}

/// Merged `compilerOptions.outDir` for a project file, when readable.
pub(super) fn project_out_dir(
    workspace: &Path,
    directory: &str,
    project: &str,
) -> Option<Option<String>> {
    let config = read_json(workspace, &join(directory, project))?;
    let bases = LocalBases::read(workspace, directory, &config, project);
    if !bases.complete {
        return Some(None);
    }
    let merged = merged_compiler_options(&config, &bases, project);
    Some(
        merged
            .get("outDir")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
    )
}

/// Whether `extends` names a package config ripr cannot read for layout.
pub(super) fn project_layout_unreadable(workspace: &Path, directory: &str, project: &str) -> bool {
    let Some(config) = read_json(workspace, &join(directory, project)) else {
        return true;
    };
    let Some(extends) = config.get("extends") else {
        return false;
    };
    if extends
        .as_str()
        .is_some_and(|base| !is_file_reference(base))
        || extends.as_array().is_some_and(|bases| {
            bases
                .iter()
                .any(|base| base.as_str().is_some_and(|base| !is_file_reference(base)))
        })
    {
        return true;
    }
    !LocalBases::read(workspace, directory, &config, project).complete
}

/// Whether `tsc -b` would also build other projects listed in `references`.
pub(super) fn project_builds_references(workspace: &Path, directory: &str, project: &str) -> bool {
    let Some(config) = read_json(workspace, &join(directory, project)) else {
        return false;
    };
    config
        .get("references")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|references| !references.is_empty())
}

pub(super) fn project_emits_javascript(
    workspace: &Path,
    directory: &str,
    project: &str,
) -> Option<bool> {
    let config = read_json(workspace, &join(directory, project))?;
    let bases = LocalBases::read(workspace, directory, &config, project);
    let merged = merged_compiler_options(&config, &bases, project);
    let on = |name: &str| merged.get(name) == Some(&serde_json::Value::Bool(true));
    Some(!(on("noEmit") || on("emitDeclarationOnly")))
}

/// Merged `compilerOptions.rootDir` for a project file, when readable.
pub(super) fn project_root_dir(
    workspace: &Path,
    directory: &str,
    project: &str,
) -> Option<Option<String>> {
    let config = read_json(workspace, &join(directory, project))?;
    let bases = LocalBases::read(workspace, directory, &config, project);
    if !bases.complete {
        return Some(None);
    }
    let merged = merged_compiler_options(&config, &bases, project);
    Some(
        merged
            .get("rootDir")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
    )
}

/// `directory` and every directory above it, up to the workspace root.
fn with_ancestors(directory: String) -> Vec<String> {
    let mut roots = vec![directory];
    while let Some(last) = roots.last().filter(|last| !last.is_empty()) {
        let parent = last.rsplit_once('/').map_or("", |(parent, _)| parent);
        roots.push(parent.to_string());
    }
    roots
}

/// The common directory of the TypeScript files the config surely compiles.
/// A file is left out whenever that is in doubt: fewer files can only make the
/// directory deeper, and the true `rootDir` stays among its ancestors.
fn sure_common_directory(
    workspace: &Path,
    project: &str,
    config: &serde_json::Value,
    bases: &LocalBases,
    out_dir: &str,
) -> Option<String> {
    let options = &config["compilerOptions"];
    let root = workspace.join(project);
    let files = string_list(config, "files")?;
    // An `include` this config does not set can come from its base.
    let include = match (string_list(config, "include")?, &files) {
        (Some(include), _) => include,
        (None, Some(_)) if config.get("extends").is_none() => Vec::new(),
        (None, None) if config.get("extends").is_none() => vec!["**/*".to_string()],
        _ => return None,
    };
    let excluded = match string_list(config, "exclude")? {
        Some(exclude) => exclude,
        None if !bases.leave_unset("exclude") => return None,
        None => ["outDir", "declarationDir"]
            .iter()
            .filter_map(|name| options.get(*name)?.as_str().map(str::to_string))
            .collect(),
    };
    let mut common: Option<String> = None;
    let mut add = |file: &str| {
        let parent = file.rsplit_once('/').map_or("", |(parent, _)| parent);
        let next = match common.take() {
            Some(current) => shared_directory(&current, parent),
            None => parent.to_string(),
        };
        let at_root = next.is_empty();
        common = Some(next);
        at_root
    };
    // `files` entries are compiled whatever `exclude` says.
    for file in files.iter().flatten() {
        let file = normalize_config_dir(file)?;
        if is_typescript_source(&file) && is_file_at(&root.join(&file)) {
            add(&file);
        }
    }
    // Nearest directories first, and only where an `include` entry leads.
    let mut pending = std::collections::VecDeque::from([String::new()]);
    let mut listed = 0usize;
    'walk: while let Some(directory) = pending.pop_front() {
        let Ok(entries) = read_dir_at(&root.join(&directory)) else {
            continue;
        };
        let mut names: Vec<(String, bool)> = entries
            .flatten()
            .filter_map(|entry| {
                let kind = entry.file_type().ok()?;
                (kind.is_dir() || kind.is_file())
                    .then(|| Some((entry.file_name().into_string().ok()?, kind.is_dir())))?
            })
            .collect();
        names.sort();
        for (name, is_dir) in names {
            listed += 1;
            if listed > MAX_LISTED_ENTRIES {
                break 'walk;
            }
            // `tsc` wildcards skip these; a literal entry for one is rare
            // enough to leave out.
            if name.starts_with('.')
                || ["node_modules", "bower_components", "jspm_packages"].contains(&name.as_str())
            {
                continue;
            }
            let path = join(&directory, &name);
            if path == out_dir
                || excluded.iter().any(|pattern| {
                    glob_matches(&pattern.to_lowercase(), &path.to_lowercase()).unwrap_or(true)
                })
            {
                continue;
            }
            if is_dir {
                if include.iter().any(|entry| include_leads_to(entry, &path)) {
                    pending.push_back(path);
                }
            } else if is_typescript_source(&path)
                && include.iter().any(|entry| include_selects(entry, &path))
                && add(&path)
            {
                break 'walk;
            }
        }
    }
    common
}

/// Whether a tsconfig `include` entry surely selects the file `path`. `tsc`
/// reads an entry as a directory only when its last part has no `.`, `*` or
/// `?`, and one that ends in `**` selects nothing.
fn include_selects(entry: &str, path: &str) -> bool {
    let Some(entry) = normalize_config_dir(entry).filter(|entry| !entry.contains("${")) else {
        return false;
    };
    let last = entry.rsplit('/').next().unwrap_or_default();
    match last {
        "**" => false,
        _ if last.contains(['.', '*', '?']) => path_glob_matches(&entry, path),
        _ => path_glob_matches(&format!("{entry}/**/*"), path),
    }
}

/// Whether an `include` entry can select a file below `directory`.
fn include_leads_to(entry: &str, directory: &str) -> bool {
    let entry = normalize_config_dir(entry).unwrap_or_default();
    entry
        .split('/')
        .zip(directory.split('/'))
        .take_while(|(part, _)| !part.is_empty() && !part.contains(['*', '?']))
        .all(|(part, name)| part == name)
}

/// Whether a tsconfig `exclude` entry covers `path` or, without a wildcard, a
/// directory above it. `None` when the entry is not a plain relative one.
fn glob_matches(pattern: &str, path: &str) -> Option<bool> {
    let pattern = normalize_config_dir(pattern)?;
    if pattern.contains("${") {
        return None;
    }
    if !pattern.contains(['*', '?']) {
        return Some(pattern.is_empty() || path == pattern || under(&pattern, path).is_some());
    }
    Some(path_glob_matches(&pattern, path))
}

struct LocalLayer {
    config: serde_json::Value,
    /// Path of this config file relative to the package root.
    config_path: String,
}

/// The local files a config extends, weakest to strongest. A base inside a
/// package is not read: its paths name files of that package.
struct LocalBases {
    found: Vec<LocalLayer>,
    /// Every local base could be read.
    complete: bool,
}

impl LocalBases {
    fn read(
        workspace: &Path,
        directory: &str,
        config: &serde_json::Value,
        config_path: &str,
    ) -> Self {
        let mut bases = Self {
            found: Vec::new(),
            complete: true,
        };
        bases.add(workspace, directory, config, config_path, 0);
        bases
    }

    fn add(
        &mut self,
        workspace: &Path,
        package: &str,
        config: &serde_json::Value,
        config_path: &str,
        depth: usize,
    ) {
        let named: Vec<&serde_json::Value> = match config.get("extends") {
            None => return,
            Some(serde_json::Value::Array(bases)) => bases.iter().collect(),
            Some(base) => vec![base],
        };
        // A later `extends` entry overrides an earlier one; merge weakest first.
        for base in named {
            let Some(base) = base.as_str().filter(|_| depth < 8) else {
                self.complete = false;
                continue;
            };
            if !is_file_reference(base) {
                continue;
            }
            let extension = if base.ends_with(".json") { "" } else { ".json" };
            let importer = Path::new(package).join(config_path);
            let read = relative_import_base(&importer, &format!("{base}{extension}"))
                .map(|path| normalized_path(&path))
                .and_then(|path| Some((read_json(workspace, &path)?, path)));
            let Some((base, path)) = read else {
                self.complete = false;
                continue;
            };
            let relative = package_relative_config_path(package, &path);
            self.add(workspace, package, &base, &relative, depth + 1);
            self.found.push(LocalLayer {
                config: base,
                config_path: relative,
            });
        }
    }

    fn leave_unset(&self, name: &str) -> bool {
        self.complete
            && self
                .found
                .iter()
                .all(|layer| layer.config.get(name).is_none())
    }

    /// Whether no base sets an output option that `options` leaves open. One in
    /// a package is not known here, but `tsc` refuses a `rootDir` that does not
    /// contain every input, so it is a candidate anyway.
    fn leave_layout_unset(&self, options: &serde_json::Value) -> bool {
        let set = |layer: &LocalLayer, name: &str| {
            let value = &layer.config["compilerOptions"][name];
            !matches!(
                value,
                serde_json::Value::Null | serde_json::Value::Bool(false)
            )
        };
        let names = ["rootDir", "composite"].into_iter();
        let open: Vec<_> = names.filter(|name| options.get(name).is_none()).collect();
        self.complete
            && open
                .iter()
                .all(|name| !self.found.iter().any(|layer| set(layer, name)))
    }
}

fn package_relative_config_path(package: &str, workspace_path: &str) -> String {
    if package.is_empty() {
        workspace_path.to_string()
    } else if let Some(rest) = workspace_path.strip_prefix(&format!("{package}/")) {
        rest.to_string()
    } else {
        workspace_path.to_string()
    }
}

/// `./base.json`, `../base.json` or an absolute path, as opposed to a package.
fn is_file_reference(base: &str) -> bool {
    base.starts_with('.') || base.starts_with('/') || base.contains([':', '\\'])
}

fn shared_directory(left: &str, right: &str) -> String {
    let parts = left.split('/').zip(right.split('/'));
    let shared = parts.take_while(|(left, right)| left == right && !left.is_empty());
    shared.map(|(part, _)| part).collect::<Vec<_>>().join("/")
}

fn is_typescript_source(path: &str) -> bool {
    let mut extensions = [".ts", ".tsx", ".mts", ".cts"].iter();
    extensions.any(|extension| path.ends_with(extension))
        && !super::discovery::is_typescript_declaration_file(Path::new(path))
}

impl TshyLayout {
    fn read(package: &serde_json::Value) -> Option<Self> {
        let tshy = package.get("tshy").filter(|tshy| tshy.is_object())?;
        Some(Self {
            esm: string_list(tshy, "esmDialects")?.unwrap_or_default(),
            commonjs: string_list(tshy, "commonjsDialects")?.unwrap_or_default(),
        })
    }

    /// Whether `rest`, a path below `dist/`, is in a directory tshy writes.
    fn builds(&self, rest: &str) -> bool {
        let first = rest.split('/').next().unwrap_or(rest);
        let mut dialects = self.esm.iter().chain(&self.commonjs);
        matches!(first, "esm" | "commonjs") || dialects.any(|name| name == first)
    }

    /// `rest` is the import below `dist/`.
    fn locate(&self, root: &Path, rest: &str) -> BuildOutput {
        // `../dist/commonjs` loads its `index.js`.
        let (first, below) = rest.split_once('/').unwrap_or((rest, "index"));
        // The `src/` files one build writes, and the suffix its overrides
        // carry (`x-cjs.cts` replaces `x.ts` in the CommonJS build).
        let mut builds: Vec<(&str, &str)> = Vec::new();
        for (kind, suffix, dialects) in [
            ("esm", "esm", &self.esm),
            ("commonjs", "cjs", &self.commonjs),
        ] {
            if first == kind {
                builds.push((below, suffix));
                if let Some((dialect, deeper)) = below.split_once('/')
                    && dialects.iter().any(|name| name == dialect)
                {
                    builds.push((deeper, dialect));
                }
            } else if dialects.iter().any(|name| name == first) {
                // Before tshy 4.1 a dialect was built into `dist/<dialect>`.
                builds.push((below, first));
            }
        }
        let src = ["src".to_string()];
        let mut sources = std::collections::BTreeSet::new();
        for (path, suffix) in builds {
            match unshared(root, only_source(root, &src, path, Some(false))) {
                BuildOutput::Source(module) => {
                    if let Some(source) = ["ts", "tsx", "mts", "cts"]
                        .iter()
                        .map(|extension| format!("{module}-{suffix}.{extension}"))
                        .find(|source| exists_at(&root.join(source)))
                    {
                        return BuildOutput::Unmapped(UnmappedCause::DialectOverride { source });
                    }
                    sources.insert(module);
                }
                BuildOutput::Unmapped(
                    cause @ (UnmappedCause::Ambiguous { .. } | UnmappedCause::SharedName { .. }),
                ) => {
                    return BuildOutput::Unmapped(cause);
                }
                _ => {}
            }
        }
        let mut sources = sources.into_iter();
        match (sources.next(), sources.next()) {
            (Some(only), None) => BuildOutput::Source(only),
            (Some(one), Some(other)) => BuildOutput::Unmapped(UnmappedCause::Ambiguous {
                sources: vec![one, other],
            }),
            _ => BuildOutput::Unmapped(match rest.split('/').nth(1) {
                Some(directory)
                    if matches!(first, "esm" | "commonjs")
                        && below.contains('/')
                        && !self.builds(directory)
                        && !is_dir_at(&root.join("src").join(directory)) =>
                {
                    UnmappedCause::UnlistedDialect {
                        directory: format!("dist/{first}/{directory}"),
                    }
                }
                _ => UnmappedCause::NoSource,
            }),
        }
    }
}

/// `located`, unless its module name also stands for another file: a credited
/// module is known by its path without the extension, so a change to
/// `index.js` would be credited with the tests of `index.ts`.
fn unshared(root: &Path, located: BuildOutput) -> BuildOutput {
    let BuildOutput::Source(module) = &located else {
        return located;
    };
    let sources: Vec<String> = super::related_tests::DIRECTORY_MODULE_EXTENSIONS
        .iter()
        .map(|extension| format!("{module}.{extension}"))
        .filter(|file| is_file_at(&root.join(file)))
        .collect();
    if sources.len() > 1 {
        return BuildOutput::Unmapped(UnmappedCause::SharedName { sources });
    }
    located
}

/// `joined` below the directory `directory`, when it is.
fn under<'a>(directory: &str, joined: &'a str) -> Option<&'a str> {
    joined.strip_prefix(directory)?.strip_prefix('/')
}

/// The one source file the emitted path `rest` can come from when the root
/// directory is one of `roots`. An extensionless path names a file or a
/// directory's `index`, whichever the build wrote.
fn only_source(root: &Path, roots: &[String], rest: &str, javascript: Option<bool>) -> BuildOutput {
    let (stem, typescript, scripts): (&str, &[&str], &[&str]) =
        if let Some(stem) = rest.strip_suffix(".mjs") {
            (stem, &["mts"], &["mjs"])
        } else if let Some(stem) = rest.strip_suffix(".cjs") {
            (stem, &["cts"], &["cjs"])
        } else if let Some(stem) = rest.strip_suffix(".jsx") {
            (stem, &["tsx"], &["jsx"])
        } else if let Some(stem) = rest.strip_suffix(".js") {
            (stem, &["ts", "tsx"], &["js", "jsx"])
        } else if is_typescript_source(rest) {
            // The compiler never emits TypeScript sources.
            return BuildOutput::Unmapped(UnmappedCause::NoSource);
        } else {
            (rest, &["ts", "tsx"], &["js", "jsx"])
        };
    if stem.is_empty() || stem.ends_with('/') {
        return BuildOutput::Unmapped(UnmappedCause::NoSource);
    }
    let extensionless = stem.len() == rest.len();
    let mut found: Vec<(String, String, bool)> = Vec::new();
    for directory in roots {
        let base = join(directory, stem);
        let forms =
            std::iter::once(base.clone()).chain(extensionless.then(|| format!("{base}/index")));
        for module in forms {
            let candidates = typescript.iter().map(|extension| (extension, true)).chain(
                scripts
                    .iter()
                    .filter(|_| javascript != Some(false))
                    .map(|extension| (extension, false)),
            );
            for (extension, is_typescript) in candidates {
                let file = format!("{module}.{extension}");
                if entry_kind_at(&root.join(&file)).is_ok_and(|kind| kind.is_file()) {
                    found.push((module.clone(), file, is_typescript));
                }
            }
        }
    }
    match found.as_slice() {
        [] => BuildOutput::Unmapped(UnmappedCause::NoSource),
        [(module, _, true)] => BuildOutput::Source(module.clone()),
        [(module, _, false)] if javascript == Some(true) => BuildOutput::Source(module.clone()),
        [(_, source, false)] => BuildOutput::Unmapped(UnmappedCause::MaybeJavaScript {
            source: source.clone(),
        }),
        several => BuildOutput::Unmapped(UnmappedCause::Ambiguous {
            sources: several.iter().map(|(_, file, _)| file.clone()).collect(),
        }),
    }
}

/// Read the workspace-relative import target `joined` through the project that
/// holds it: the outermost directory above it with a `package.json` (or the
/// workspace root) whose layouts know the path. `layouts` answers for one
/// project directory. A directory that is only named like build output gives
/// way to a package below it.
pub(super) fn locate_in_workspace(
    workspace: &Path,
    joined: &str,
    layouts: impl Fn(&str) -> std::sync::Arc<BuildOutputLayouts>,
) -> (String, BuildOutput) {
    let mut project = String::new();
    let mut below = joined;
    let mut named = None;
    loop {
        if project.is_empty() || is_file_at(&workspace.join(&project).join("package.json")) {
            match layouts(&project).locate(workspace, &project, below) {
                BuildOutput::Elsewhere => {}
                located @ BuildOutput::Unmapped(UnmappedCause::NoLayout { .. }) => {
                    named.get_or_insert((project.clone(), located));
                }
                located => return (project, located),
            }
        }
        let Some((next, rest)) = below.split_once('/') else {
            return named.unwrap_or_default();
        };
        project = join(&project, next);
        below = rest;
    }
}

/// Test files that load build output ripr could not tie to a source file.
#[derive(Clone, Debug, Default)]
pub(super) struct UntiedBuildLoads {
    loads: Vec<UntiedLoad>,
    /// Test files per project directory.
    test_files: std::collections::BTreeMap<String, usize>,
    /// Test files that load build output, tied to a source or not.
    built: std::collections::BTreeSet<String>,
}

#[derive(Clone, Debug)]
struct UntiedLoad {
    test_file: String,
    /// The helper module that does the loading, when the test file does not.
    helper: Option<String>,
    specifier: String,
    /// Names the test file binds from it.
    names: Vec<String>,
    project: String,
    cause: UnmappedCause,
}

/// What a finding with no related test says about [`UntiedBuildLoads`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UntiedBuildDisclosure {
    /// Which tests are not read, and why.
    pub(crate) missing: String,
    pub(crate) next_step: String,
    /// The changed name is imported from that output, or most of the
    /// project's test files load it, so it is the likely reason that no test
    /// is related.
    pub(crate) likely: bool,
}

impl UntiedBuildLoads {
    /// `tests` are the test files with their imports; `source` answers for a
    /// module (workspace-relative, extension stripped) with its file and text.
    pub(super) fn build<'a>(
        workspace: &Path,
        tests: impl IntoIterator<Item = (&'a Path, &'a [TypeScriptImport])>,
        source: impl Fn(&str) -> Option<(&'a Path, &'a str)>,
    ) -> Self {
        let mut found = Self::default();
        let mut seen = std::collections::BTreeSet::new();
        let mut read = std::collections::HashMap::new();
        for (file, imports) in tests {
            let test_file = normalized_path(file);
            if !seen.insert(test_file.clone()) {
                continue;
            }
            *found
                .test_files
                .entry(project_of(file, workspace))
                .or_default() += 1;
            let mut built = false;
            let direct = imports.iter().find_map(|import| {
                let joined = module_of(file, &import.source)?;
                match build_output_of(workspace, &joined) {
                    (_, BuildOutput::Elsewhere) => None,
                    (_, BuildOutput::Source(_)) => {
                        built = true;
                        None
                    }
                    (project, BuildOutput::Unmapped(cause)) => {
                        Some((None, import.source.clone(), project, cause))
                    }
                }
            });
            let load = direct.or_else(|| {
                let own = strip_typescript_module_extension(&test_file);
                std::iter::once((false, own))
                    .chain(imports.iter().filter_map(|import| {
                        let joined = module_of(file, &import.source)?;
                        Some((true, strip_typescript_module_extension(&joined)))
                    }))
                    .find_map(|(is_helper, module)| {
                        let (path, text) =
                            source(&module).or_else(|| source(&format!("{module}/index")))?;
                        // Many test files share a helper: read each once.
                        let loads = read
                            .entry(module)
                            .or_insert_with(|| build_loads_in(workspace, path, text));
                        built |= loads.tied;
                        let (specifier, project, cause) = loads.untied.clone()?;
                        let helper = is_helper.then(|| normalized_path(path));
                        Some((helper, specifier, project, cause))
                    })
            });
            if built || load.is_some() {
                found.built.insert(test_file.clone());
            }
            if let Some((helper, specifier, project, cause)) = load {
                found.loads.push(UntiedLoad {
                    names: imports
                        .iter()
                        .filter(|import| helper.is_none() && import.source == specifier)
                        .map(|import| match import.imported.as_deref() {
                            None | Some("default") => import.local.clone(),
                            Some(name) => name.to_string(),
                        })
                        .collect(),
                    test_file,
                    helper,
                    specifier,
                    project,
                    cause,
                });
            }
        }
        found
            .loads
            .sort_by(|left, right| left.test_file.cmp(&right.test_file));
        found
    }

    /// Whether `test_file`, or a module it imports, loads build output. Running
    /// it checks the last build, not the source as edited.
    pub(super) fn loads_build(&self, test_file: &Path) -> bool {
        self.built.contains(&normalized_path(test_file))
    }

    /// The disclosure for a changed `name` in `file` that no test relates to.
    pub(super) fn disclosure(
        &self,
        workspace: &Path,
        file: &Path,
        name: &str,
    ) -> Option<UntiedBuildDisclosure> {
        if self.loads.is_empty() {
            return None;
        }
        let project = project_of(file, workspace);
        let loads = self.loads.iter().filter(|load| load.project == project);
        let loads: Vec<&UntiedLoad> = loads.collect();
        let mut naming = loads.iter();
        let named = naming.find(|load| load.names.iter().any(|imported| imported == name));
        let load = named.or(loads.first())?;
        let (cause, action) = load.cause.parts();
        let helper = load.helper.iter();
        let through: String = helper.map(|name| format!(" through `{name}`")).collect();
        let total = self.test_files.get(&project).copied().unwrap_or(0);
        let count = loads.len();
        let files = match count {
            1 => "1 test file loads".to_string(),
            _ => format!("{count} test files load"),
        };
        Some(UntiedBuildDisclosure {
            missing: format!(
                "{files} build output ripr could not tie to a source file, so a test may reach `{name}` unseen: `{}` loads `{}`{through}, and {cause}.",
                load.test_file, load.specifier
            ),
            next_step: format!(
                "TypeScript preview advisory: {action}, so that ripr can follow `{}` to its source, then rerun `ripr check`. Until then, run the project's tests to see whether one notices this change.",
                load.specifier
            ),
            likely: named.is_some() || count * 2 >= total,
        })
    }
}

/// The workspace-relative target of a relative `specifier` in `from`.
fn module_of(from: &Path, specifier: &str) -> Option<String> {
    is_relative_specifier(specifier)
        .then(|| relative_import_base(from, specifier))?
        .map(|path| normalized_path(&path))
}

/// The build output one module loads.
#[derive(Default)]
struct BuildLoads {
    /// It loads some that is tied to a source file.
    tied: bool,
    /// The first path that is not, with its project and the cause.
    untied: Option<(String, String, UnmappedCause)>,
}

/// The build output that the module `file` loads.
fn build_loads_in(workspace: &Path, file: &Path, text: &str) -> BuildLoads {
    let mut found = BuildLoads::default();
    // Masking comments and strings costs more than the scan, so it waits for a
    // load that would be reported.
    let mut code: Option<Option<String>> = None;
    for load in loaded_paths(text) {
        let Some(joined) = module_of(file, &load.path) else {
            continue;
        };
        let untied = if load.pieced {
            let Some(project) = pieced_target(workspace, &joined) else {
                continue;
            };
            let file = normalized_path(file);
            Some((project, UnmappedCause::Computed { file }))
        } else {
            match build_output_of(workspace, &joined) {
                (_, BuildOutput::Elsewhere) => continue,
                (_, BuildOutput::Source(_)) => None,
                (project, BuildOutput::Unmapped(cause)) => Some((project, cause)),
            }
        };
        let is_code = code
            .get_or_insert_with(|| byte_preserving_code_mask(text))
            .as_deref()
            .and_then(|code| code.get(load.at..))
            .is_some_and(|code| code.starts_with(load.keyword));
        match untied {
            _ if !is_code => {}
            None => found.tied = true,
            Some((project, cause)) => {
                found.untied = Some((load.path, project, cause));
                break;
            }
        }
    }
    found
}

/// The project directory of `joined`, and what it says about build output.
pub(super) fn build_output_of(workspace: &Path, joined: &str) -> (String, BuildOutput) {
    let module = strip_typescript_module_extension(joined);
    super::related_tests::build_output_at(workspace, joined, &module)
}

/// The project whose build output a pieced-together path names: a path the
/// build writes, or a package directory whose `main` is one.
fn pieced_target(workspace: &Path, joined: &str) -> Option<String> {
    let at = |joined: &str| match build_output_of(workspace, joined) {
        (_, BuildOutput::Elsewhere) => None,
        (project, _) => Some(project),
    };
    at(joined).or_else(|| {
        let package = read_json(workspace, &join(joined, "package.json"))?;
        let main = normalize_config_dir(package.get("main")?.as_str()?)?;
        at(&join(joined, &main))
    })
}

/// The project directory of `file`, empty for the workspace root.
fn project_of(file: &Path, workspace: &Path) -> String {
    package_root_for_file_path(file, workspace)
        .map(|directory| normalized_path(&directory))
        .filter(|directory| directory != ".")
        .unwrap_or_default()
}

/// A path a module loads, read from its text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LoadedPath {
    path: String,
    /// Put together from two or more string literals
    /// (`require("" + "../dist/x")`, usually to keep a bundler from following
    /// it).
    pieced: bool,
    keyword: &'static str,
    /// Byte offset of `keyword`. The caller checks that it is code.
    at: usize,
}

/// How far before ` from "x"` its `import` or `export` is looked for.
const MAX_IMPORT_CLAUSE: usize = 4_096;

/// The paths a module loads. A type-only import loads nothing.
fn loaded_paths(text: &str) -> Vec<LoadedPath> {
    let mut found = Vec::new();
    for keyword in ["require(", "import(", " from "] {
        for (at, _) in text.match_indices(keyword) {
            let mut rest = text[at + keyword.len()..].trim_start();
            let (mut path, mut pieces) = (String::new(), 0usize);
            while let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                // A literal does not run past its line.
                let line = rest[1..].split('\n').next().unwrap_or_default();
                let Some((literal, _)) = line.split_once(quote) else {
                    break;
                };
                path.push_str(literal);
                pieces += 1;
                rest = rest[literal.len() + 2..].trim_start();
                match rest.strip_prefix('+') {
                    Some(more) => rest = more.trim_start(),
                    None => break,
                }
            }
            if pieces == 0 || !(keyword == " from " || rest.starts_with(')')) {
                continue;
            }
            // `typeof import("x")` and `m: import("x").T` are types.
            let before = text[..at].trim_end();
            if keyword == "import(" && (before.ends_with("typeof") || before.ends_with([':', '<']))
            {
                continue;
            }
            if keyword == " from " {
                let start = (at.saturating_sub(MAX_IMPORT_CLAUSE)..at)
                    .find(|start| text.is_char_boundary(*start))
                    .unwrap_or(at);
                let before = &text[start..at];
                let clause = before
                    .rfind("import")
                    .max(before.rfind("export"))
                    .map(|start| &before[start + "import".len()..]);
                if clause.is_none_or(only_types) {
                    continue;
                }
            }
            found.push(LoadedPath {
                path,
                pieced: pieces > 1,
                keyword,
                at,
            });
        }
    }
    found
}

/// Whether an import clause binds only types (`type A`, `{ type A, type B }`).
fn only_types(clause: &str) -> bool {
    let clause = clause.trim();
    let is_type = |name: &str| name.trim_start().starts_with("type ");
    is_type(clause)
        || clause
            .strip_prefix('{')
            .and_then(|names| names.strip_suffix('}'))
            .is_some_and(|names| {
                let mut names = names
                    .split(',')
                    .filter(|name| !name.trim().is_empty())
                    .peekable();
                names.peek().is_some() && names.all(is_type)
            })
}

#[cfg(test)]
mod tests;
