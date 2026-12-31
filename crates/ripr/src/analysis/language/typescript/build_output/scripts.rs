//! What a package's scripts write, as far as their text shows it (#21707).
//!
//! `outDir` says where `tsc` would write, not who wrote the file a test loads.
//! A test is tied to a source only when every build step that can write the
//! file was read and is a plain `tsc` or `tshy` run. A command not known here,
//! or known to write output of its own choice, stands against that unless its
//! text names another place.

use super::{
    UnmappedCause, join, normalize_project_file, project_builds_references,
    project_emits_javascript, project_layout_unreadable, project_out_dir, project_root_dir, under,
};
use crate::analysis::language::typescript::bounded_read::read_config_capped;
use crate::analysis::language::typescript::related_tests::strip_typescript_module_extension;
use crate::analysis::language::typescript::tsconfig::normalize_config_dir;
use std::path::Path;

pub(super) type Scripts = serde_json::Map<String, serde_json::Value>;

/// Tools that write JavaScript from an entry file of their own choice, with
/// the options that name the output directory and the output file.
const BUNDLERS: [(&str, &[&str], &[&str]); 18] = [
    ("babel", &["-d", "--out-dir"], &["-o", "--out-file"]),
    ("bunchee", &[], &["-o", "--output"]),
    ("esbuild", &["--outdir"], &["--outfile"]),
    ("microbundle", &[], &[]),
    ("ncc", &["-o", "--out"], &[]),
    ("parcel", &["--dist-dir"], &[]),
    ("pkgroll", &["-d", "--dist"], &[]),
    ("rolldown", &["-d", "--dir"], &["-o", "--file"]),
    ("rollup", &["-d", "--dir"], &["-o", "--file"]),
    ("rspack", &[], &[]),
    ("rslib", &[], &[]),
    ("swc", &["-d", "--out-dir"], &["-o", "--out-file"]),
    ("tsdown", &["-d", "--out-dir"], &[]),
    ("tsup", &["-d", "--out-dir"], &[]),
    ("unbuild", &[], &[]),
    ("vite", &["--outDir"], &[]),
    ("webpack", &[], &[]),
    ("wireit", &[], &[]),
];

/// Bundlers that write to `dist/` unless told otherwise. One counts even in a
/// script that no build script runs.
const LIBRARY_BUNDLERS: &str = "bunchee microbundle pkgroll rslib tsdown tsup unbuild";

/// Commands that write no JavaScript a test of the build could load.
const HARMLESS: &str = "[ api-extractor attw ava biome c8 cat changeset chmod cypress del del-cli dprint echo \
    eslint exit export false fi gh git husky is-ci jest karma knip lefthook lerna \
    lint-staged ls madge mkdir mkdirp mocha np nyc oxfmt oxlint patch-package pinst \
    playwright prettier printf prisma publint pwd release-it rimraf rm semantic-release \
    set simple-git-hooks size-limit sleep sort-package-json standard tap tape test true \
    ts-patch tsc-alias tsd tslint typedoc ubq uvu vitest wait-on xo yarn-deduplicate";

/// Commands that run the rest of their line.
const WRAPPERS: &str =
    "bunx c8 corepack cross-env cross-env-shell else env if npx nyc pnpx shx then time";

const PACKAGE_MANAGERS: &str = "bun npm pnpm yarn";
const SCRIPT_RUNNERS: &str = "npm-run-all npm-run-all2 run-p run-s";

/// Scripts that produce the package's output, besides those named `build…`.
const BUILD_SCRIPTS: &str = "compile dist install postinstall prepack prepare prepublish prepublishOnly pretest \
    transpile";

/// Package manager commands that write no build output of this package.
const OUTPUTLESS_SUBCOMMANDS: &str =
    "add audit ci config dedupe i install link pack publish test t version whoami";

const OTHER_PACKAGE_OPTIONS: &str = "--cwd --dir --filter --prefix --recursive --workspace \
    --workspaces -C -F -r -w -ws";

/// How a bundling script file says where it writes.
const OUTPUT_OPTIONS: [&str; 4] = ["outfile", "outdir", "outDir", "output"];

/// Files a test does not run as code.
const DATA_EXTENSIONS: &str = "css graphql html json md png scss svg txt wasm yaml yml";

