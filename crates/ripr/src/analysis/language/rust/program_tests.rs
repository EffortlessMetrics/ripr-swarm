//! Packages whose integration tests run the package's built program.
//!
//! Such a test names no function of the package: it starts the program and
//! compares what it prints. ripr does not follow a test into a program it
//! starts, so for code of that package "no test is seen calling this" is a
//! limit of ripr and not a gap. This module only finds the place where the
//! tests name the program; it credits no test and changes no class
//! (RIPR-SPEC-0166).

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::TestFact;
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
    root: Option<&Path>,
    package: impl Fn(&Path) -> Option<&'a str>,
) -> ProgramRuns {
    let mut runs = ProgramRuns::new();
    let mut programs: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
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
        if runs.contains_key(identity) || !is_built_with_the_tests(index, directory, file) {
            continue;
        }
        let own = programs.entry(identity).or_insert_with(|| {
            root.map_or_else(BTreeSet::new, |root| own_programs(root, directory))
        });
        if let Some(line) = program_name_line(&facts.source, own) {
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

/// Whether every test build of the package in `directory` compiles `file` into
/// an integration test: `tests/a.rs`, `tests/a/main.rs`, or a module that such
/// a file declares where no `cfg` may remove it. A data file such as
/// `tests/ui/input.rs` is not compiled.
fn is_built_with_the_tests(index: &RustIndex, directory: &str, file: &Path) -> bool {
    let path = file.display().to_string().replace('\\', "/");
    path.strip_prefix(directory)
        .and_then(|path| path.strip_prefix("tests/")?.strip_suffix(".rs"))
        .is_some_and(|module| is_mounted(index, &format!("{directory}tests/"), module))
}

/// `module` is a path below `tests`, without its `.rs`.
fn is_mounted(index: &RustIndex, tests: &str, module: &str) -> bool {
    let Some((folder, name)) = module.rsplit_once('/') else {
        return true;
    };
    let (parent, name) = match name {
        "main" if !folder.contains('/') => return true,
        "mod" => folder.rsplit_once('/').unwrap_or(("", folder)),
        _ => (folder, name),
    };
    let declares = |declarer: &str| {
        let declarer_file = PathBuf::from(format!("{tests}{declarer}.rs"));
        let facts = index.files().get(&declarer_file);
        facts.is_some_and(|facts| declares_module(&facts.source, name))
            && is_mounted(index, tests, declarer)
    };
    if !parent.is_empty() {
        let inside = ["main", "mod"].map(|file| format!("{parent}/{file}"));
        return inside.iter().any(|file| declares(file)) || declares(parent);
    }
    index.files().iter().any(|(file, _)| {
        let file = file.display().to_string().replace('\\', "/");
        file.strip_prefix(tests)
            .and_then(|file| file.strip_suffix(".rs"))
            .is_some_and(|file| !file.contains('/') && declares(file))
    })
}

/// Whether `source` declares `mod name` where no `cfg` may remove it.
fn declares_module(source: &str, name: &str) -> bool {
    if !source.contains(name) || !source.contains("mod") {
        return false;
    }
    let file = SourceFile::parse(source, Edition::CURRENT).tree();
    file.syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .any(|module| {
            module
                .name()
                .is_some_and(|own| own.text().trim_start_matches("r#") == name)
                && is_built(module.syntax())
        })
}

/// The names of the programs a package builds: its own name when it has a
/// `src/main.rs`, the files and directories of `src/bin/`, and each `[[bin]]`.
fn own_programs(root: &Path, directory: &str) -> BTreeSet<String> {
    let package = root.join(directory);
    let manifest = crate::bounded_input::read_repository_file_bytes(&package.join("Cargo.toml"))
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| text.parse::<toml::Table>().ok())
        .unwrap_or_default();
    let name = |table: &toml::Value| Some(table.get("name")?.as_str()?.to_string());
    let declared = manifest.get("bin").and_then(toml::Value::as_array);
    let mut names: BTreeSet<String> = declared.into_iter().flatten().filter_map(name).collect();
    if package.join("src/main.rs").is_file() {
        names.extend(manifest.get("package").and_then(name));
    }
    let entries = std::fs::read_dir(package.join("src/bin"));
    names.extend(entries.into_iter().flatten().flatten().filter_map(|entry| {
        let path = entry.path();
        let program = path.extension().is_some_and(|extension| extension == "rs")
            || path.join("main.rs").is_file();
        program.then(|| Some(path.file_stem()?.to_str()?.to_string()))?
    }));
    names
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
            !before.is_some_and(|c| c == '_' || c.is_alphanumeric())
                && after_parenthesis(at + name.len()).is_some_and(|argument| match *name {
                    "env!" => argument.starts_with("\"CARGO_BIN_EXE_"),
                    "cargo_bin" => names_own(argument),
                    _ => true,
                })
        })
        .map(|(at, _)| at)
        .collect();
    if places.is_empty() {
        return None;
    }
    places.sort_unstable();
    let file = SourceFile::parse(source, Edition::CURRENT).tree();
    let at = places.into_iter().find(|at| is_built_at(&file, *at))?;
    Some(source.get(..at)?.matches('\n').count() + 1)
}

/// Whether `test` is in every build of its package's integration tests.
pub(super) fn is_always_built(index: &RustIndex, test: &TestFact) -> bool {
    let authority = index.workspace_authority.as_ref();
    let directory = authority
        .and_then(|authority| authority.files.get(&test.file))
        .filter(|authority| authority.valid)
        .and_then(|authority| package_directory(&authority.package_identity));
    let (Some(directory), Some(facts)) = (directory, index.files().get(&test.file)) else {
        return false;
    };
    let source: &str = &facts.source;
    let before = source
        .split_inclusive('\n')
        .take(test.start_line.saturating_sub(1));
    let start: usize = before.map(str::len).sum();
    let indent = source
        .get(start..)
        .map_or(0, |rest| rest.len() - rest.trim_start().len());
    is_built_with_the_tests(index, directory, &test.file)
        && is_built_at(
            &SourceFile::parse(source, Edition::CURRENT).tree(),
            start + indent,
        )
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
