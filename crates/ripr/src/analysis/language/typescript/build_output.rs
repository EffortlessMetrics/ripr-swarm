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
use std::path::Path;

/// Entries listed while looking for the files `include` selects. Stopping
/// early only leaves more candidate directories, never a wrong one.
const MAX_LISTED_ENTRIES: usize = 20_000;

/// Directory names read as build output when no configuration names one.
const BUILD_DIRS: [&str; 3] = ["dist", "build", "out"];

/// Build tools that write JavaScript from an entry file of their own choice.
const OTHER_BUILDERS: [&str; 17] = [
    "babel",
    "bunchee",
    "esbuild",
    "microbundle",
    "ncc",
    "parcel",
    "pkgroll",
    "rolldown",
    "rollup",
    "rspack",
    "swc",
    "tsdown",
    "tsup",
    "unbuild",
    "vite",
    "webpack",
    "wireit",
];

/// What a relative import's workspace-relative join says about build output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BuildOutput {
    /// The join is not under a directory the build writes.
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
    /// A package script builds with something other than this config.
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
            Self::OtherBuild { script, tool } => (
                format!(
                    "package.json builds with `{tool}` (script `{script}`), whose output ripr does not trace to a source file"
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
    sources
        .iter()
        .map(|source| format!("`{source}`"))
        .collect::<Vec<_>>()
        .join(joiner)
}

/// One project directory's build layouts, read once per analysis run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct BuildOutputLayouts {
    tshy: Option<TshyLayout>,
    explicit: Option<TsOutDirMap>,
    inferred: Option<InferredOutDir>,
    no_javascript: Option<&'static str>,
    other_build: Option<UnmappedCause>,
    /// The build also runs `tsc` on this config.
    runs_tsc: bool,
}

/// `outDir` with no usable `rootDir`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct InferredOutDir {
    out_dir: String,
    /// Every directory `rootDir` can be, relative to the workspace, deepest
    /// first. An input can import a file above the project, which moves
    /// `rootDir` there.
    roots: Result<Vec<String>, UnmappedCause>,
    /// Whether the compiler may take JavaScript sources too.
    javascript: bool,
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
        let config = json("tsconfig.json");
        let package = json("package.json");
        let scripts = package
            .as_ref()
            .and_then(|package| package.get("scripts")?.as_object());
        let no_javascript = config
            .as_ref()
            .and_then(|config| writes_no_javascript(config, scripts));
        let (other_build, runs_tsc) = scripts.map_or((None, false), other_build);
        Self {
            tshy: package.as_ref().and_then(TshyLayout::read),
            explicit: config.as_ref().and_then(TsOutDirMap::from_config),
            inferred: config.as_ref().and_then(|config| {
                let refused = no_javascript
                    .map(|option| UnmappedCause::NoJavaScript { option })
                    .or_else(|| other_build.clone());
                InferredOutDir::read(workspace, directory, config, refused)
            }),
            no_javascript,
            other_build,
            runs_tsc,
        }
    }

    /// Read `joined`, an import target relative to the project in the
    /// workspace-relative `directory`. The caller checks that nothing the
    /// repository keeps exists there.
    pub(super) fn locate(&self, workspace: &Path, directory: &str, joined: &str) -> BuildOutput {
        let root = workspace.join(directory);
        // tshy overrides the project's own `outDir` and `rootDir`.
        if let Some(tshy) = &self.tshy
            && let Some(rest) = joined.strip_prefix("dist/")
            && tshy.builds(rest)
        {
            return in_project(directory, tshy.locate(&root, rest));
        }
        if let Some(map) = &self.explicit
            && let Some(rest) = map.relative(joined)
        {
            if let Some(option) = self.no_javascript {
                return BuildOutput::Unmapped(UnmappedCause::NoJavaScript { option });
            }
            // The config states its layout, so only a build that runs a known
            // bundler and never `tsc` stands against it.
            if !self.runs_tsc
                && let Some(cause @ UnmappedCause::OtherBuild { tool, .. }) = &self.other_build
                && OTHER_BUILDERS.contains(&tool.as_str())
            {
                return BuildOutput::Unmapped(cause.clone());
            }
            let roots = std::slice::from_ref(map.root_dir());
            return in_project(directory, only_source(&root, roots, rest, false));
        }
        if self.tshy.is_some() && under("dist", joined).is_some() {
            return BuildOutput::Unmapped(UnmappedCause::NoSource);
        }
        if let Some(inferred) = &self.inferred
            && let Some(rest) = under(&inferred.out_dir, joined)
        {
            return match &inferred.roots {
                Ok(roots) => unshared(
                    workspace,
                    only_source(workspace, roots, rest, inferred.javascript),
                ),
                Err(cause) => BuildOutput::Unmapped(cause.clone()),
            };
        }
        match joined.split('/').next() {
            Some(first) if first.len() < joined.len() && BUILD_DIRS.contains(&first) => {
                BuildOutput::Unmapped(self.other_build.clone().unwrap_or_else(|| {
                    UnmappedCause::NoLayout {
                        directory: first.to_string(),
                    }
                }))
            }
            _ => BuildOutput::Elsewhere,
        }
    }
}