/// Whether `word` is in one of the lists above.
fn listed(list: &str, word: &str) -> bool {
    list.split(' ').any(|entry| entry == word)
}

/// Where a command writes, relative to the package.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Reach {
    Anywhere,
    Below(String),
    File(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Writer {
    script: String,
    shown: String,
    bundler: bool,
    reach: Reach,
}

impl Writer {
    fn cause(&self) -> UnmappedCause {
        UnmappedCause::OtherBuild {
            script: self.script.clone(),
            tool: self.shown.clone(),
        }
    }
}

/// A `tsc` run the package's build or test scripts perform.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TscTarget {
    /// Workspace-relative project file, usually `tsconfig.json`.
    project: String,
    /// Merged `outDir`, relative to the package, when it was readable.
    out_dir: Option<String>,
}

/// Which commands that a package runs by itself can write build output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct BuildScripts {
    /// A build or test script runs `tsc` on the package's tsconfig.json.
    runs_tsc: bool,
    /// Each plain `tsc` run from a build or test script that emits JavaScript.
    tsc_targets: Vec<TscTarget>,
    /// A named project file's `extends` bases could not be read for layout.
    layout_refused: bool,
    others: Vec<Writer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Effect {
    ChangesDirectory,
    /// `tsc` on the package's own tsconfig.json, or `tshy`.
    Tsc,
    /// `tsc -p`, `tsc -b`, or `tsc` whose CLI output options match the project.
    TscTarget(TscTarget),
    Writes {
        bundler: bool,
        reach: Reach,
    },
    /// `tsc -p` / `tsc -b` named a project file ripr cannot read for layout.
    UnreadableProject,
    /// Not known here. Names the script file it runs, if it does.
    Unknown(Option<String>),
}

fn writes(reach: Reach) -> Effect {
    Effect::Writes {
        bundler: false,
        reach,
    }
}

impl BuildScripts {
    /// `directory` is the package's, relative to `workspace`.
    pub(super) fn read(workspace: &Path, directory: &str, scripts: &Scripts) -> Self {
        let mut found = Self::default();
        let builds = scripts_run_by(
            scripts
                .keys()
                .map(String::as_str)
                .filter(|name| listed(BUILD_SCRIPTS, name) || name.starts_with("build")),
            scripts,
        );
        let tests = scripts_run_by(["test"].into_iter(), scripts);
        for (script, command) in scripts {
            let Some(command) = command.as_str() else {
                continue;
            };
            let is_build = builds.contains(&script.as_str());
            let is_test = !is_build && tests.contains(&script.as_str());
            let mut elsewhere = false;
            let mut compiled = false;
            let all: Vec<Vec<&str>> = steps(command).collect();
            for (at, words) in all.iter().enumerate() {
                for effect in effects(workspace, directory, words, scripts, compiled) {
                    let mut named_bundle = false;
                    let (bundler, reach) = match effect {
                        Effect::ChangesDirectory => {
                            elsewhere = true;
                            continue;
                        }
                        Effect::Tsc if !elsewhere => {
                            compiled = true;
                            found.runs_tsc |= is_build || is_test;
                            if is_build || is_test {
                                found.note_tsc(
                                    workspace,
                                    directory,
                                    TscTarget {
                                        project: "tsconfig.json".to_string(),
                                        out_dir: None,
                                    },
                                );
                            }
                            continue;
                        }
                        Effect::UnreadableProject if !elsewhere && (is_build || is_test) => {
                            found.layout_refused = true;
                            found.others.push(Writer {
                                script: script.clone(),
                                shown: shown(words),
                                bundler: false,
                                reach: Reach::Anywhere,
                            });
                            continue;
                        }
                        Effect::TscTarget(target) if !elsewhere => {
                            compiled = true;
                            found.runs_tsc |= is_build || is_test;
                            if is_build || is_test {
                                found.note_tsc(workspace, directory, target);
                            }
                            continue;
                        }
                        Effect::UnreadableProject => (false, Reach::Anywhere),
                        Effect::Tsc | Effect::TscTarget(_) => (false, Reach::Anywhere),
                        Effect::Writes { bundler, .. } if elsewhere => (bundler, Reach::Anywhere),
                        Effect::Writes { bundler, reach } => (bundler, reach),
                        // A test script also runs the tests, which is no build.
                        Effect::Unknown(file) if is_test => {
                            let last = at + 1 == all.len();
                            if !file.is_some_and(|file| {
                                file_builds(workspace, &join(directory, &file), last)
                            }) {
                                continue;
                            }
                            (false, Reach::Anywhere)
                        }
                        // A bundling script counts though nothing runs it.
                        Effect::Unknown(Some(file)) if !is_build => {
                            named_bundle = script_text(workspace, &join(directory, &file))
                                .is_some_and(|text| {
                                    names_any(&text, &BUNDLERS.map(|tool| tool.0))
                                        && names_any(&text, &super::BUILD_DIRS)
                                        && names_any(&text, &OUTPUT_OPTIONS)
                                });
                            (false, Reach::Anywhere)
                        }
                        Effect::Unknown(_) => (false, Reach::Anywhere),
                    };
                    // What nothing runs counts where its text says that it
                    // writes, or when that is what the tool is for.
                    let mut tools = words.iter().map(|word| base_name(word));
                    let library = bundler && tools.any(|tool| listed(LIBRARY_BUNDLERS, tool));
                    let named = named_bundle || library || reach != Reach::Anywhere;
                    if !is_build && !is_test && !named {
                        continue;
                    }
                    found.others.push(Writer {
                        script: script.clone(),
                        shown: shown(words),
                        bundler,
                        reach,
                    });
                }
            }
        }
        found
    }

