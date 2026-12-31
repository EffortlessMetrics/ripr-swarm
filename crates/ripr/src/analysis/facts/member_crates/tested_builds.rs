//! Which test builds a project is known to run (#22553).
//!
//! A plain `cargo test` builds a package with its default features. The
//! project may run others too: `cargo test --all-features` in a workflow, a
//! `Makefile` or a `justfile`, or an alias in `.cargo/config.toml`. Only the
//! commands written there are read. A command this reader cannot place in full
//! (a target or name filter, a value it cannot resolve) counts for nothing.

use super::{
    MemberCrates, Package, implicit_dependency_features, lexical, nearest_owning_package_snapshot,
    parse_manifest, read_manifest, snapshot_root,
};
use crate::analysis::committed_source::{read_dir_at, read_source_bytes};
use crate::analysis::facts::{NON_HOST_TARGET_ATOMS, cfg_operands};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const WORKFLOWS: &str = ".github/workflows";
const MAX_WORKFLOWS: usize = 256;
const MAX_FILE_BYTES: usize = 1024 * 1024;
const COMMAND_FILES: [&str; 6] = [
    "Makefile",
    "makefile",
    "GNUmakefile",
    "justfile",
    "Justfile",
    ".justfile",
];
const CARGO_CONFIGS: [&str; 2] = [".cargo/config.toml", ".cargo/config"];

/// Every test command of the project, and the names that its Cargo
/// configuration passes to rustc with `--cfg`.
#[derive(Debug, Default)]
pub(super) struct ProjectBuilds {
    commands: Vec<TestCommand>,
    cfgs: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TestCommand {
    /// Root-relative; `None` when the file does not say it in plain words.
    directory: Option<PathBuf>,
    whole_workspace: bool,
    packages: Vec<String>,
    excluded: Vec<String>,
    all_features: bool,
    no_default_features: bool,
    features: Vec<String>,
    /// The `--cfg` names of the `RUSTFLAGS` the command runs under. Cargo then
    /// leaves out those of its configuration. `None` when nothing sets it.
    cfgs: Option<BTreeSet<String>>,
}

impl MemberCrates {
    /// Whether some known test build of the package owning `file` satisfies
    /// every one of `conditions` (`cfg(..)` texts): a plain `cargo test`, or
    /// one that a command of the project asks for. The answer holds the
    /// conditions a plain one does not settle; `None` when no build is known.
    /// A condition on the platform is left open: it holds on some machine.
    pub(crate) fn tested_build_with(
        &self,
        file: &Path,
        conditions: &BTreeSet<String>,
    ) -> Option<BTreeSet<String>> {
        let root = lexical(self.root.as_ref()?);
        let file = lexical(&root.join(file));
        let (package, _) = nearest_owning_package_snapshot(&root, file.parent()?, true)?;
        let value = |condition: &String, features: &_, cfgs: &_| {
            let predicate = condition.strip_prefix("cfg(")?.strip_suffix(')')?;
            evaluate(predicate, features, cfgs)
        };
        let holds = |features: &BTreeSet<String>, cfgs: &BTreeSet<String>| {
            conditions
                .iter()
                .all(|condition| value(condition, features, cfgs) != Some(false))
        };
        let defaults = self.package_features_from_seeds(&package, vec!["default".to_string()])?;
        let none = BTreeSet::new();
        let open = conditions
            .iter()
            .filter(|condition| value(condition, &defaults, &none) != Some(true))
            .cloned()
            .collect();
        if holds(&defaults, &none) {
            return Some(open);
        }
        let builds = self
            .project_builds
            .get_or_init(|| ProjectBuilds::read(&root).unwrap_or_default());
        let known = holds(&defaults, &builds.cfgs)
            || builds
                .commands
                .iter()
                .filter(|command| command.reaches(&root, &package))
                .filter_map(|command| {
                    let features =
                        self.package_features_from_seeds(&package, command.seeds(&package))?;
                    Some((features, command.cfgs.as_ref().unwrap_or(&builds.cfgs)))
                })
                .any(|(features, cfgs)| holds(&features, cfgs));
        known.then_some(open)
    }
}

/// `predicate` in a test build with `features` and `cfgs`; `None` when it
/// depends on the platform.
fn evaluate(predicate: &str, features: &BTreeSet<String>, cfgs: &BTreeSet<String>) -> Option<bool> {
    let predicate = predicate.trim();
    if let Some((name, operands)) = cfg_operands(predicate) {
        let mut values = operands
            .into_iter()
            .map(|operand| evaluate(operand, features, cfgs));
        return match name {
            "not" => return values.next()?.map(|value| !value),
            "all" => values.try_fold(Some(true), |all, value| match (all, value) {
                (_, Some(false)) => Err(Some(false)),
                (Some(true), Some(true)) => Ok(Some(true)),
                _ => Ok(None),
            }),
            "any" => values.try_fold(Some(false), |any, value| match (any, value) {
                (_, Some(true)) => Err(Some(true)),
                (Some(false), Some(false)) => Ok(Some(false)),
                _ => Ok(None),
            }),
            _ => return Some(false),
        }
        .unwrap_or_else(|settled| settled);
    }
    let (key, value) = match predicate.split_once('=') {
        Some((key, value)) => (key.trim(), Some(value.trim().trim_matches('"'))),
        None => (predicate, None),
    };
    match (key, value) {
        ("feature", Some(name)) => Some(features.contains(name)),
        ("test" | "debug_assertions", None) => Some(true),
        ("unix" | "windows", None) => None,
        // No native host is one of these, and a run for them is not read.
        (key, Some(value)) if NON_HOST_TARGET_ATOMS.contains(&(key, value)) => Some(false),
        (key, _) if key.starts_with("target_") => None,
        (key, None) => Some(cfgs.contains(key)),
        _ => Some(false),
    }
}

impl TestCommand {
    fn reaches(&self, root: &Path, package: &Package) -> bool {
        let named = |names: &[String]| {
            package
                .name()
                .is_some_and(|own| names.iter().any(|name| name == own))
        };
        if named(&self.excluded) {
            return false;
        }
        if self.whole_workspace {
            return true;
        }
        if !self.packages.is_empty() {
            return named(&self.packages);
        }
        let Some(directory) = self
            .directory
            .as_ref()
            .map(|directory| lexical(&root.join(directory)))
        else {
            return false;
        };
        directory == package.directory
            || package.directory.starts_with(&directory)
                && matches!(
                    read_manifest(root, &directory, true).map(|text| {
                        text.and_then(|text| parse_manifest(&text))
                            .is_some_and(|manifest| is_plain_virtual_workspace(&manifest))
                    }),
                    Ok(true)
                )
    }