/// `located`, a module of the project in `directory`, relative to the
/// workspace.
fn in_project(directory: &str, located: BuildOutput) -> BuildOutput {
    match located {
        BuildOutput::Source(module) => BuildOutput::Source(join(directory, &module)),
        other => other,
    }
}

type Scripts = serde_json::Map<String, serde_json::Value>;

/// The option under which `tsc` writes no JavaScript file per source file,
/// unless a script turns it off (`tsc --noEmit false`).
fn writes_no_javascript(
    config: &serde_json::Value,
    scripts: Option<&Scripts>,
) -> Option<&'static str> {
    let options = config.get("compilerOptions")?;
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
    let on = |name: &&str| {
        options.get(*name) == Some(&serde_json::Value::Bool(true)) && !turned_off(name)
    };
    ["noEmit", "emitDeclarationOnly"]
        .into_iter()
        .find(on)
        .or_else(|| options.get("outFile").map(|_| "outFile"))
}

impl InferredOutDir {
    /// `refused` is why the config does not describe the build at all.
    fn read(
        workspace: &Path,
        directory: &str,
        config: &serde_json::Value,
        refused: Option<UnmappedCause>,
    ) -> Option<Self> {
        let options = config.get("compilerOptions")?;
        let on = |name: &str| options.get(name).and_then(serde_json::Value::as_bool);
        let out_dir = normalize_config_dir(options.get("outDir")?.as_str()?)?;
        if out_dir.is_empty() {
            return None;
        }
        let extended = config.get("extends").is_some();
        let roots = if let Some(cause) = refused {
            Err(cause)
        } else if options.get("rootDir").is_some()
            || !bases_leave_layout_unset(workspace, directory, config, options)
        {
            // A `rootDir` read as explicit never gets here.
            Err(UnmappedCause::InputsUnknown)
        } else if on("composite") == Some(true) {
            // `composite` puts `rootDir` where the config is.
            Ok(vec![directory.to_string()])
        } else {
            sure_common_directory(workspace, directory, config, options, &out_dir)
                .map(|common| match common.as_str() {
                    "" => with_ancestors(directory.to_string()),
                    common => with_ancestors(join(directory, common)),
                })
                .ok_or(UnmappedCause::InputsUnknown)
        };
        Some(Self {
            roots,
            // An option a base config may set is unknown unless it is off here.
            javascript: match on("allowJs") {
                Some(allowed) => allowed,
                None => extended || on("checkJs") == Some(true),
            },
            out_dir,
        })
    }
}

fn read_json(workspace: &Path, path: &str) -> Option<serde_json::Value> {
    let text = read_config_capped(workspace, &workspace.join(path)).ok()?;
    serde_json::from_str(&strip_jsonc(&text).ok()?).ok()
}

fn join(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_string()
    } else {
        format!("{directory}/{name}")
    }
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