    /// Each plain-`tsc` project file whose layout may be loaded.
    pub(super) fn layout_projects(&self) -> Vec<String> {
        let mut projects: std::collections::BTreeSet<String> = self
            .tsc_targets
            .iter()
            .map(|target| target.project.clone())
            .collect();
        if projects.is_empty() {
            projects.insert("tsconfig.json".to_string());
        }
        projects.into_iter().collect()
    }

    /// Which project layout applies to `joined`, when that is unambiguous.
    pub(super) fn resolved_layout_project(
        &self,
        workspace: &Path,
        directory: &str,
        joined: &str,
    ) -> Option<String> {
        if self.layout_refused {
            return None;
        }
        let projects: std::collections::BTreeSet<&str> = self
            .tsc_targets
            .iter()
            .map(|target| target.project.as_str())
            .collect();
        if projects.is_empty() {
            return Some("tsconfig.json".to_string());
        }
        let covering = self.covering_targets(workspace, directory, joined);
        let unique_covering: std::collections::BTreeSet<&str> = covering
            .iter()
            .map(|target| target.project.as_str())
            .collect();
        if unique_covering.len() == 1 {
            return unique_covering.into_iter().next().map(str::to_string);
        }
        if projects.len() == 1 {
            return projects.into_iter().next().map(str::to_string);
        }
        None
    }