    fn seeds(&self, package: &Package) -> Vec<String> {
        let mut seeds: Vec<String> = Vec::new();
        if !self.no_default_features {
            seeds.push("default".to_string());
        }
        for feature in &self.features {
            match feature.split_once('/') {
                None => seeds.push(feature.clone()),
                Some((owner, feature)) if Some(owner) == package.name() => {
                    seeds.push(feature.to_string());
                }
                Some(_) => {}
            }
        }
        if self.all_features
            && let Some(table) = package
                .manifest
                .get("features")
                .and_then(toml::Value::as_table)
        {
            seeds.extend(table.keys().cloned());
            seeds.extend(implicit_dependency_features(&package.manifest, table));
        }
        seeds
    }
}

/// A workspace root without a package of its own whose plain `cargo test`
/// runs every member.
fn is_plain_virtual_workspace(manifest: &toml::Table) -> bool {
    !manifest.contains_key("package")
        && manifest
            .get("workspace")
            .is_some_and(|workspace| workspace.get("default-members").is_none())
}

impl ProjectBuilds {
    fn read(root: &Path) -> Option<Self> {
        let read_root = snapshot_root(root)?;
        let text = |path: &Path| {
            let bytes = read_source_bytes(&read_root, path).ok()??;
            (bytes.len() <= MAX_FILE_BYTES)
                .then(|| String::from_utf8(bytes).ok())
                .flatten()
        };
        let mut builds = Self::default();
        let mut workflows: Vec<PathBuf> = read_dir_at(&read_root.join(WORKFLOWS))
            .into_iter()
            .flatten()
            .take(MAX_WORKFLOWS)
            .filter_map(Result::ok)
            .map(|entry| Path::new(WORKFLOWS).join(entry.file_name()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "yml" || extension == "yaml")
            })
            .collect();
        workflows.sort();
        for text in workflows.iter().filter_map(|path| text(path)) {
            builds.add_workflow(&text);
        }
        for text in COMMAND_FILES
            .iter()
            .filter_map(|path| text(Path::new(path)))
        {
            builds.add_makefile(&text);
        }
        for text in CARGO_CONFIGS
            .iter()
            .filter_map(|path| text(Path::new(path)))
        {
            builds.add_cargo_config(&text);
        }
        Some(builds)
    }

