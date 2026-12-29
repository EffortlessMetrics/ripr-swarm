//! Keeps the `RIPR_LIB_TEST_AREAS` gates of the `ripr` lib test modules in
//! step with their paths (#17707).
//!
//! The `ripr` lib-test rustc unit no longer fits a 15 GB session container.
//! `crates/ripr/build.rs` lets a local build compile only some test areas:
//! every out-of-line module file declared `#[cfg(test)] mod name;` (or with a
//! `#[path]`) under `crates/ripr/src` starts with
//!
//! ```text
//! #![cfg(not(ripr_lib_test_skip = "<area>"))]
//! ```
//!
//! Only a build with `RIPR_LIB_TEST_AREAS` set emits `ripr_lib_test_skip`,
//! for each area it leaves out, so every test compiles in ordinary builds. The area is the file's path below `src` as a module path, cut to
//! one segment (`lsp`, `output`), two under `analysis` (`analysis::diff`) and
//! three under `analysis::language` and `analysis::classify`.
//!
//! A shared helper that production `#[cfg(test)]` code, an inline test module
//! or another area uses is listed in `policy/lib-test-area-shared.txt` and
//! stays ungated. This check refuses a wrong gate, a gate on a file that is
//! not such a test module (it would drop production code from a partial
//! build), a stale shared entry, and a file that names a gated test module
//! some partial build leaves out while it keeps the file (#20172). Any other
//! missing gate is only a note. Such a file compiles whenever its parent
//! module does, so adding a test file need not block a concurrent PR.
//!
//! The hosted Perl step builds a partial library test on purpose (#20418). It
//! selects tests by the `perl` name filter, so this check also refuses a gated
//! module that would hide a Perl-named test in its own file or a descendant.
//! The source check follows written names, without expanding macros.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind, T};

use super::lib_test_area_uses::{file_uses, gated_uses, module_files};

const SOURCE_ROOT: &str = "crates/ripr/src/";
const SHARED_PATH: &str = "policy/lib-test-area-shared.txt";
const GATE_PREFIX: &str = "#![cfg(not(ripr_lib_test_skip = \"";
const GATE_SUFFIX: &str = "\"))]";

/// The gate line for `area`.
pub(crate) fn gate_line(area: &str) -> String {
    format!("{GATE_PREFIX}{area}{GATE_SUFFIX}")
}

/// The area named by a gate line, or `None` when the line is not a gate.
pub(crate) fn gate_area(line: &str) -> Option<&str> {
    line.strip_prefix(GATE_PREFIX)?.strip_suffix(GATE_SUFFIX)
}

/// The area of a test module file at `relative` (below `crates/ripr/src`).
pub(crate) fn area_for(relative: &str) -> String {
    let stem = relative.strip_suffix(".rs").unwrap_or(relative);
    let mut parts = stem.split('/').collect::<Vec<_>>();
    if parts.len() > 1 && parts.last() == Some(&"mod") {
        parts.pop();
    }
    let depth = match (parts.first().copied(), parts.get(1).copied()) {
        (Some("analysis"), Some("language" | "classify")) => 3,
        (Some("analysis"), _) => 2,
        _ => 1,
    };
    parts.truncate(depth);
    parts.join("::")
}

fn is_plain_test_cfg(attr: &ast::Attr) -> bool {
    let text = attr
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>();
    text == "#[cfg(test)]"
}

pub(super) fn path_attribute(module: &ast::Module) -> Option<String> {
    module.attrs().find_map(|attr| {
        let text = attr.syntax().text().to_string();
        let compact = text
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>();
        let value = compact.strip_prefix("#[path=\"")?.strip_suffix("\"]")?;
        Some(value.to_string())
    })
}

pub(super) fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// Candidate files (below `src`) for the `#[cfg(test)]` out-of-line modules
/// that `relative` declares outside any inline module. Each declaration
/// yields its `#[path]` target or both default spellings; the caller keeps
/// the ones that exist.
pub(crate) fn declared_test_module_files(relative: &str, file: &SourceFile) -> Vec<Vec<String>> {
    let (directory, file_name) = relative.rsplit_once('/').unwrap_or(("", relative));
    let owns_directory = matches!(file_name, "mod.rs" | "lib.rs" | "main.rs");
    let child_dir = if owns_directory {
        directory.to_string()
    } else {
        relative.strip_suffix(".rs").unwrap_or(relative).to_string()
    };
    let join = |dir: &str, name: &str| {
        if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        }
    };
    let mut declared = Vec::new();
    for module in file.syntax().descendants().filter_map(ast::Module::cast) {
        if module.item_list().is_some() || !module.attrs().any(|attr| is_plain_test_cfg(&attr)) {
            continue;
        }
        let nested = module
            .syntax()
            .ancestors()
            .skip(1)
            .filter_map(ast::Module::cast)
            .next()
            .is_some();
        if nested {
            continue;
        }
        let Some(name) = module.name().map(|name| name.text().to_string()) else {
            continue;
        };
        if let Some(path) = path_attribute(&module) {
            declared.push(vec![normalize(&join(directory, &path))]);
        } else {
            declared.push(vec![
                join(&child_dir, &format!("{name}.rs")),
                join(&child_dir, &format!("{name}/mod.rs")),
            ]);
        }
    }
    declared
}