    fn covering_targets<'a>(
        &'a self,
        workspace: &Path,
        directory: &str,
        joined: &str,
    ) -> Vec<&'a TscTarget> {
        self.tsc_targets
            .iter()
            .filter(|target| target_covers(workspace, directory, target, joined))
            .collect()
    }

    /// Why `joined`, an import relative to the package, may not be what `tsc`
    /// (or, with `tshy`, tshy) wrote.
    /// Another command, or more than one project file, may have built `joined`.
    pub(super) fn layout_refused(&self) -> bool {
        self.layout_refused
    }

    pub(super) fn writer_refusal(
        &self,
        workspace: &Path,
        directory: &str,
        joined: &str,
    ) -> Option<UnmappedCause> {
        self.tsc_conflict(workspace, directory, joined)
            .or_else(|| self.other(joined))
    }

    pub(super) fn writer_refusal_stated(
        &self,
        workspace: &Path,
        directory: &str,
        joined: &str,
    ) -> Option<UnmappedCause> {
        self.tsc_conflict(workspace, directory, joined)
            .or_else(|| self.writer(joined, false, true))
    }

    pub(super) fn refusal(
        &self,
        workspace: &Path,
        directory: &str,
        joined: &str,
        tshy: bool,
    ) -> Option<UnmappedCause> {
        self.writer_refusal(workspace, directory, joined)
            // A `tshy` block in package.json is already the build's own word.
            .or_else(|| (!tshy && !self.runs_tsc).then_some(UnmappedCause::NotBuilt))
    }

    fn note_tsc(&mut self, workspace: &Path, directory: &str, mut target: TscTarget) {
        if target.out_dir.is_none() {
            target.out_dir = known_out_dir(workspace, directory, &target.project);
        }
        if self.tsc_targets.iter().any(|existing| {
            existing.project == target.project && existing.out_dir == target.out_dir
        }) {
            return;
        }
        self.tsc_targets.push(target);
    }

    fn tsc_conflict(
        &self,
        workspace: &Path,
        directory: &str,
        joined: &str,
    ) -> Option<UnmappedCause> {
        let projects: std::collections::BTreeSet<&str> = self
            .covering_targets(workspace, directory, joined)
            .iter()
            .map(|target| target.project.as_str())
            .collect();
        if projects.len() <= 1 {
            return None;
        }
        let mut names = projects.into_iter();
        let first = names.next().unwrap_or_default();
        let second = names.next().unwrap_or_default();
        Some(UnmappedCause::OtherBuild {
            script: "build".to_string(),
            tool: format!("tsc -p {first} and tsc -p {second}"),
        })
    }

    /// The bundler that builds `joined` in a package that never runs `tsc`.
    pub(super) fn bundled(&self, joined: &str) -> Option<UnmappedCause> {
        (!self.runs_tsc).then(|| self.writer(joined, true, false))?
    }

    /// The command that may have built `joined` where no config names it.
    pub(super) fn other(&self, joined: &str) -> Option<UnmappedCause> {
        self.writer(joined, false, false)
    }

    /// The command whose own text names the directory or the file of `joined`,
    /// for a build that no usual directory name gives away: `tsc --outDir
    /// libesm` (#23663).
    pub(super) fn naming(&self, joined: &str) -> Option<UnmappedCause> {
        let names = |writer: &&Writer| match &writer.reach {
            Reach::Anywhere => false,
            Reach::Below(directory) => {
                !directory.is_empty() && (joined == directory || under(directory, joined).is_some())
            }
            Reach::File(file) => {
                [".js", ".mjs", ".cjs"]
                    .iter()
                    .any(|end| file.ends_with(end))
                    && writer.reach.covers(joined)
            }
        };
        self.others.iter().find(names).map(Writer::cause)
    }

    fn writer(&self, joined: &str, bundler: bool, stated_layout: bool) -> Option<UnmappedCause> {
        let mut writers = self.others.iter();
        let found = writers.find(|writer| {
            writer.reach.covers(joined)
                && writer.bundler >= bundler
                && (!stated_layout || Self::may_block_stated_layout(joined, writer))
        });
        found.map(Writer::cause)
    }

    /// Whether a script line can have written `joined` against a root project's
    /// own stated `outDir`/`rootDir` layout (#21707).
    fn may_block_stated_layout(joined: &str, writer: &Writer) -> bool {
        if !writer.reach.covers(joined) {
            return false;
        }
        !(writer.bundler && matches!(writer.reach, Reach::Anywhere))
    }
}

impl Reach {
    fn covers(&self, joined: &str) -> bool {
        match self {
            Self::Anywhere => true,
            Self::Below(directory) => {
                directory.is_empty()
                    || joined == directory
                    || under(directory, joined).is_some()
                    // `../dist` loads `dist/index.js`, which may be below.
                    || under(joined, directory).is_some()
            }
            Self::File(file) => {
                let file = strip_typescript_module_extension(file);
                let joined = strip_typescript_module_extension(joined);
                file == joined || file == format!("{joined}/index")
            }
        }
    }
}

/// How much of a command a message repeats.
const MAX_SHOWN_COMMAND: usize = 60;

fn shown(words: &[&str]) -> String {
    let command = words.join(" ").replace('`', "'");
    let mut shown: String = command.chars().take(MAX_SHOWN_COMMAND).collect();
    if shown.len() < command.len() {
        shown.push('…');
    }
    shown
}

