//! Packages whose integration tests run the package's built program.
//!
//! Such a test names no function of the package: it starts the program and
//! compares what it prints. ripr does not follow a test into a program it
//! starts, so for code of that package "no test is seen calling this" is a
//! limit of ripr and not a gap. This module only finds the place where the
//! tests name the program; it credits no test and changes no class
//! (RIPR-SPEC-0166).

use crate::analysis::committed_source;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::cfg_predicates::attribute_test_build_availability;
use crate::analysis::rust_index::{self, RustIndex};
use crate::domain::{Finding, RelationReason, StaticLimitKind};
use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxNode, TextSize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The first place in a package's integration tests that names its program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProgramRun {
    file: PathBuf,
    line: usize,
}

/// The first place per package, keyed by package identity. Built once for an
/// index, so a finding costs a lookup and not a scan of every test file.
pub(super) type ProgramRuns = BTreeMap<String, ProgramRun>;

/// Finds, for each package with a known manifest, where a file of its own
/// `tests/` directory names a program Cargo built for that package. `package`
/// gives the identity of an indexed file's package, `<manifest>:<digest>`.
pub(super) fn program_runs<'a>(
    index: &'a RustIndex,
    root: &Path,
    package: impl Fn(&Path) -> Option<&'a str>,
) -> ProgramRuns {
    let mut runs = ProgramRuns::new();
    let mut packages: BTreeMap<&str, Package> = BTreeMap::new();
    let mut files: Vec<_> = index
        .files()
        .iter()
        .filter(|(file, facts)| {
            rust_index::is_test_file(file)
                && (facts.source.contains("CARGO_BIN_EXE_") || facts.source.contains("cargo_bin"))
        })
        .collect();
    files.sort_by_key(|(file, _)| *file);
    for (file, facts) in files {
        let Some((identity, directory)) =
            package(file).and_then(|identity| Some((identity, package_directory(identity)?)))
        else {
            continue;
        };
        if runs.contains_key(identity) {
            continue;
        }
        let package = packages
            .entry(identity)
            .or_insert_with(|| Package::read(root, directory));
        if is_built_with_the_tests(index, package, file)
            && let Some(line) = program_name_line(&facts.source, &package.programs)
        {
            let file = file.clone();
            runs.insert(identity.to_string(), ProgramRun { file, line });
        }
    }
    runs
}

/// The directory of a package's manifest, empty or with a `/` at its end.
fn package_directory(identity: &str) -> Option<&str> {
    let (directory, _) = identity.split_once("Cargo.toml:")?;
    (directory.is_empty() || directory.ends_with('/')).then_some(directory)
}

/// Whether every test build of `package` compiles `file` into
/// an integration test. `tests/a.rs` and `tests/a/main.rs` are tests of their
/// own. Another file below `tests/a/` belongs to `tests/a/main.rs`, or to a
/// test beside that directory that declares `mod a`; without either it is a
/// data file such as `tests/ui/input.rs`. A module on the way that only a `cfg`
/// build declares refuses the file. One whose declaration is not readable, such
/// as `automod::dir!`, does not.
fn is_built_with_the_tests(index: &RustIndex, package: &Package, file: &Path) -> bool {
    let tests = format!("{}tests/", package.directory);
    let below_tests = |file: &Path| {
        let path = file.display().to_string().replace('\\', "/");
        path.strip_prefix(&tests)
            .and_then(|path| path.strip_suffix(".rs"))
            .map(str::to_string)
    };
    let Some(module) = below_tests(file) else {
        return false;
    };
    let Some((folder, inner)) = module.split_once('/') else {
        return package.runs_test_target(&module);
    };
    let main = format!("{folder}/main");
    if module == main {
        return package.runs_test_target(&module);
    }
    let beside: Vec<_> = index
        .files()
        .iter()
        .filter_map(|(other, facts)| Some((below_tests(other)?, facts)))
        .collect();
    let main = beside.iter().find(|(path, _)| *path == main);
    let is_root = |path: &str| match main {
        Some((main, _)) => path == main,
        None => !path.contains('/') && package.runs_test_target(path),
    };
    // `None` when no file that may declare the module does so readably.
    let declared = |name: &str, below: bool| {
        beside
            .iter()
            .filter(|(path, _)| {
                is_root(path)
                    || (below && path.split_once('/').is_some_and(|(top, _)| top == folder))
            })
            .filter_map(|(_, facts)| declares_module(&facts.source, name))
            .reduce(|one, other| one || other)
    };
    let mounted = match main {
        Some((main, facts)) => {
            let file = SourceFile::parse(&facts.source, Edition::CURRENT).tree();
            package.runs_test_target(main) && is_built(file.syntax())
        }
        None => declared(folder, false) == Some(true),
    };
    mounted
        && inner
            .split('/')
            .filter(|name| *name != "mod")
            .all(|name| declared(name, true) != Some(false))
}