/// The package script that builds without `tsc` on the root config. A bundler
/// or another project file can name its output after any entry, so the root
/// config then says nothing about the layout. With a `build` script only what
/// that runs counts: a `tsc` elsewhere can be a type check.
/// The second answer is whether a script that counts runs `tsc` on that config.
fn other_build(scripts: &Scripts) -> (Option<UnmappedCause>, bool) {
    let build = scripts.get("build").and_then(serde_json::Value::as_str);
    let mut other: Option<(String, String)> = None;
    // Scripts that run `tsc` on the root config and nothing else that builds.
    let mut plain: Vec<&str> = Vec::new();
    let mut runs_tsc = false;
    let reached = match build {
        Some(_) => scripts_run_by("build", scripts),
        None => scripts.keys().map(String::as_str).collect(),
    };
    for script in reached {
        let Some(command) = scripts.get(script).and_then(serde_json::Value::as_str) else {
            continue;
        };
        let mut runs_plain = false;
        let mut bundles = false;
        let mut elsewhere = false;
        for step in steps(command) {
            match build_step(&step, scripts) {
                BuildStep::Nothing => {}
                BuildStep::ChangesDirectory => elsewhere = true,
                BuildStep::Compiler if elsewhere => {
                    other.get_or_insert((script.to_string(), "tsc in another directory".into()));
                }
                BuildStep::Compiler => runs_plain = true,
                BuildStep::OtherProject(tool) => {
                    other.get_or_insert((script.to_string(), tool));
                }
                BuildStep::Bundler(tool) => {
                    bundles = true;
                    other.get_or_insert((script.to_string(), tool));
                }
            }
        }
        runs_tsc |= runs_plain;
        if runs_plain && !bundles {
            plain.push(script);
        }
    }
    let settled = match &other {
        None => !plain.is_empty(),
        // Beside another build, a lone `tsc` can be a type check.
        Some(_) => plain.iter().any(|script| is_build_script(script)),
    };
    if settled {
        return (None, runs_tsc);
    }
    // A `build` script that reaches no `tsc` runs something not known here.
    let other = other.or_else(|| {
        let command = build?;
        let mut shown: String = command.chars().take(MAX_SHOWN_COMMAND).collect();
        if shown.len() < command.len() {
            shown.push('…');
        }
        Some(("build".to_string(), shown.replace('`', "'")))
    });
    let cause = other.map(|(script, tool)| UnmappedCause::OtherBuild { script, tool });
    (cause, runs_tsc)
}

/// How much of an unknown build command a message repeats.
const MAX_SHOWN_COMMAND: usize = 60;

/// The commands of a script line, each as its words.
fn steps(command: &str) -> impl Iterator<Item = Vec<&str>> {
    command.split(['&', '|', ';', '(', ')']).map(|step| {
        step.split_whitespace()
            .map(|word| word.trim_matches(['"', '\'']))
            .collect()
    })
}

/// Whether `step` runs package scripts by name (`npm run x`, `run-s x y`).
fn runs_scripts(step: &[&str]) -> bool {
    step.first().is_some_and(|word| {
        matches!(
            *word,
            "npm"
                | "yarn"
                | "pnpm"
                | "bun"
                | "run-s"
                | "run-p"
                | "npm-run-all"
                | "npm-run-all2"
                | "concurrently"
        )
    })
}

/// `script`, its `pre` and `post` scripts, and every script they run by name.
fn scripts_run_by<'a>(script: &'a str, scripts: &'a Scripts) -> Vec<&'a str> {
    let mut found: Vec<&str> = Vec::new();
    let mut pending = vec![script];
    while let Some(script) = pending.pop() {
        if found.contains(&script) {
            continue;
        }
        found.push(script);
        let around = [format!("pre{script}"), format!("post{script}")];
        pending.extend(
            around
                .iter()
                .filter_map(|name| scripts.get_key_value(name))
                .map(|(name, _)| name.as_str()),
        );
        let command = scripts.get(script).and_then(serde_json::Value::as_str);
        for step in steps(command.unwrap_or_default()).filter(|step| runs_scripts(step)) {
            pending.extend(scripts.keys().map(String::as_str).filter(|name| {
                step[1..].iter().any(|word| {
                    let word = word.strip_prefix("npm:").unwrap_or(word);
                    match word.strip_suffix('*') {
                        Some(prefix) => name.starts_with(prefix.trim_end_matches('*')),
                        None => word == *name,
                    }
                })
            }));
        }
    }
    found
}

enum BuildStep {
    Nothing,
    ChangesDirectory,
    /// `tsc` on the root config.
    Compiler,
    /// `tsc` on something else.
    OtherProject(String),
    Bundler(String),
}