fn parse(source: &str) -> Result<SourceFile, String> {
    let parse = SourceFile::parse(source, Edition::CURRENT);
    if !parse.errors().is_empty() {
        return Err(format!(
            "does not parse ({} syntax error(s)); the lib-test area check cannot read its modules",
            parse.errors().len()
        ));
    }
    Ok(parse.tree())
}

/// Violations and advisory notes for `sources` (path below `src` to text)
/// and the shared list.
#[derive(Debug, Default)]
pub(crate) struct AreaFindings {
    pub(crate) violations: Vec<String>,
    pub(crate) notes: Vec<String>,
    perl_areas: BTreeMap<String, String>,
}

/// Findings for `sources` (path below `src` to text) and the shared list.
pub(crate) fn area_findings(
    sources: &BTreeMap<String, String>,
    shared: &BTreeSet<String>,
) -> Result<AreaFindings, String> {
    let mut violations = Vec::new();
    let mut notes = Vec::new();
    let mut targets = BTreeSet::new();
    let mut uses = BTreeMap::new();
    let mut perl_files = BTreeSet::new();
    for (relative, text) in sources {
        match parse(text) {
            Ok(file) => {
                if text.contains(PERL_FILTER) && holds_perl_named_item(&file) {
                    perl_files.insert(relative.clone());
                }
                uses.insert(relative.clone(), file_uses(relative, &file));
                for candidates in declared_test_module_files(relative, &file) {
                    if let Some(found) = candidates.into_iter().find(|c| sources.contains_key(c)) {
                        targets.insert(found);
                    }
                }
            }
            Err(err) => violations.push(format!("{SOURCE_ROOT}{relative} {err}")),
        }
    }
    if targets.is_empty() {
        return Err(
            "lib-test area check found zero test module files; zero subjects is not a pass"
                .to_string(),
        );
    }
    // libtest uses the declared path, including #[path] mounts. An ungated
    // file still disappears if any enclosing test module is gated.
    let modules = module_files(&uses);
    let mut perl_areas = BTreeMap::new();
    for (path, file) in &modules {
        let Some(file) = file else { continue };
        if !perl_files.contains(file) && !path.iter().any(|part| part.contains(PERL_FILTER)) {
            continue;
        }
        for depth in 1..=path.len() {
            if let Some(Some(owner)) = modules.get(&path[..depth])
                && let Some(area) = sources
                    .get(owner)
                    .and_then(|source| source.lines().next())
                    .and_then(gate_area)
            {
                perl_areas
                    .entry(area.to_string())
                    .or_insert_with(|| file.clone());
            }
        }
    }
    for (relative, text) in sources {
        let first = text.lines().next().unwrap_or_default();
        let gated = gate_area(first);
        // Keep direct matches even when a module is absent from the map.
        if let Some(area) = gated
            && (relative.contains(PERL_FILTER) || perl_files.contains(relative))
        {
            perl_areas
                .entry(area.to_string())
                .or_insert_with(|| relative.clone());
        }
        let is_target = targets.contains(relative);
        let is_shared = shared.contains(relative);
        let path = format!("{SOURCE_ROOT}{relative}");
        match (is_target, is_shared, gated) {
            (true, false, Some(area)) if area == area_for(relative) => {}
            (true, false, Some(area)) => violations.push(format!(
                "{path} is gated to lib-test area `{area}` but its path makes it `{}`\n  reason: #17707: make the first line `{}`",
                area_for(relative),
                gate_line(&area_for(relative))
            )),
            // Without its own gate a test module follows its parent.
            (true, false, None) => notes.push(format!(
                "{path} has no lib-test area gate; add `{}` as its first line so RIPR_LIB_TEST_AREAS can leave it out of a low-memory build, or list it in {SHARED_PATH} if other areas use it",
                gate_line(&area_for(relative))
            )),
            (true, true, Some(_)) => violations.push(format!(
                "{path} is listed in {SHARED_PATH} but carries a lib-test area gate\n  reason: #17707: a shared helper must compile in every partial build; remove the gate line or the entry"
            )),
            (true, true, None) => {}
            (false, _, Some(_)) => violations.push(format!(
                "{path} carries a lib-test area gate but is not a `#[cfg(test)]` module file\n  reason: #17707: the gate would leave production code out of a partial build; remove the first line"
            )),
            (false, _, None) => {}
        }
    }
    for used in gated_uses(sources, &uses, &modules) {
        let area = &used.target_area;
        let user = &used.user;
        let repair = if targets.contains(user) && !shared.contains(user) && area_for(user) == *area
        {
            format!("add `{}` as its first line", gate_line(area))
        } else {
            format!(
                "remove the gate line of {SOURCE_ROOT}{0} and list {0} in {SHARED_PATH}, or stop using it there",
                used.target
            )
        };
        violations.push(format!(
            "{SOURCE_ROOT}{user} uses {SOURCE_ROOT}{}, which a partial build without the `{area}` tests leaves out\n  reason: #17707, #20172: {repair}; otherwise `RIPR_LIB_TEST_AREAS` builds do not compile",
            used.target
        ));
    }
    for entry in shared {
        if !targets.contains(entry) {
            violations.push(format!(
                "{SHARED_PATH} lists {entry}, which is not a `#[cfg(test)]` module file under {SOURCE_ROOT}\n  reason: #17707: remove the stale entry"
            ));
        }
    }
    Ok(AreaFindings {
        violations,
        notes,
        perl_areas,
    })
}