/// Whether `source` declares `mod name` where no `cfg` may remove it, or `None`
/// when it declares no such module.
fn declares_module(source: &str, name: &str) -> Option<bool> {
    if !source.contains(&format!("mod {name}")) && !source.contains(&format!("mod r#{name}")) {
        return None;
    }
    let file = SourceFile::parse(source, Edition::CURRENT).tree();
    file.syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| {
            module
                .name()
                .is_some_and(|own| own.text().trim_start_matches("r#") == name)
        })
        .map(|module| is_built(module.syntax()))
        .reduce(|one, other| one || other)
}

/// What a package's manifest and layout say about its programs and tests, read
/// from the same revision as the indexed sources.
struct Package<'a> {
    /// Empty, or with a `/` at its end.
    directory: &'a str,
    manifest: toml::Table,
    /// Its own name when it has a `src/main.rs`, the files and directories of
    /// `src/bin/`, and each `[[bin]]`.
    programs: BTreeSet<String>,
}

impl<'a> Package<'a> {
    fn read(root: &Path, directory: &'a str) -> Self {
        let manifest =
            committed_source::read_source_bytes(root, Path::new(&format!("{directory}Cargo.toml")))
                .ok()
                .flatten()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|text| text.parse::<toml::Table>().ok())
                .unwrap_or_default();
        let package = root.join(directory);
        let present =
            |file: &Path| committed_source::head_regular_file_present(root, file) == Some(true);
        let name = |table: &toml::Value| Some(table.get("name")?.as_str()?.to_string());
        let declared = manifest.get("bin").and_then(toml::Value::as_array);
        let mut programs: BTreeSet<String> =
            declared.into_iter().flatten().filter_map(name).collect();
        if present(&package.join("src/main.rs")) {
            programs.extend(manifest.get("package").and_then(name));
        }
        let entries = std::fs::read_dir(package.join("src/bin"));
        programs.extend(entries.into_iter().flatten().flatten().filter_map(|entry| {
            let path = entry.path();
            let source = path.extension().is_some_and(|extension| extension == "rs");
            let program = (source && present(&path)) || present(&path.join("main.rs"));
            program.then(|| Some(path.file_stem()?.to_str()?.to_string()))?
        }));
        Self {
            directory,
            manifest,
            programs,
        }
    }

    /// Whether a plain `cargo test` runs the test target at `module`, a path
    /// below `tests/` without its `.rs`.
    fn runs_test_target(&self, module: &str) -> bool {
        let path = format!("tests/{module}.rs");
        let name = module.strip_suffix("/main").unwrap_or(module);
        let targets = self.manifest.get("test").and_then(toml::Value::as_array);
        let declared = targets.into_iter().flatten().find(|target| {
            let text = |key: &str| target.get(key).and_then(toml::Value::as_str);
            text("path").map_or_else(|| text("name") == Some(name), |own| own == path)
        });
        let off = |value: Option<&toml::Value>| value.and_then(toml::Value::as_bool) == Some(false);
        match declared {
            Some(target) => {
                let features = target.get("required-features");
                !off(target.get("test"))
                    && features
                        .and_then(toml::Value::as_array)
                        .is_none_or(Vec::is_empty)
            }
            None => !off(self
                .manifest
                .get("package")
                .and_then(|package| package.get("autotests"))),
        }
    }
}