fn build_step(words: &[&str], scripts: &Scripts) -> BuildStep {
    if words.first() == Some(&"cd") {
        return BuildStep::ChangesDirectory;
    }
    let Some(at) = words.iter().position(|word| {
        let word = base_name(word);
        matches!(word, "tsc" | "tsgo") || OTHER_BUILDERS.contains(&word)
    }) else {
        return BuildStep::Nothing;
    };
    let tool = base_name(words[at]);
    // `npm run tsc` is the script of that name, which is read by itself.
    if scripts.contains_key(tool) && runs_scripts(words) {
        return BuildStep::Nothing;
    }
    // A development server writes no output.
    let serves = match tool {
        "vite" => !words.contains(&"build"),
        "webpack" | "rspack" => words
            .get(at + 1)
            .is_some_and(|word| matches!(*word, "serve" | "server" | "dev" | "s")),
        _ => false,
    };
    if serves {
        return BuildStep::Nothing;
    }
    if !matches!(tool, "tsc" | "tsgo") {
        return BuildStep::Bundler(tool.to_string());
    }
    let mut builds_references = false;
    let mut words = words[at + 1..].iter().peekable();
    while let Some(word) = words.next() {
        // Compiler options are read in any case, with one dash or two.
        let mut option = word.to_ascii_lowercase();
        if option.starts_with('-') && !option.starts_with("--") && option.len() > 2 {
            option.insert(0, '-');
        }
        match option.as_str() {
            "--noemit" | "--emitdeclarationonly" => {
                if words.next_if(|value| **value == "false").is_none() {
                    return BuildStep::Nothing;
                }
            }
            "--rootdir" | "--outdir" | "--outfile" => {
                return BuildStep::OtherProject(tool.to_string());
            }
            "-b" | "--build" => builds_references = true,
            option @ ("-p" | "--project") => {
                if let Some(project) = words.next().filter(|name| !is_root_config(name)) {
                    return BuildStep::OtherProject(format!("{tool} {option} {project}"));
                }
            }
            option if option.starts_with('-') => {}
            // `tsc -b other` builds that project; `tsc a.ts` reads no config.
            _ if builds_references && !is_root_config(word) => {
                return BuildStep::OtherProject(format!("{tool} -b {word}"));
            }
            file if [".ts", ".tsx", ".mts", ".cts", ".js"]
                .iter()
                .any(|extension| file.ends_with(extension)) =>
            {
                return BuildStep::OtherProject(format!("{tool} {word}"));
            }
            _ => {}
        }
    }
    BuildStep::Compiler
}

/// Whether a `-p` or `-b` argument names the root tsconfig.json.
fn is_root_config(argument: &str) -> bool {
    let argument = argument.strip_prefix("./").unwrap_or(argument);
    matches!(argument, "" | "." | "tsconfig.json")
}

/// `build`, `build:esm`, `prepack` and the like, but not `build:types`.
fn is_build_script(name: &str) -> bool {
    let first = name.split([':', '-', '.', '_']).next().unwrap_or(name);
    matches!(
        first,
        "build"
            | "compile"
            | "dist"
            | "emit"
            | "prepack"
            | "prepare"
            | "prepublish"
            | "prepublishOnly"
            | "pretest"
            | "transpile"
            | "tsc"
    ) && !["type", "dts", "decl", "check"]
        .iter()
        .any(|word| name.to_ascii_lowercase().contains(word))
}

fn base_name(word: &str) -> &str {
    word.rsplit_once('/').map_or(word, |(_, name)| name)
}

/// The common directory of the TypeScript files the config surely compiles.
/// A file is left out whenever that is in doubt: fewer files can only make the
/// directory deeper, and the true `rootDir` stays among its ancestors.
fn sure_common_directory(
    workspace: &Path,
    project: &str,
    config: &serde_json::Value,
    options: &serde_json::Value,
    out_dir: &str,
) -> Option<String> {
    let root = workspace.join(project);
    let list = |name: &str| -> Result<Option<Vec<String>>, ()> {
        match config.get(name) {
            None => Ok(None),
            Some(value) => value
                .as_array()
                .ok_or(())?
                .iter()
                .map(|entry| entry.as_str().map(str::to_string).ok_or(()))
                .collect::<Result<Vec<_>, ()>>()
                .map(Some),
        }
    };
    let (include, files, exclude) = (
        list("include").ok()?,
        list("files").ok()?,
        list("exclude").ok()?,
    );
    // An `include` this config does not set can come from its base.
    let include = match (include, &files) {
        (Some(include), _) => include,
        (None, Some(_)) if config.get("extends").is_none() => Vec::new(),
        (None, None) if config.get("extends").is_none() => vec!["**/*".to_string()],
        _ => return None,
    };
    let excluded = match exclude {
        Some(exclude) => exclude,
        None if !bases_satisfy(workspace, project, config, 0, &|base| {
            base.get("exclude").is_none()
        }) =>
        {
            return None;
        }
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
        if is_typescript_source(&file) && root.join(&file).is_file() {
            add(&file);
        }
    }
    let mut pending = vec![String::new()];
    let mut listed = 0usize;
    'walk: while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&directory)) else {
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
                || matches!(
                    name.as_str(),
                    "node_modules" | "bower_components" | "jspm_packages"
                )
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
                pending.push(path);
            } else if is_typescript_source(&path)
                && include
                    .iter()
                    .any(|pattern| include_selects(pattern, &path))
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
    let mut pattern: Vec<&str> = if entry.is_empty() {
        Vec::new()
    } else {
        entry.split('/').collect()
    };
    match pattern.last() {
        Some(&"**") => return false,
        Some(last) if last.contains(['.', '*', '?']) => {}
        _ => pattern.extend(["**", "*"]),
    }
    segments_match(&pattern, &path.split('/').collect::<Vec<_>>())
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
    let pattern: Vec<&str> = pattern.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    Some(segments_match(&pattern, &path))
}

fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
    match (pattern.split_first(), path.split_first()) {
        (None, _) => path.is_empty(),
        (Some((&"**", [])), _) => !path.is_empty(),
        (Some((&"**", rest)), _) => {
            (0..path.len()).any(|skipped| segments_match(rest, &path[skipped..]))
        }
        (Some(_), None) => false,
        (Some((first, rest)), Some((name, below))) => {
            let (first, name): (Vec<char>, Vec<char>) =
                (first.chars().collect(), name.chars().collect());
            characters_match(&first, &name) && segments_match(rest, below)
        }
    }
}

/// `*` stands for any run of characters and `?` for one.
fn characters_match(pattern: &[char], name: &[char]) -> bool {
    let (mut at, mut read) = (0, 0);
    // The last `*` and how much of `name` it has taken.
    let mut star: Option<(usize, usize)> = None;
    while read < name.len() {
        match pattern.get(at) {
            Some('*') => {
                star = Some((at, read));
                at += 1;
            }
            Some(expected) if *expected == '?' || *expected == name[read] => {
                at += 1;
                read += 1;
            }
            _ => {
                let Some((from, taken)) = star else {
                    return false;
                };
                star = Some((from, taken + 1));
                at = from + 1;
                read = taken + 1;
            }
        }
    }
    pattern[at..].iter().all(|rest| *rest == '*')
}

/// Whether no local base of `config` sets an option that decides where output
/// goes. A `rootDir` a package's base sets is not known here, but `tsc`
/// refuses one that does not contain every input, so it is a candidate anyway.
fn bases_leave_layout_unset(
    workspace: &Path,
    directory: &str,
    config: &serde_json::Value,
    options: &serde_json::Value,
) -> bool {
    bases_satisfy(workspace, directory, config, 0, &|base| {
        let Some(inherited) = base.get("compilerOptions") else {
            return true;
        };
        [
            "rootDir",
            "outFile",
            "noEmit",
            "emitDeclarationOnly",
            "composite",
        ]
        .iter()
        .all(|name| {
            options.get(*name).is_some()
                || matches!(
                    inherited.get(*name),
                    None | Some(serde_json::Value::Bool(false))
                )
        })
    })
}

/// Whether every base file of `config` (in the workspace-relative directory
/// `directory`) can be read and satisfies `holds`. A base inside a package is
/// not read: its paths name files of that package.
fn bases_satisfy(
    workspace: &Path,
    directory: &str,
    config: &serde_json::Value,
    depth: usize,
    holds: &dyn Fn(&serde_json::Value) -> bool,
) -> bool {
    let bases: Vec<&serde_json::Value> = match config.get("extends") {
        None => return true,
        Some(serde_json::Value::Array(bases)) => bases.iter().collect(),
        Some(base) => vec![base],
    };
    depth < 8
        && bases.into_iter().all(|base| {
            let Some(base) = base.as_str() else {
                return false;
            };
            if !is_file_reference(base) {
                return true;
            }
            let extension = if base.ends_with(".json") { "" } else { ".json" };
            let importer = Path::new(directory).join("tsconfig.json");
            relative_import_base(&importer, &format!("{base}{extension}"))
                .and_then(|path| {
                    let path = normalized_path(&path);
                    let base = read_json(workspace, &path)?;
                    let directory = path.rsplit_once('/').map_or("", |(parent, _)| parent);
                    Some(
                        holds(&base)
                            && bases_satisfy(workspace, directory, &base, depth + 1, holds),
                    )
                })
                .unwrap_or(false)
        })
}