const PERL_WORKFLOW: &str = ".github/workflows/rust-test-shards.yml";
const PERL_AREAS_KEY: &str = "RIPR_LIB_TEST_AREAS:";
/// The name filter the hosted Perl step passes to the library test.
const PERL_FILTER: &str = "perl";

/// The areas the hosted Perl step compiles, from its one workflow line.
pub(crate) fn perl_step_areas(workflow: &str) -> Result<BTreeSet<String>, String> {
    let mut lines = workflow
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix(PERL_AREAS_KEY));
    let (Some(value), None) = (lines.next(), lines.next()) else {
        return Err(format!(
            "{PERL_WORKFLOW} must name the Perl step's areas on exactly one `{PERL_AREAS_KEY}` line"
        ));
    };
    let areas = value
        .split(',')
        .map(|area| area.trim().to_string())
        .filter(|area| !area.is_empty())
        .collect::<BTreeSet<_>>();
    if areas.is_empty() {
        return Err(format!("{PERL_WORKFLOW} names no area for the Perl step"));
    }
    Ok(areas)
}

/// Follow written function and module names, including those in macro
/// input. A helper can match too. Comments and strings are not declarations.
fn holds_perl_named_item(file: &SourceFile) -> bool {
    let mut declaration = false;
    for token in file
        .syntax()
        .descendants_with_tokens()
        .filter_map(|item| item.into_token())
    {
        if token.kind().is_trivia() {
            continue;
        }
        if declaration && token.kind() == SyntaxKind::IDENT && token.text().contains(PERL_FILTER) {
            return true;
        }
        declaration = matches!(token.kind(), T![fn] | T![mod]);
    }
    false
}

/// Violations for gated files whose Perl-named tests the hosted Perl step
/// would leave out, and for step areas that hold no such test.
pub(crate) fn perl_step_violations(
    needed: &BTreeMap<String, String>,
    selected: &BTreeSet<String>,
) -> Result<Vec<String>, String> {
    if needed.is_empty() {
        return Err(
            "lib-test area check found zero Perl-named tests; zero subjects is not a pass"
                .to_string(),
        );
    }
    let mut violations = needed
        .iter()
        .filter(|(area, _)| !selected.contains(*area))
        .map(|(area, relative)| {
            format!(
                "{SOURCE_ROOT}{relative} holds a test the `{PERL_FILTER}` filter selects, but the Perl step in {PERL_WORKFLOW} does not compile its area\n  reason: #20418: add `{area}` to the step's {PERL_AREAS_KEY} value, or the test stops running with `lang-perl`"
            )
        })
        .collect::<Vec<_>>();
    violations.extend(
        selected
            .iter()
            .filter(|area| !needed.contains_key(*area))
            .map(|area| {
                format!(
                    "{PERL_WORKFLOW} compiles lib-test area `{area}` for the Perl step, which holds no Perl-named test\n  reason: #20418: remove it from the step's {PERL_AREAS_KEY} value"
                )
            }),
    );
    Ok(violations)
}

fn read_shared() -> Result<BTreeSet<String>, String> {
    let mut shared = BTreeSet::new();
    for record in crate::read_pipe_records(SHARED_PATH, 2)? {
        if !shared.insert(record[0].clone()) {
            return Err(format!("{SHARED_PATH}: duplicate entry `{}`", record[0]));
        }
    }
    Ok(shared)
}

/// Violations for the tracked file set, for `check-architecture`.
pub(crate) fn violations(files: &[String]) -> Result<Vec<String>, String> {
    let shared = read_shared()?;
    let mut sources = BTreeMap::new();
    for file in files {
        let Some(relative) = file.strip_prefix(SOURCE_ROOT) else {
            continue;
        };
        if !relative.ends_with(".rs") {
            continue;
        }
        let text = crate::read_text_lossy(Path::new(file))?;
        sources.insert(relative.to_string(), text);
    }
    let findings = area_findings(&sources, &shared)?;
    for note in findings.notes.iter().take(5) {
        eprintln!("note: {note}");
    }
    if findings.notes.len() > 5 {
        eprintln!(
            "note: {} more lib test module files have no lib-test area gate (#17707)",
            findings.notes.len() - 5
        );
    }
    let workflow = crate::read_text_lossy(Path::new(PERL_WORKFLOW))?;
    let mut violations = findings.violations;
    violations.extend(perl_step_violations(
        &findings.perl_areas,
        &perl_step_areas(&workflow)?,
    )?);
    Ok(violations)
}

#[cfg(test)]
#[path = "lib_test_areas_tests.rs"]
mod tests;