/// Names the limit on a finding whose tests ripr links by proximity only, or
/// not at all. The finding's own next step, written for a gap, is replaced.
pub(super) fn apply_limit(finding: &mut Finding, owner: &str, run: &ProgramRun) {
    let place = place(&run.file, run.line);
    // A test ripr links by name may still call the code in a way it can't read.
    let named = finding
        .related_tests
        .iter()
        .find(|test| {
            matches!(
                test.relation_reason,
                Some(RelationReason::WeakTokenSubstring | RelationReason::OwnerNamedTest)
            )
        })
        .map(|test| {
            let place = self::place(&test.file, test.line);
            format!(
                " Read `{}` ({place}) too: ripr links it by name only.",
                test.name
            )
        })
        .unwrap_or_default();
    finding.static_limit_kind = Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved);
    finding.evidence.push(format!(
        "The integration tests of this package name its built program ({place}). ripr does not follow a test into a program it starts, so it can't tell whether one of them reaches `{owner}`."
    ));
    super::replace_unresolved_reach_advice(
        finding,
        format!(
            "Check whether a test that runs the program ({place}) checks the changed behavior; ripr does not follow a test into a program it starts, so this limitation does not establish a missing test.{named}"
        ),
    );
}

fn place(file: &Path, line: usize) -> String {
    format!("{}:{line}", file.display().to_string().replace('\\', "/"))
}

/// Whether `file` is under a `src/` directory that no `tests/`, `examples/` or
/// `benches/` directory holds.
pub(super) fn is_library_or_program_source(file: &Path) -> bool {
    file.components()
        .rev()
        .filter_map(|component| component.as_os_str().to_str())
        .find(|part| matches!(*part, "src" | "tests" | "examples" | "benches"))
        == Some("src")
}

/// The line of the first code in `source` that names a program of the package:
/// `env!("CARGO_BIN_EXE_name")`, `cargo_bin!` or `cargo_bin_cmd!`, which
/// compile for the package's own programs only, or a `cargo_bin` call with the
/// name of one of its `own` programs. Code that a `cfg` may remove from the
/// test build names nothing.
fn program_name_line(source: &str, own: &BTreeSet<String>) -> Option<usize> {
    let places = program_name_places(source, Some(own));
    if places.is_empty() {
        return None;
    }
    let file = SourceFile::parse(source, Edition::CURRENT).tree();
    let at = places.into_iter().find(|at| is_built_at(&file, *at))?;
    Some(source.get(..at)?.matches('\n').count() + 1)
}

/// Where code, not a comment, a text or an import, names a built program, in
/// order. With `own`, a `cargo_bin` call counts only for one of those names.
/// Without, a helper whose name ends that way counts too, such as
/// `insta_cmd::get_cargo_bin`.
fn program_name_places(source: &str, own: Option<&BTreeSet<String>>) -> Vec<usize> {
    // Same byte offsets as `source`, with comments and texts blanked.
    let code = mask_comments_and_strings(source);
    let after_parenthesis = |at: usize| {
        code.get(at..)?.trim_start().strip_prefix('(')?;
        Some(
            source
                .get(at..)?
                .trim_start()
                .strip_prefix('(')?
                .trim_start(),
        )
    };
    let names_own = |argument: &str| {
        let Some(own) = own else {
            return true;
        };
        let literal = argument
            .strip_prefix('"')
            .and_then(|rest| rest.split_once('"'));
        literal.is_some_and(|(name, _)| own.contains(name))
            || (!own.is_empty() && argument.starts_with("env!(\"CARGO_PKG_NAME\")"))
    };
    let mut places: Vec<usize> = ["env!", "cargo_bin", "cargo_bin!", "cargo_bin_cmd!"]
        .iter()
        .flat_map(|name| code.match_indices(name))
        .filter(|(at, name)| {
            let before = code.get(..*at).and_then(|text| text.chars().next_back());
            let helper = own.is_none() && *name == "cargo_bin";
            (helper || !before.is_some_and(|c| c == '_' || c.is_alphanumeric()))
                && after_parenthesis(at + name.len()).is_some_and(|argument| match *name {
                    "env!" => argument.starts_with("\"CARGO_BIN_EXE_"),
                    "cargo_bin" => names_own(argument),
                    _ => true,
                })
        })
        .map(|(at, _)| at)
        .collect();
    places.sort_unstable();
    places
}