    /// A `Makefile` or a `justfile`. An `export` outside the recipes holds for
    /// all of them.
    fn add_makefile(&mut self, text: &str) {
        let exported = text
            .lines()
            .filter(|line| line.starts_with("export "))
            .filter_map(exported_cfgs)
            .next_back();
        self.add_commands(text, text, Some(PathBuf::new()), exported, false);
    }

    fn add_workflow(&mut self, text: &str) {
        let mut flags = WorkflowFlags::default();
        let steps = steps_of(text);
        // A default for every step of a job; which job is not read.
        let elsewhere = steps
            .first()
            .into_iter()
            .chain(steps.iter().filter(|step| step.contains("defaults:")))
            .any(|part| part.contains("working-directory:"));
        for step in &steps {
            let own = step.lines().find_map(|line| {
                line.trim_start()
                    .trim_start_matches("- ")
                    .strip_prefix("working-directory:")
            });
            let directory = match own {
                Some(path) => plain_path(path),
                None if elsewhere => None,
                None => Some(PathBuf::new()),
            };
            let Some(own) = flags.enter(step) else {
                continue;
            };
            self.add_commands(step, text, directory, own, true);
        }
    }

    fn add_cargo_config(&mut self, text: &str) {
        let Ok(config) = text.parse::<toml::Table>() else {
            return;
        };
        let targets = config.get("target").and_then(toml::Value::as_table);
        let flags = targets
            .into_iter()
            .flat_map(|targets| targets.values())
            .chain(config.get("build"))
            .filter_map(|table| table.get("rustflags"));
        for flags in flags {
            self.cfgs.extend(cfgs_of(&flags.to_string()));
        }
        let aliases = config.get("alias").and_then(toml::Value::as_table);
        for alias in aliases.into_iter().flat_map(|aliases| aliases.values()) {
            let words: Vec<String> = match alias {
                toml::Value::String(words) => {
                    words.split_whitespace().map(str::to_string).collect()
                }
                toml::Value::Array(words) => words
                    .iter()
                    .filter_map(|word| word.as_str().map(str::to_string))
                    .collect(),
                _ => continue,
            };
            self.commands
                .extend(TestCommand::parse(&words, Some(PathBuf::new())));
        }
    }

    /// The `cargo` commands of `part`, whose variables `file` sets. They run
    /// under `flags`, unless the command or an `export` before it says
    /// otherwise. With `one_shell`, an `export` holds for the lines after it.
    fn add_commands(
        &mut self,
        part: &str,
        file: &str,
        directory: Option<PathBuf>,
        flags: Option<BTreeSet<String>>,
        one_shell: bool,
    ) {
        let mut shell_flags = flags.clone();
        for line in part.replace("\\\n", " ").lines() {
            if is_comment(line) {
                continue;
            }
            let line = line.trim_start().trim_start_matches("- ");
            if line.starts_with("name:") {
                continue;
            }
            let mut directory = directory.clone();
            if !one_shell {
                shell_flags.clone_from(&flags);
            }
            for command in line.split(['&', ';', '|']) {
                let words = words_of(command, file);
                if words.iter().any(|word| word == "export") {
                    let set = words.iter().rev().find_map(|word| assigned_cfgs(word));
                    shell_flags = set.or(shell_flags);
                    continue;
                }
                if words.first().is_some_and(|word| word == "cd") {
                    directory = None;
                }
                let Some(at) = words
                    .iter()
                    .position(|word| matches!(word.as_str(), "cargo" | "cross"))
                else {
                    continue;
                };
                if words[..at].iter().any(|word| word.contains("echo")) {
                    continue;
                }
                let own = words[..at]
                    .iter()
                    .rev()
                    .find_map(|word| assigned_cfgs(word));
                let command = TestCommand::parse(&words[at + 1..], directory.clone());
                self.commands.extend(command.map(|command| TestCommand {
                    cfgs: own.or_else(|| shell_flags.clone()),
                    ..command
                }));
            }
        }
    }
}

/// The `RUSTFLAGS` that hold for a workflow, for its current job and for one
/// step, and whether `if: false` turns that job off.
#[derive(Default)]
struct WorkflowFlags {
    workflow: Option<BTreeSet<String>>,
    job: Option<BTreeSet<String>>,
    job_is_off: bool,
}