/// `./base.json`, `../base.json` or an absolute path, as opposed to a package.
fn is_file_reference(base: &str) -> bool {
    base.starts_with('.') || base.starts_with('/') || base.contains([':', '\\'])
}

fn shared_directory(left: &str, right: &str) -> String {
    left.split('/')
        .zip(right.split('/'))
        .take_while(|(left, right)| left == right && !left.is_empty())
        .map(|(part, _)| part)
        .collect::<Vec<_>>()
        .join("/")
}

fn is_typescript_source(path: &str) -> bool {
    [".ts", ".tsx", ".mts", ".cts"]
        .iter()
        .any(|extension| path.ends_with(extension))
        && !super::discovery::is_typescript_declaration_file(Path::new(path))
}

impl TshyLayout {
    fn read(package: &serde_json::Value) -> Option<Self> {
        let tshy = package.get("tshy")?.as_object()?;
        let dialects = |name: &str| -> Option<Vec<String>> {
            match tshy.get(name) {
                None => Some(Vec::new()),
                Some(value) => value
                    .as_array()?
                    .iter()
                    .map(|entry| entry.as_str().map(str::to_string))
                    .collect(),
            }
        };
        Some(Self {
            esm: dialects("esmDialects")?,
            commonjs: dialects("commonjsDialects")?,
        })
    }

    /// Whether `rest`, a path below `dist/`, is in a directory tshy writes.
    fn builds(&self, rest: &str) -> bool {
        let first = rest.split('/').next().unwrap_or(rest);
        matches!(first, "esm" | "commonjs")
            || self
                .esm
                .iter()
                .chain(&self.commonjs)
                .any(|name| name == first)
    }

