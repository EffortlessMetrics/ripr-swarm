//! What a package's scripts write, as far as their text shows it (#21707).
//!
//! `outDir` says where `tsc` would write, not who wrote the file a test loads.
//! A test is tied to a source only when every build step that can write the
//! file was read and is a plain `tsc` or `tshy` run. A command not known here,
//! or known to write output of its own choice, stands against that unless its
//! text names another place.

use super::{UnmappedCause, join, read_json, under};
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
    ("vite", &[], &[]),
    ("webpack", &[], &[]),
    ("wireit", &[], &[]),
];

/// Bundlers that write to `dist/` unless told otherwise. One counts even in a
/// script that no build script runs.
const LIBRARY_BUNDLERS: &str = "bunchee microbundle pkgroll rslib tsdown tsup unbuild";

/// Commands that write no JavaScript a test of the build could load.
const HARMLESS: &str = "api-extractor attw ava biome c8 cat changeset chmod cypress del del-cli dprint echo \
    eslint exit export false gh git husky jest karma knip lerna lint-staged ls madge mkdir \
    mkdirp mocha np nyc oxfmt oxlint playwright prettier printf publint pwd release-it \
    rimraf rm semantic-release set size-limit sleep sort-package-json standard tap tape \
    test true tsc-alias tsd tslint typedoc ubq uvu vitest wait-on xo yarn-deduplicate";

/// Commands that run the rest of their line.
const WRAPPERS: &str = "bunx c8 cross-env cross-env-shell env npx nyc pnpx shx time";

const PACKAGE_MANAGERS: &str = "bun npm pnpm yarn";
const SCRIPT_RUNNERS: &str = "npm-run-all npm-run-all2 run-p run-s";

/// Scripts that produce the package's output, besides those named `build…`.
const BUILD_SCRIPTS: &str = "compile dist install postinstall prepack prepare prepublish prepublishOnly pretest \
    transpile";

/// Package manager commands that write no build output of this package.
const OUTPUTLESS_SUBCOMMANDS: &str =
    "add audit ci config dedupe i install link pack publish test t version whoami";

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