impl WorkflowFlags {
    /// The flags of the commands in `part`, `None` for a part that never runs.
    /// What stands to the left of the
    /// step's own keys belongs to the job after it.
    fn enter(&mut self, part: &str) -> Option<Option<BTreeSet<String>>> {
        let indent = |line: &str| line.len() - line.trim_start().len();
        let step = part
            .lines()
            .next()
            .filter(|line| line.trim_start().starts_with("- "))
            .map(indent);
        let mut own = None;
        let mut off = self.job_is_off;
        let mut after = Vec::new();
        for line in part.lines().filter(|line| !is_comment(line)) {
            if line.trim().is_empty() {
                continue;
            }
            if step.is_some_and(|step| after.is_empty() && indent(line) >= step) {
                own = keyed_cfgs(line).or(own);
                off |= is_if_false(line);
            } else {
                after.push(line);
            }
        }
        let answer = own
            .or_else(|| self.job.clone())
            .or_else(|| self.workflow.clone());
        for line in after {
            if indent(line) == 2 && line.trim_end().ends_with(':') {
                self.job = None;
                self.job_is_off = false;
            }
            self.job_is_off |= is_if_false(line);
            match keyed_cfgs(line) {
                Some(cfgs) if indent(line) <= 2 => self.workflow = Some(cfgs),
                Some(cfgs) => self.job = Some(cfgs),
                None => {}
            }
        }
        (!off).then_some(answer)
    }
}

/// `if: false`, the key of a step or a job that is switched off.
fn is_if_false(line: &str) -> bool {
    line.trim_start()
        .trim_start_matches("- ")
        .strip_prefix("if:")
        .is_some_and(|value| matches!(value.trim(), "false" | "${{ false }}"))
}

/// The names after `--cfg` in a flag list or a `rustflags` array.
fn cfgs_of(flags: &str) -> BTreeSet<String> {
    let flags = flags.replace(['"', '\'', ',', '[', ']', '=', '\\'], " ");
    let mut words = flags.split_whitespace();
    let mut cfgs = BTreeSet::new();
    while words.any(|word| word == "--cfg") {
        cfgs.extend(words.clone().next().map(str::to_string));
    }
    cfgs
}

/// Whether Cargo passes the variable `name` to rustc for a test build
/// (`RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS`); `RUSTDOCFLAGS` is for `rustdoc`.
fn sets_rustc_flags(name: &str) -> bool {
    name == "RUSTFLAGS" || name.starts_with("CARGO_") && name.ends_with("_RUSTFLAGS")
}

/// `RUSTFLAGS: --cfg name`, a key of a workflow.
fn keyed_cfgs(line: &str) -> Option<BTreeSet<String>> {
    let (key, value) = line.trim_start().trim_start_matches("- ").split_once(':')?;
    sets_rustc_flags(key.trim().trim_matches(['"', '\''])).then(|| cfgs_of(value))
}

/// `RUSTFLAGS=--cfg name`, one word of a command.
fn assigned_cfgs(word: &str) -> Option<BTreeSet<String>> {
    let (name, value) = word.split_once('=')?;
    sets_rustc_flags(name.trim_start_matches('@')).then(|| cfgs_of(value))
}

/// `export RUSTFLAGS := --cfg name`, a line of a `Makefile` or a `justfile`.
fn exported_cfgs(line: &str) -> Option<BTreeSet<String>> {
    let (name, value) = line.strip_prefix("export ")?.split_once('=')?;
    sets_rustc_flags(name.trim_end_matches([':', '?', '+', ' ']).trim()).then(|| cfgs_of(value))
}