    /// `rest` is the import below `dist/`.
    fn locate(&self, root: &Path, rest: &str) -> BuildOutput {
        let Some((first, below)) = rest.split_once('/') else {
            return BuildOutput::Unmapped(UnmappedCause::NoSource);
        };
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
            match unshared(root, only_source(root, &src, path, false)) {
                BuildOutput::Source(module) => {
                    if let Some(source) = ["ts", "tsx", "mts", "cts"]
                        .iter()
                        .map(|extension| format!("{module}-{suffix}.{extension}"))
                        .find(|source| root.join(source).exists())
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
                        && !self
                            .esm
                            .iter()
                            .chain(&self.commonjs)
                            .any(|name| name == directory)
                        && !root.join("src").join(directory).is_dir() =>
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
        .filter(|file| root.join(file).is_file())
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
/// directory is one of `roots`. An extensionless path that no file answers
/// names a directory's `index`, as Node resolves it.
fn only_source(root: &Path, roots: &[String], rest: &str, javascript: bool) -> BuildOutput {
    let (stem, typescript, scripts): (&str, &[&str], &[&str]) =
        if let Some(stem) = rest.strip_suffix(".mjs") {
            (stem, &["mts"], &["mjs"])
        } else if let Some(stem) = rest.strip_suffix(".cjs") {
            (stem, &["cts"], &["cjs"])
        } else if let Some(stem) = rest.strip_suffix(".jsx") {
            (stem, &["tsx"], &["jsx"])
        } else if let Some(stem) = rest.strip_suffix(".js") {
            (stem, &["ts", "tsx"], &["js", "jsx"])
        } else if [".ts", ".tsx", ".mts", ".cts"]
            .iter()
            .any(|extension| rest.ends_with(extension))
        {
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
            let before = found.len();
            let candidates = typescript.iter().map(|extension| (extension, true)).chain(
                scripts
                    .iter()
                    .filter(|_| javascript)
                    .map(|extension| (extension, false)),
            );
            for (extension, is_typescript) in candidates {
                let file = format!("{module}.{extension}");
                if std::fs::symlink_metadata(root.join(&file))
                    .is_ok_and(|metadata| metadata.file_type().is_file())
                {
                    found.push((module.clone(), file, is_typescript));
                }
            }
            if found.len() > before {
                break;
            }
        }
    }
    match found.as_slice() {
        [] => BuildOutput::Unmapped(UnmappedCause::NoSource),
        [(module, _, true)] => BuildOutput::Source(module.clone()),
        [(_, _, false)] => BuildOutput::Unmapped(UnmappedCause::NoSource),
        several => BuildOutput::Unmapped(UnmappedCause::Ambiguous {
            sources: several.iter().map(|(_, file, _)| file.clone()).collect(),
        }),
    }
}

/// Read the workspace-relative import target `joined` through the project that
/// holds it: the outermost directory above it with a `package.json` (or the
/// workspace root) whose layouts know the path. `layouts` answers for one
/// project directory.
pub(super) fn locate_in_workspace(
    workspace: &Path,
    joined: &str,
    layouts: impl Fn(&str) -> std::sync::Arc<BuildOutputLayouts>,
) -> (String, BuildOutput) {
    let mut project = String::new();
    let mut below = joined;
    loop {
        if project.is_empty() || workspace.join(&project).join("package.json").is_file() {
            match layouts(&project).locate(workspace, &project, below) {
                BuildOutput::Elsewhere => {}
                located => return (project, located),
            }
        }
        let Some((next, rest)) = below.split_once('/') else {
            return (String::new(), BuildOutput::Elsewhere);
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
            let direct = imports.iter().find_map(|import| {
                let joined = module_of(file, &import.source)?;
                let (project, cause) = unmapped_at(workspace, &joined)?;
                Some((None, import.source.clone(), project, cause))
            });
            let load = direct.or_else(|| {
                let own = strip_typescript_module_extension(&test_file);
                std::iter::once((false, own))
                    .chain(imports.iter().filter_map(|import| {
                        let joined = module_of(file, &import.source)?;
                        Some((true, strip_typescript_module_extension(&joined)))
                    }))
                    .find_map(|(is_helper, module)| {
                        let (path, text) = source(&module)?;
                        // Many test files share a helper: read each once.
                        let (specifier, project, cause) = read
                            .entry(module)
                            .or_insert_with(|| untied_load_in(workspace, path, text))
                            .clone()?;
                        let helper = is_helper.then(|| normalized_path(path));
                        Some((helper, specifier, project, cause))
                    })
            });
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
        let loads: Vec<&UntiedLoad> = self
            .loads
            .iter()
            .filter(|load| load.project == project)
            .collect();
        let named = loads
            .iter()
            .find(|load| load.names.iter().any(|imported| imported == name));
        let load = named.or(loads.first())?;
        let (cause, action) = load.cause.parts();
        let through = load
            .helper
            .as_ref()
            .map(|helper| format!(" through `{helper}`"))
            .unwrap_or_default();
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

/// The first path the module `file` loads that is build output ripr could not
/// tie to a source file, with its project and the cause.
fn untied_load_in(
    workspace: &Path,
    file: &Path,
    text: &str,
) -> Option<(String, String, UnmappedCause)> {
    // Masking comments and strings costs more than the scan, so it waits for a
    // load that would be reported.
    let mut code: Option<Option<String>> = None;
    loaded_paths(text).into_iter().find_map(|load| {
        let joined = module_of(file, &load.path)?;
        let (project, cause) = if load.pieced {
            let file = normalized_path(file);
            (
                pieced_target(workspace, &joined)?,
                UnmappedCause::Computed { file },
            )
        } else {
            unmapped_at(workspace, &joined)?
        };
        let code = code
            .get_or_insert_with(|| byte_preserving_code_mask(text))
            .as_deref()?;
        code.get(load.at..)?
            .starts_with(load.keyword)
            .then_some((load.path, project, cause))
    })
}

/// The project directory and cause when `joined` is build output ripr could
/// not tie to a source file.
pub(super) fn unmapped_at(workspace: &Path, joined: &str) -> Option<(String, UnmappedCause)> {
    let module = strip_typescript_module_extension(joined);
    match super::related_tests::build_output_at(workspace, joined, &module) {
        (project, BuildOutput::Unmapped(cause)) => Some((project, cause)),
        _ => None,
    }
}

/// The project whose build output a pieced-together path names: a path the
/// build writes, or a package directory whose `main` is one.
fn pieced_target(workspace: &Path, joined: &str) -> Option<String> {
    let at = |joined: &str| {
        let module = strip_typescript_module_extension(joined);
        match super::related_tests::build_output_at(workspace, joined, &module) {
            (_, BuildOutput::Elsewhere) => None,
            (project, _) => Some(project),
        }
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