/// The tests, by file and first line, that start a built program from their own
/// body and are in every build of their package's integration tests. Built once
/// for an index, like [`ProgramRuns`].
pub(super) type AlwaysBuilt = BTreeSet<(PathBuf, usize)>;

pub(super) fn always_built_program_tests(index: &RustIndex, root: &Path) -> AlwaysBuilt {
    let mut packages: BTreeMap<&str, Package> = BTreeMap::new();
    let mut by_file: BTreeMap<&PathBuf, Vec<(usize, usize)>> = BTreeMap::new();
    for test in index.tests() {
        if rust_index::is_test_file(&test.file) && super::is_cargo_binary_invocation(&test.body) {
            by_file
                .entry(&test.file)
                .or_default()
                .push((test.start_line, test.end_line));
        }
    }
    let mut built = AlwaysBuilt::new();
    for (file, lines) in by_file {
        let directory = index
            .workspace_authority
            .as_ref()
            .and_then(|authority| authority.files.get(file))
            .filter(|authority| authority.valid)
            .and_then(|authority| package_directory(&authority.package_identity));
        let (Some(directory), Some(facts)) = (directory, index.files().get(file)) else {
            continue;
        };
        let package = packages
            .entry(directory)
            .or_insert_with(|| Package::read(root, directory));
        if !is_built_with_the_tests(index, package, file) {
            continue;
        }
        let source: &str = &facts.source;
        let tree = SourceFile::parse(source, Edition::CURRENT).tree();
        let places = program_name_places(source, None);
        built.extend(
            lines
                .into_iter()
                .filter(|(start, end)| {
                    is_built_at(&tree, first_code_on(source, *start))
                        && starts_program_when_built(&tree, source, &places, (*start, *end))
                })
                .map(|(start, _)| (file.clone(), start)),
        );
    }
    built
}

/// Whether a test on these lines names the program where no `cfg` may remove
/// that code. A test a macro writes may name it elsewhere, so none on the lines
/// refuses nothing.
fn starts_program_when_built(
    tree: &SourceFile,
    source: &str,
    places: &[usize],
    (start, end): (usize, usize),
) -> bool {
    let lines = line_start(source, start)..line_start(source, end + 1);
    let mut named = places.iter().filter(|at| lines.contains(*at)).peekable();
    named.peek().is_none() || named.any(|at| is_built_at(tree, *at))
}

fn line_start(source: &str, line: usize) -> usize {
    let before = source.split_inclusive('\n').take(line.saturating_sub(1));
    before.map(str::len).sum()
}

/// The offset of the first code on or after `line`.
fn first_code_on(source: &str, line: usize) -> usize {
    let start = line_start(source, line);
    let indent = source
        .get(start..)
        .map(|rest| rest.len() - rest.trim_start().len());
    start + indent.unwrap_or(0)
}

fn is_built_at(file: &SourceFile, at: usize) -> bool {
    TextSize::try_from(at)
        .ok()
        .filter(|at| file.syntax().text_range().contains(*at))
        .and_then(|at| file.syntax().token_at_offset(at).right_biased())
        .and_then(|token| token.parent())
        .is_some_and(|node| is_built(&node))
}

/// Whether no attribute on or around `node` may remove it from a test build.
fn is_built(node: &SyntaxNode) -> bool {
    let around = node.ancestors().filter_map(ast::AnyHasAttrs::cast);
    around
        .flat_map(|outer| outer.attrs().collect::<Vec<_>>())
        .all(|attr| {
            let text = attr.syntax().text().to_string();
            let path = text.trim_start_matches(|c: char| "#![".contains(c) || c.is_whitespace());
            !path.starts_with("cfg") || attribute_test_build_availability(&text) == Some(true)
        })
}