/// Whether the words after `--` leave every test selected.
fn selects_every_test(harness: &[String]) -> bool {
    let mut words = harness.iter().map(String::as_str);
    while let Some(word) = words.next() {
        let (flag, value) = match word.split_once('=') {
            Some((flag, _)) => (flag, true),
            None => (word, false),
        };
        match flag {
            "--test-threads" | "--color" | "--format" | "--logfile" | "--shuffle-seed" | "-Z" => {
                if !value && words.next().is_none() {
                    return false;
                }
            }
            "--nocapture" | "--no-capture" | "--show-output" | "--include-ignored" | "--quiet"
            | "-q" | "--report-time" | "--ensure-time" | "--shuffle" => {}
            _ => return false,
        }
    }
    true
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// The parts of a workflow: what comes before its first step, then each list
/// item that opens with a key (`- run: ..`).
fn steps_of(text: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    for line in text.lines() {
        let opens = line.trim_start().strip_prefix("- ").is_some_and(|item| {
            item.split_once(':').is_some_and(|(key, _)| {
                !key.is_empty() && key.chars().all(|ch| ch.is_ascii_lowercase() || ch == '-')
            })
        });
        if opens {
            parts.push(String::new());
        }
        if let Some(part) = parts.last_mut() {
            part.push_str(line);
            part.push('\n');
        }
    }
    parts
}

fn plain_path(text: &str) -> Option<PathBuf> {
    let text = text.trim().trim_matches(['"', '\'']);
    (!text.is_empty() && !text.contains(['$', '`', '~']) && !text.starts_with('/'))
        .then(|| PathBuf::from(text))
}

/// The words of a shell command, a quoted text being one word. A variable the
/// same file sets once to a plain value is replaced by it.
fn words_of(command: &str, file: &str) -> Vec<String> {
    let mut command = command.replace("${{ ", "${{").replace(" }}", "}}");
    if command.contains('$') {
        for (name, value) in set_once(file) {
            for spelled in [
                format!("${{{{env.{name}}}}}"),
                format!("${{{name}}}"),
                format!("$({name})"),
                format!("{{{{{name}}}}}"),
                format!("${name}"),
            ] {
                command = command.replace(&spelled, &value);
            }
        }
    }
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    for ch in command.chars() {
        match quote {
            Some(open) if ch == open => quote = None,
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(ch),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// `NAME: value`, `NAME = value` and `NAME := value` lines whose name is in
/// capitals, longest name first. A name set to two values is left out.
fn set_once(file: &str) -> Vec<(String, String)> {
    let mut values = std::collections::BTreeMap::<&str, Option<&str>>::new();
    for line in file.lines().filter(|line| !is_comment(line)) {
        let Some((name, value)) = line.split_once([':', '=']) else {
            continue;
        };
        let name = name.trim().trim_end_matches(['?', '+']);
        let value = value
            .trim_start_matches('=')
            .trim()
            .trim_matches(['"', '\'']);
        let is_name = name.starts_with(|ch: char| ch.is_ascii_uppercase())
            && name
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_');
        if is_name {
            values
                .entry(name)
                .and_modify(|known| *known = known.filter(|known| *known == value))
                .or_insert((!value.contains('$')).then_some(value));
        }
    }
    let mut set: Vec<_> = values
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_string(), value?.to_string())))
        .collect();
    set.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    set
}

impl TestCommand {
    /// The command whose words after `cargo` are `words`, when it runs every
    /// unit and integration test of the packages it selects.
    fn parse(words: &[String], directory: Option<PathBuf>) -> Option<Self> {
        let mut command = Self {
            directory,
            ..Self::default()
        };
        let mut runs = false;
        let mut parts = words.splitn(2, |word| word == "--");
        let words = parts.next()?;
        if !selects_every_test(parts.next().unwrap_or_default()) {
            return None;
        }
        let mut words = words.iter().map(String::as_str);
        while let Some(word) = words.next() {
            if word.starts_with('+') && !runs {
                continue;
            }
            let (flag, mut value) = match word.split_once('=') {
                Some((flag, value)) if flag.starts_with('-') => (flag, Some(value)),
                _ => (word, None),
            };
            let mut value = || value.take().or_else(|| words.next());
            match flag {
                "test" | "t" | "nextest" | "run" if !runs || flag == "run" => {
                    // `cargo run` runs the program, not its tests.
                    if flag == "run" && !runs {
                        return None;
                    }
                    runs = true;
                }
                "hack" if !runs => {}
                "--workspace" | "--all" => command.whole_workspace = true,
                "--all-features" | "--each-feature" | "--feature-powerset" => {
                    command.all_features = true;
                }
                "--no-default-features" => command.no_default_features = true,
                "--features" | "-F" => command.features.extend(
                    value()?
                        .split([',', ' '])
                        .filter(|name| !name.is_empty())
                        .map(str::to_string),
                ),
                "-p" | "--package" => command.packages.push(value()?.to_string()),
                "--exclude" => command.excluded.push(value()?.to_string()),
                "--manifest-path" => {
                    command.directory =
                        plain_path(value()?).and_then(|path| path.parent().map(Path::to_path_buf));
                }
                "--target" | "--target-dir" | "--profile" | "--cargo-profile" | "--color"
                | "--jobs" | "-j" | "--message-format" | "--config" | "--retries" | "-Z" => {
                    value()?;
                }
                "--locked" | "--frozen" | "--offline" | "--release" | "-r" | "--verbose" | "-v"
                | "-vv" | "--quiet" | "-q" | "--no-fail-fast" | "--all-targets" | "--tests"
                | "--no-private" | "--ignore-private" | "--keep-going" => {}
                _ => return None,
            }
        }
        let known = command
            .features
            .iter()
            .chain(&command.packages)
            .chain(&command.excluded)
            .all(|name| !name.contains(['$', '{', '*']));
        (runs && known).then_some(command)
    }
}

#[cfg(test)]
mod tests;