/// The commands of a script line, each as its words.
pub(super) fn steps(command: &str) -> impl Iterator<Item = Vec<&str>> {
    let mut quote = None;
    let mut last = ' ';
    command
        .split(move |c| {
            // `2>&1` is one redirect.
            let redirects = std::mem::replace(&mut last, c) == '>' && c == '&';
            match quote {
                Some(open) if c == open => quote = None,
                Some(_) => {}
                None if matches!(c, '"' | '\'') => quote = Some(c),
                None if redirects => {}
                None => return matches!(c, '&' | '|' | ';' | '(' | ')' | '`' | '\n'),
            }
            false
        })
        .map(|step| {
            step.split_whitespace()
                .map(|word| word.trim_matches(['"', '\'']))
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty())
}

/// The scripts in `names`, their `pre` and `post` scripts, and every script
/// they run by name.
fn scripts_run_by<'a>(names: impl Iterator<Item = &'a str>, scripts: &'a Scripts) -> Vec<&'a str> {
    let mut found: Vec<&str> = Vec::new();
    let mut pending: Vec<&str> = names.collect();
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
        for step in steps(command.unwrap_or_default()) {
            let Some(words) = script_names(&step) else {
                continue;
            };
            pending.extend(
                scripts
                    .keys()
                    .map(String::as_str)
                    .filter(|name| words.iter().any(|word| names_script(word, name))),
            );
        }
    }
    found
}

/// The words of `step` that can name package scripts, when it runs scripts.
fn script_names<'a>(step: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let at = step.iter().position(|word| {
        listed(PACKAGE_MANAGERS, word) || listed(SCRIPT_RUNNERS, word) || *word == "concurrently"
    })?;
    Some(&step[at + 1..])
}

/// `word` as `npm run`, `run-s` (`build:*`) or `concurrently` (`npm:x`) takes it.
fn names_script(word: &str, script: &str) -> bool {
    let word = word.strip_prefix("npm:").unwrap_or(word);
    match word.split_once('*') {
        Some((prefix, _)) => !prefix.is_empty() && script.starts_with(prefix),
        None => word == script || (word == "t" && script == "test"),
    }
}

/// What one command does.
fn effects(
    workspace: &Path,
    directory: &str,
    words: &[&str],
    scripts: &Scripts,
    compiled: bool,
) -> Vec<Effect> {
    let mut found = Vec::new();
    // `> file` writes that file, whatever the command is. `2>` and `>&` go to
    // the terminal or a log.
    let mut words = words;
    if let Some(at) = words.iter().position(|word| word.contains('>')) {
        let target = words[at].rsplit('>').next().unwrap_or_default();
        let target = if target.is_empty() {
            words.get(at + 1).copied().unwrap_or_default()
        } else {
            target
        };
        let logs = matches!(target, "&1" | "&2") || target.starts_with("/dev/");
        if !words[at].starts_with('2') && !logs {
            found.push(writes(literal(target).map_or(Reach::Anywhere, Reach::File)));
        }
        if at == 0 {
            found.push(Effect::Unknown(None));
        }
        words = &words[..at];
    }
    // Drop what only runs the rest of the line.
    loop {
        let Some(first) = words.first() else {
            return found;
        };
        let assigns = first.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && !name.starts_with('-') && !name.contains('/')
        });
        let wraps = listed(WRAPPERS, first) && words.len() > 1;
        if !assigns && !wraps {
            break;
        }
        words = &words[1..];
        while wraps && words.first().is_some_and(|word| word.starts_with('-')) {
            words = &words[1..];
        }
    }
    let first = words[0];
    if listed(SCRIPT_RUNNERS, first) {
        // What follows `--` changes the scripts it runs.
        found.extend(words.contains(&"--").then_some(Effect::Unknown(None)));
        return found;
    }
    if listed(PACKAGE_MANAGERS, first) {
        // Another package's script, whatever it is called here.
        // A last `-w` is the script's own watch option.
        let own = words.split(|word| *word == "--").next().unwrap_or(words);
        if own.iter().enumerate().any(|(at, word)| {
            let option = word.split('=').next().unwrap_or(word);
            listed(OTHER_PACKAGE_OPTIONS, option) && (word.len() > 2 || at + 1 < own.len())
        }) {
            found.push(Effect::Unknown(None));
            return found;
        }
        let mut rest = words[1..].iter().filter(|word| !word.starts_with('-'));
        let mut command = rest.next().copied().unwrap_or("install");
        let runs = matches!(command, "run" | "run-script" | "exec" | "x");
        if runs {
            command = rest.next().copied().unwrap_or_default();
        }
        // `bun build` is the bundler, whatever scripts there are.
        if first == "bun" && command == "build" && !runs {
            found.push(bundler_effect("bun", words, &["--outdir"], &["--outfile"]));
            return found;
        }
        // A named script is read by itself; other subcommands write no output.
        let known = scripts.keys().any(|name| names_script(command, name))
            || (!runs && listed(OUTPUTLESS_SUBCOMMANDS, command))
            || words.contains(&"--if-present");
        if known {
            found.extend(forwarded(workspace, directory, words, command, scripts));
            return found;
        }
        // `yarn tsc` runs the tool of that name.
        match words.iter().position(|word| *word == command) {
            Some(at) if !command.is_empty() => words = &words[at..],
            _ => {
                found.push(Effect::Unknown(None));
                return found;
            }
        }
    }
    // A script of the package's own is not the tool it is named after.
    let is_file = words[0].contains('/') && !words[0].contains("node_modules/");
    let tool = if is_file { "" } else { base_name(words[0]) };
    let arguments = &words[1..];
    let effect = match tool {
        "cd" => Some(Effect::ChangesDirectory),
        "tsc" | "tsgo" => compiler_effect(workspace, directory, arguments),
        "tshy" => Some(Effect::Tsc),
        "cp" | "copyfiles" | "cpx" | "cpy" | "ncp" => copy_effect(tool, arguments, compiled),
        "node" if tests_with_node(arguments) => None,
        "node" | "sh" | "bash" | "tsx" | "ts-node" | "deno" | "bun" => Some(Effect::Unknown(
            arguments
                .iter()
                .find(|word| !word.starts_with('-'))
                .map(ToString::to_string),
        )),
        _ if listed(HARMLESS, tool) => None,
        _ => match BUNDLERS.iter().find(|(name, _, _)| *name == tool) {
            Some(_) if serves(tool, arguments) => None,
            Some((_, directories, files)) => {
                Some(bundler_effect(tool, arguments, directories, files))
            }
            None => Some(Effect::Unknown(is_file.then(|| words[0].to_string()))),
        },
    };
    found.extend(effect);
    found
}