/// Which commands that a package runs by itself can write build output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct BuildScripts {
    /// A build or test script runs `tsc` on the package's tsconfig.json.
    runs_tsc: bool,
    others: Vec<Writer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Effect {
    ChangesDirectory,
    /// `tsc` on the package's own tsconfig.json, or `tshy`.
    Tsc,
    Writes {
        bundler: bool,
        reach: Reach,
    },
    /// Not known here. Names the script file it runs, if it does.
    Unknown(Option<String>),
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
                    let (bundler, reach) = match effect {
                        Effect::ChangesDirectory => {
                            elsewhere = true;
                            continue;
                        }
                        Effect::Tsc if !elsewhere => {
                            compiled = true;
                            found.runs_tsc |= is_build || is_test;
                            continue;
                        }
                        Effect::Tsc => (false, Reach::Anywhere),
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
                        Effect::Unknown(_) => (false, Reach::Anywhere),
                    };
                    // What nothing runs counts where its text says that it
                    // writes, or when that is what the tool is for.
                    let library = words
                        .iter()
                        .any(|word| listed(LIBRARY_BUNDLERS, base_name(word)));
                    if !is_build && !is_test && reach == Reach::Anywhere && !(bundler && library) {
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

    /// Why `joined`, an import relative to the package, may not be what `tsc`
    /// (or, with `tshy`, tshy) wrote.
    pub(super) fn refusal(&self, joined: &str, tshy: bool) -> Option<UnmappedCause> {
        self.other(joined)
            // A `tshy` block in package.json is already the build's own word.
            .or_else(|| (!tshy && !self.runs_tsc).then_some(UnmappedCause::NotBuilt))
    }

    /// The bundler that builds `joined` in a package that never runs `tsc`.
    pub(super) fn bundled(&self, joined: &str) -> Option<UnmappedCause> {
        (!self.runs_tsc).then(|| self.writer(joined, true))?
    }

    /// The command that may have built `joined` where no config names it.
    pub(super) fn other(&self, joined: &str) -> Option<UnmappedCause> {
        self.writer(joined, false)
    }

    fn writer(&self, joined: &str, bundler: bool) -> Option<UnmappedCause> {
        let mut writers = self.others.iter();
        let found = writers.find(|writer| writer.reach.covers(joined) && writer.bundler >= bundler);
        found.map(|writer| UnmappedCause::OtherBuild {
            script: writer.script.clone(),
            tool: writer.shown.clone(),
        })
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
    command
        .split(move |c| {
            match quote {
                Some(open) if c == open => quote = None,
                Some(_) => {}
                None if matches!(c, '"' | '\'') => quote = Some(c),
                None => return matches!(c, '&' | '|' | ';' | '(' | ')' | '\n'),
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
        if !words[at].starts_with('2') {
            found.push(Effect::Writes {
                bundler: false,
                reach: literal(target).map_or(Reach::Anywhere, Reach::File),
            });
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
        return found;
    }
    if listed(PACKAGE_MANAGERS, first) {
        let mut rest = words[1..].iter().filter(|word| !word.starts_with('-'));
        let mut command = rest.next().copied().unwrap_or("install");
        let runs = matches!(command, "run" | "run-script" | "exec" | "x");
        if runs {
            command = rest.next().copied().unwrap_or_default();
        }
        // A named script is read by itself; other subcommands write no output.
        let known = scripts.keys().any(|name| names_script(command, name))
            || (!runs && listed(OUTPUTLESS_SUBCOMMANDS, command))
            || words.contains(&"--if-present");
        if known {
            return found;
        }
        if first == "bun" && command == "build" {
            found.push(bundler_effect("bun", words, &["--outdir"], &["--outfile"]));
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
    let tool = base_name(words[0]);
    let arguments = &words[1..];
    let effect = match tool {
        "cd" => Some(Effect::ChangesDirectory),
        "tsc" | "tsgo" => compiler_effect(workspace, directory, arguments),
        "tshy" => Some(Effect::Tsc),
        "cp" | "copyfiles" | "cpx" | "cpy" | "ncp" => copy_effect(tool, arguments, compiled),
        "node" if arguments.contains(&"--test") => None,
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
            None => Some(Effect::Unknown(
                words[0].contains('/').then(|| words[0].to_string()),
            )),
        },
    };
    found.extend(effect);
    found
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
    let other = |reach| {
        Some(Effect::Writes {
            bundler: false,
            reach,
        })
    };
    let mut project = None;
    let mut out_dir = None;
    let mut builds_references = false;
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
            "--rootdir" | "--outfile" => return other(Reach::Anywhere),
            "--outdir" => match words.next().and_then(|path| literal(path)) {
                Some(path) => out_dir = Some(path),
                None => return other(Reach::Anywhere),
            },
            "-b" | "--build" => builds_references = true,
            "-p" | "--project" => {
                project = words.next().filter(|name| !is_root_config(name)).copied();
            }
            option if option.starts_with('-') => {}
            _ if builds_references => {
                if !is_root_config(word) {
                    return other(Reach::Anywhere);
                }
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
    match (out_dir, project) {
        (Some(path), _) => other(Reach::Below(path)),
        (None, None) => Some(Effect::Tsc),
        (None, Some(project)) => project_effect(workspace, directory, project),
    }
}

/// `tsc -p other.json`, by what that file itself says.
fn project_effect(workspace: &Path, directory: &str, project: &str) -> Option<Effect> {
    let mut reach = Reach::Anywhere;
    if let Some(path) = literal(project) {
        let path = if path.ends_with(".json") {
            path
        } else {
            join(&path, "tsconfig.json")
        };
        let config = read_json(workspace, &join(directory, &path));
        if let Some(options) = config
            .as_ref()
            .and_then(|config| config.get("compilerOptions"))
        {
            let on = |name: &str| options.get(name) == Some(&serde_json::Value::Bool(true));
            if on("noEmit") || on("emitDeclarationOnly") {
                return None;
            }
            let home = path.rsplit_once('/').map_or("", |(home, _)| home);
            if let Some(out_dir) = options
                .get("outDir")
                .and_then(serde_json::Value::as_str)
                .and_then(normalize_config_dir)
            {
                reach = Reach::Below(join(home, &out_dir));
            }
        }
    }
    Some(Effect::Writes {
        bundler: false,
        reach,
    })
}

/// A copy of files that are not JavaScript changes nothing a test runs as
/// code. `cp x dist` writes `dist/x` once `tsc` made `dist`.
fn copy_effect(tool: &str, arguments: &[&str], compiled: bool) -> Option<Effect> {
    let paths: Vec<&str> = arguments
        .iter()
        .copied()
        .filter(|word| !word.starts_with('-'))
        .collect();
    let (target, sources) = paths.split_last()?;
    let is_data = |source: &&str| {
        base_name(source)
            .rsplit_once('.')
            .is_some_and(|(_, extension)| {
                source.ends_with(".d.ts") || listed(DATA_EXTENSIONS, extension)
            })
    };
    if sources.iter().all(is_data) {
        return None;
    }
    let reach = match (literal(target), sources) {
        (Some(target), [source]) if tool == "cp" && compiled && literal(source).is_some() => {
            Reach::Below(join(&target, base_name(source.trim_end_matches('/'))))
        }
        (Some(target), _) => Reach::Below(target),
        (None, _) => Reach::Anywhere,
    };
    Some(Effect::Writes {
        bundler: false,
        reach,
    })
}

/// Whether the script file `path`, run by a test script, looks like a build.
/// The last command of a test script runs the tests, which name the build
/// directory too.
fn file_builds(workspace: &Path, path: &str, runs_tests: bool) -> bool {
    let text = ["", ".js", ".mjs", ".cjs", ".ts"]
        .iter()
        .find_map(|extension| {
            let path = workspace.join(format!("{path}{extension}"));
            read_config_capped(workspace, &path).ok()
        });
    let Some(text) = text else {
        return !runs_tests;
    };
    BUNDLERS.iter().any(|(name, _, _)| has_word(&text, name))
        || (!runs_tests && super::BUILD_DIRS.iter().any(|name| has_word(&text, name)))
}

/// `name` as a word of its own in `text`.
fn has_word(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let part =
            |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
        !part(text[..at].chars().next_back()) && !part(text[at + name.len()..].chars().next())
    })
}

/// `path` when the shell passes it on as written.
fn literal(path: &str) -> Option<String> {
    (!path.is_empty() && !path.contains(['$', '*', '?', '{', '~', '`']))
        .then(|| normalize_config_dir(path))?
}

/// Whether a `-p` or `-b` argument names the package's own tsconfig.json.
fn is_root_config(argument: &str) -> bool {
    let argument = argument.strip_prefix("./").unwrap_or(argument);
    matches!(argument, "" | "." | "tsconfig.json")
}

fn base_name(word: &str) -> &str {
    word.rsplit_once('/').map_or(word, |(_, name)| name)
}