/// What the script `name` does with the arguments `words` passes on to it.
fn forwarded(
    workspace: &Path,
    directory: &str,
    words: &[&str],
    name: &str,
    scripts: &Scripts,
) -> Vec<Effect> {
    let passed = words.iter().skip_while(|word| **word != name).skip(1);
    let passed: Vec<&str> = passed.copied().filter(|word| *word != "--").collect();
    let body = scripts.get(name).and_then(serde_json::Value::as_str);
    let Some(body) = body.filter(|_| !passed.is_empty()) else {
        return Vec::new();
    };
    let mut others = scripts.clone();
    others.remove(name);
    let line = format!("{body} {}", passed.join(" "));
    steps(&line).last().map_or_else(Vec::new, |step| {
        effects(workspace, directory, &step, &others, true)
    })
}

/// `node --test`, as opposed to a script that takes `--test`.
fn tests_with_node(arguments: &[&str]) -> bool {
    let mut loads = false;
    let mut options = arguments.iter().take_while(|word| {
        let is_file = !loads && !word.starts_with('-') && word.contains(['/', '.']);
        loads = listed("-r --require --import --loader --experimental-loader", word);
        !is_file
    });
    options.any(|word| *word == "--test")
}

/// A development server writes no output.
fn serves(tool: &str, arguments: &[&str]) -> bool {
    match tool {
        "vite" => !arguments.contains(&"build"),
        "webpack" | "rspack" => arguments
            .first()
            .is_some_and(|word| matches!(*word, "serve" | "server" | "dev" | "s")),
        _ => false,
    }
}

fn bundler_effect(tool: &str, arguments: &[&str], directories: &[&str], files: &[&str]) -> Effect {
    let mut reaches = Vec::new();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let (option, value) = match word.split_once('=') {
            Some((option, value)) => (option, Some(value)),
            None => (*word, None),
        };
        let is_directory = directories.contains(&option);
        if !is_directory && !files.contains(&option) {
            continue;
        }
        let value = value.or_else(|| words.next().copied()).unwrap_or_default();
        reaches.push(match literal(value) {
            Some(path) if is_directory => Reach::Below(path),
            Some(path) => Reach::File(path),
            None => Reach::Anywhere,
        });
    }
    // A config file can add outputs of its own.
    let configured = arguments
        .iter()
        .any(|word| matches!(*word, "-c" | "--config") || word.starts_with("--config="));
    let reach = match reaches.as_slice() {
        [only] if !configured => only.clone(),
        _ => Reach::Anywhere,
    };
    Effect::Writes {
        bundler: tool != "wireit",
        reach,
    }
}

fn compiler_effect(workspace: &Path, directory: &str, arguments: &[&str]) -> Option<Effect> {
    let other = |reach| Some(writes(reach));
    let mut project = None;
    let mut named_project = false;
    let mut root_dir = None;
    let mut out_dir = None;
    let mut builds_references = false;
    let mut build_projects: Vec<String> = Vec::new();
    let mut words = arguments.iter().peekable();
    while let Some(word) = words.next() {
        // Compiler options are read in any case, with one dash or two.
        let mut option = word.to_ascii_lowercase();
        if option.starts_with('-') && !option.starts_with("--") && option.len() > 2 {
            option.insert(0, '-');
        }
        match option.as_str() {
            "--noemit" | "--emitdeclarationonly" => {
                words.next_if(|value| **value == "false")?;
            }
            "--version" | "--help" | "--init" | "--showconfig" | "-v" | "-h" => return None,
            // These change which file writes it, or alter inputs in ways ripr
            // does not model as a single layout.
            "--outfile" | "--composite" | "--allowjs" | "--checkjs" => {
                return other(Reach::Anywhere);
            }
            "--rootdir" => match words.next().and_then(|path| literal(path)) {
                Some(path) => root_dir = Some(path),
                None => return other(Reach::Anywhere),
            },
            "--outdir" => match words.next().and_then(|path| literal(path)) {
                Some(path) => out_dir = Some(path),
                None => return other(Reach::Anywhere),
            },
            "-b" | "--build" => builds_references = true,
            "-p" | "--project" => {
                let Some(name) = words.next().copied() else {
                    return other(Reach::Anywhere);
                };
                if literal(name).is_none() {
                    return other(Reach::Anywhere);
                }
                named_project = true;
                project = Some(normalize_project_file(name));
            }
            option if option.starts_with('-') => {}
            _ if builds_references => {
                let Some(path) = literal(word) else {
                    return other(Reach::Anywhere);
                };
                build_projects.push(if is_root_config(&path) {
                    "tsconfig.json".to_string()
                } else {
                    normalize_project_file(&path)
                });
            }
            // `tsc a.ts` reads no config.
            file if [".ts", ".tsx", ".mts", ".cts", ".js"]
                .iter()
                .any(|extension| file.ends_with(extension)) =>
            {
                return other(Reach::Anywhere);
            }
            _ => {}
        }
    }
    if !build_projects.is_empty() {
        if build_projects.len() > 1 {
            return other(Reach::Anywhere);
        }
        named_project = true;
        project = Some(build_projects[0].clone());
    }
    let project_path = project
        .clone()
        .unwrap_or_else(|| "tsconfig.json".to_string());
    if let Some(cli_root) = &root_dir {
        match project_root_dir(workspace, directory, &project_path) {
            Some(Some(configured)) if configured == *cli_root => {}
            _ => return other(Reach::Anywhere),
        }
    }
    if let Some(cli_out) = &out_dir {
        match project_out_dir(workspace, directory, &project_path) {
            Some(Some(configured)) if configured == *cli_out => {}
            // `tsc --outDir lib-esm` writes no JavaScript anywhere else.
            _ => return other(Reach::Below(cli_out.clone())),
        }
    }
    if named_project && project_layout_unreadable(workspace, directory, &project_path) {
        return Some(Effect::UnreadableProject);
    }
    match project_emits_javascript(workspace, directory, &project_path) {
        None => return other(Reach::Anywhere),
        Some(false) => return None,
        Some(true) => {}
    }
    if named_project || !build_projects.is_empty() || builds_references {
        match project_out_dir(workspace, directory, &project_path) {
            None | Some(None) => return other(Reach::Anywhere),
            Some(Some(_)) => {}
        }
        if project_builds_references(workspace, directory, &project_path) {
            return other(Reach::Anywhere);
        }
    }
    let target = TscTarget {
        out_dir: known_out_dir(workspace, directory, &project_path),
        project: project_path,
    };
    if named_project
        || !build_projects.is_empty()
        || out_dir.is_some()
        || root_dir.is_some()
        || project.as_deref() != Some("tsconfig.json")
    {
        return Some(Effect::TscTarget(target));
    }
    Some(Effect::Tsc)
}

fn known_out_dir(workspace: &Path, directory: &str, project_path: &str) -> Option<String> {
    match project_out_dir(workspace, directory, project_path) {
        Some(Some(out_dir)) => Some(out_dir),
        _ => None,
    }
}

fn target_covers(workspace: &Path, directory: &str, target: &TscTarget, joined: &str) -> bool {
    target
        .out_dir
        .as_deref()
        .is_some_and(|out_dir| out_dir_covers(out_dir, joined))
        || (target.out_dir.is_none()
            && known_out_dir(workspace, directory, &target.project)
                .as_deref()
                .is_some_and(|out_dir| out_dir_covers(out_dir, joined)))
}

fn out_dir_covers(out_dir: &str, joined: &str) -> bool {
    joined == out_dir || under(out_dir, joined).is_some() || under(joined, out_dir).is_some()
}

/// A copy of files that are not JavaScript changes nothing a test runs as
/// code. `cp x dist` writes `dist/x` once `tsc` made `dist`.
fn copy_effect(tool: &str, arguments: &[&str], compiled: bool) -> Option<Effect> {
    let paths: Vec<&str> = arguments
        .iter()
        .copied()
        .filter(|word| !word.starts_with('-') && word.parse::<u8>().is_err())
        .collect();
    let (target, sources) = paths.split_last()?;
    if arguments.iter().any(|word| {
        word.starts_with("--target")
            || (word.starts_with('-') && !word.starts_with("--") && word.contains('t'))
    }) {
        return Some(writes(Reach::Anywhere));
    }
    let is_data = |source: &&str| match base_name(source).rsplit_once('.') {
        Some((_, extension)) => source.ends_with(".d.ts") || listed(DATA_EXTENSIONS, extension),
        None => matches!(base_name(source), "LICENSE" | "README" | "CHANGELOG"),
    };
    if sources.iter().all(is_data) {
        return None;
    }
    let reach = match (literal(target), sources) {
        (Some(target), [_]) if strip_typescript_module_extension(&target) != target => {
            Reach::File(target)
        }
        (Some(target), [source])
            // `x/.`, and `x/` on macOS, copy what is in `x`.
            if tool == "cp"
                && compiled
                && literal(source).is_some()
                && !source.ends_with(['/', '.']) =>
        {
            Reach::Below(join(&target, base_name(source)))
        }
        (Some(target), _) => Reach::Below(target),
        (None, _) => Reach::Anywhere,
    };
    Some(writes(reach))
}

/// Whether the script file `path`, run by a test script, looks like a build.
/// The last command of a test script runs the tests, which name the build
/// directory too.
fn file_builds(workspace: &Path, path: &str, runs_tests: bool) -> bool {
    let Some(text) = script_text(workspace, path) else {
        return !runs_tests;
    };
    names_any(&text, &BUNDLERS.map(|tool| tool.0))
        || (!runs_tests && names_any(&text, &super::BUILD_DIRS))
}

fn script_text(workspace: &Path, path: &str) -> Option<String> {
    let mut extensions = ["", ".js", ".mjs", ".cjs", ".ts"].iter();
    extensions.find_map(|extension| {
        read_config_capped(workspace, &workspace.join(format!("{path}{extension}"))).ok()
    })
}

fn names_any(text: &str, names: &[&str]) -> bool {
    names.iter().any(|name| has_word(text, name))
}

/// `name` as a word of its own in `text`.
fn has_word(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let part =
            |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
        !part(text[..at].chars().next_back()) && !part(text[at + name.len()..].chars().next())
    })
}

/// `path` when the shell passes it on as written, less its quotes.
fn literal(path: &str) -> Option<String> {
    let path = path.replace(['"', '\''], "");
    (!path.is_empty() && !path.contains(['$', '*', '?', '{', '~', '\\']))
        .then(|| normalize_config_dir(&path))?
}

/// Whether a `-p` or `-b` argument names the package's own tsconfig.json.
fn is_root_config(argument: &str) -> bool {
    let argument = argument.strip_prefix("./").unwrap_or(argument);
    matches!(argument, "" | "." | "tsconfig.json")
}

fn base_name(word: &str) -> &str {
    word.rsplit_once('/').map_or(word, |(_, name)| name)
}
