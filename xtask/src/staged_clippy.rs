//! Staged `ripr` Clippy for local `precommit` on memory-constrained hosts
//! (#14201).
//!
//! `cargo clippy -p ripr --all-targets` checks the `ripr` lib-test unit
//! whole. On a 4-core, 15 GB host that one `clippy-driver` reached 13.0 GB and
//! was stopped by the memory limit (main `8d8c9cb1`), so `precommit` could not
//! finish there. The lib test modules carry `RIPR_LIB_TEST_AREAS` gates
//! (#17707): with `ripr_lib_test_skip = "<area>"` set, an area's test files
//! leave the unit.
//!
//! On such a host `precommit` lints the same compiler units in stages:
//!
//! 1. every `ripr` target except the lib-test unit, in two Cargo calls;
//! 2. the lib-test unit once per area group, each pass skipping the other
//!    groups' areas. A gated test file and the modules below it are linted
//!    in exactly one pass and every other file in all of them.
//!
//! A gate may also name one default feature beside its area. An area with a
//! file that stays in the unit and relaxes its lints while the area is
//! skipped (the dormant Go parser) is never skipped: a pass that skipped it
//! would be silent about that file's dead code and about everything only
//! that code reaches. Its test files are linted in every pass.
//!
//! A pass does not see the other groups' tests, so `dead_code`,
//! `unused_imports` and `unused_macros` can fire there for an item only those
//! tests use. What the whole unit uses is the union of what the passes use,
//! so such a finding is set aside only when another pass that compiled the
//! file shows the place in use: it stays silent about it and flags nothing
//! that holds it (rustc reports an unused item once and says nothing about
//! its fields, variants, trait items or nested items). A finding on an item
//! declared inside a body, made by a macro call inside a body, or below a
//! `_`-named owner always stays, and code a macro made counts only for
//! passes that hold the macro call. A finding this rule cannot settle
//! fails the run. Any other failure of any pass fails the run, as does
//! anything this module cannot read with certainty, including a pass whose
//! compiler was stopped early.
//!
//! The rule rests on how rustc reports the three lints, which three reviews
//! each corrected. It is a local shift-left check, not the authority: hosted
//! qualification lints the whole unit and decides. Known not covered:
//!
//! - a lint or error that needs test files of two groups in one unit to
//!   fire at all, such as an `#[expect]` of a usage lint that each pass
//!   fulfils and the whole unit does not;
//! - one ungated file mounted both below a gated module and elsewhere;
//! - a module below a gated file that a `#[path]` places outside the gated
//!   file's module directory, when something else reads it with `include_str!`.
//!
//! It errs toward failing. Known to fail on a tree the whole unit accepts: a
//! Cargo configuration file that sets `build.target` (the pass file lists are
//! not found), and a method whose `impl` names a type sharing its name with
//! an unrelated type another pass flags. The opt-out covers both.

use std::collections::{BTreeMap, BTreeSet};

use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind, TextSize, ast};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

/// How many lib-test passes a staged lint makes. Measured on main
/// `972b00d5` (4 CPUs, 15 GB): no gated area 9.1 GB, four groups 10.0 to
/// 10.6 GB each, two groups 10.6 and 12.3 GB, the whole unit 13.0 GB.
pub(crate) const LIB_TEST_GROUPS: usize = 4;

/// Set (to anything but `0`) to lint the lib-test unit whole on a low-memory host.
pub(crate) const WHOLE_UNIT_VARIABLE: &str = "RIPR_PRECOMMIT_WHOLE_CLIPPY";

const SOURCE_ROOT: &str = "crates/ripr/src";

/// Lints whose result depends on which other modules the unit holds. The
/// crate allows the same three under `ripr_lib_tests` for partial builds.
const USAGE_LINTS: [&str; 3] = ["dead_code", "unused_imports", "unused_macros"];

/// The staged lint of one host: the area groups and where Cargo writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// Literal integration roots Cargo selects by default, including suites.
    pub(crate) integration_tests: Vec<String>,
    /// Disjoint area groups; together they hold every gated area.
    pub(crate) groups: Vec<Vec<String>>,
    /// Every gated file, as a path from the repository root, with its area.
    pub(crate) gates: BTreeMap<String, String>,
    /// Cargo's target directory, for the unit's dependency file.
    pub(crate) target_dir: PathBuf,
}

/// Cargo metadata omits `bench`. A test or example with `bench = true`
/// has a harness under `--all-targets` even when `test = false`. Refuse
/// that shape and account for every explicit integration opt-out by name.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Manifest {
    test: Vec<Declaration>,
    example: Vec<Declaration>,
}

#[derive(serde::Deserialize)]
struct Declaration {
    name: String,
    test: Option<bool>,
    bench: Option<bool>,
}

/// A wildcard reselects suite members as standalone programs. `--tests`
/// also selects the whole lib-test unit. Instead, pass Cargo each enabled
/// test by name. Never guess whether required features are enabled.
fn integration_tests(targets: &[Value], manifest: &str) -> Option<Vec<String>> {
    let manifest: Manifest = toml::from_str(manifest).ok()?;
    if manifest
        .test
        .iter()
        .chain(&manifest.example)
        .any(|decl| decl.bench == Some(true))
    {
        return None;
    }
    let mut declared = BTreeMap::new();
    for test in &manifest.test {
        if declared
            .insert(test.name.as_str(), test.test.unwrap_or(true))
            .is_some()
        {
            return None;
        }
    }
    let mut lib = false;
    let mut bin = false;
    let mut seen = BTreeSet::new();
    let mut tests = Vec::new();
    for target in targets {
        let [kind] = target["kind"].as_array()?.as_slice() else {
            return None;
        };
        let kind = kind.as_str()?;
        let name = target["name"].as_str()?;
        if name.is_empty()
            || !seen.insert((kind, name))
            || target.get("required-features").is_some()
        {
            return None;
        }
        match (kind, target["test"].as_bool()?) {
            ("lib", true) if !lib => lib = true,
            ("bin", true) => bin = true,
            ("example" | "custom-build", false) => {}
            ("test", false) if declared.remove(name) == Some(false) => {}
            ("test", true) if declared.remove(name).unwrap_or(true) => {
                if name.starts_with('-')
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    return None;
                }
                tests.push(name.to_string());
            }
            _ => return None,
        }
    }
    tests.sort();
    (lib && bin && !tests.is_empty() && declared.is_empty()).then_some(tests)
}

const SKIP_SETTING: &str = "ripr_lib_test_skip";

/// The area a gate line names, in the form `crates/ripr/build.rs` reads.
fn gate_area(line: &str) -> Option<&str> {
    line.strip_prefix("#![cfg(not(ripr_lib_test_skip = \"")?
        .strip_suffix("\"))]")
}

/// A gate that also needs a Cargo feature: the area and the feature.
fn feature_gate(line: &str) -> Option<(&str, &str)> {
    let (area, feature) = line
        .strip_prefix("#![cfg(all(not(ripr_lib_test_skip = \"")?
        .strip_suffix("\"))]")?
        .split_once("\"), feature = \"")?;
    (!area.contains('"') && !feature.contains('"')).then_some((area, feature))
}

/// The area of an inner `cfg_attr` that relaxes lints for a whole file
/// while the area is skipped, as the dormant Go parser does.
fn relaxed_area<'a>(before: &str, line: &'a str, after: &str) -> Option<&'a str> {
    let area = line
        .strip_prefix("any(not(test), ripr_lib_test_skip = \"")?
        .strip_suffix("\"),")?;
    (before == "#![cfg_attr(" && matches!(after, "expect(" | "allow(") && !area.contains('"'))
        .then_some(area)
}

/// How one file depends on the skip setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Gate<'a> {
    /// The area whose skip changes the file.
    pub(crate) area: &'a str,
    /// A Cargo feature the gate needs besides the area.
    pub(crate) feature: Option<&'a str>,
    /// The file stays in the unit while the area is skipped, with lints
    /// relaxed. Skipping the area would quiet the file and everything its
    /// dead code reaches, so the plan never skips such an area.
    pub(crate) relaxed: bool,
}

/// How `text`'s file depends on the skip setting: `Ok(None)` when it does
/// not. `Err` when the file sets the skip setting in a form not read here,
/// because a file left out or relaxed in a way this module does not read
/// would count as linted by a pass that never judged it.
fn file_gate(text: &str) -> Result<Option<Gate<'_>>, String> {
    let lines = text.lines().map(str::trim).collect::<Vec<_>>();
    let mut found: Option<Gate<'_>> = None;
    for (index, line) in lines.iter().copied().enumerate() {
        let before = index.checked_sub(1).and_then(|at| lines.get(at)).copied();
        let after = lines.get(index + 1).copied();
        let gate = if let Some(area) = gate_area(line).filter(|area| !area.contains('"')) {
            Gate {
                area,
                feature: None,
                relaxed: false,
            }
        } else if let Some((area, feature)) = feature_gate(line) {
            Gate {
                area,
                feature: Some(feature),
                relaxed: false,
            }
        } else if let Some(area) = relaxed_area(before.unwrap_or(""), line, after.unwrap_or("")) {
            Gate {
                area,
                feature: None,
                relaxed: true,
            }
        } else if line
            .split(SKIP_SETTING)
            .skip(1)
            .any(|rest| rest.trim_start().starts_with('=') && !rest.trim_start().starts_with("=="))
        {
            return Err(format!("an unread use of `{SKIP_SETTING}`: {line}"));
        } else {
            continue;
        };
        if found.is_some() {
            return Err(format!("two uses of `{SKIP_SETTING}` in one file"));
        }
        found = Some(gate);
    }
    Ok(found)
}

fn collect_rust_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("{}: {error}", dir.display()))?
            .path();
        let metadata =
            std::fs::metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if metadata.is_dir() {
            collect_rust_files(&path, files)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

/// The gated files of a tree.
pub(crate) struct GatedFiles {
    /// Every file a skipped area leaves out of a pass, as a path from the
    /// repository root, with its area.
    pub(crate) gates: BTreeMap<String, String>,
    /// The source bytes of each area the passes may skip. An area with a
    /// lint-relaxing file is absent: no pass skips it, so its test files
    /// are linted in every pass.
    pub(crate) sizes: BTreeMap<String, u64>,
    /// Cargo features some gate needs besides its area.
    pub(crate) features: BTreeSet<String>,
}

/// Every gated file under `root`'s `crates/ripr/src`.
pub(crate) fn gated_files(root: &Path) -> Result<GatedFiles, String> {
    let mut files = Vec::new();
    collect_rust_files(&root.join(SOURCE_ROOT), &mut files)?;
    let mut gates = BTreeMap::new();
    let mut sizes = BTreeMap::new();
    let mut features = BTreeSet::new();
    let mut pinned = BTreeSet::new();
    for file in files {
        let text = std::fs::read_to_string(&file)
            .map_err(|error| format!("{}: {error}", file.display()))?;
        let name = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let Some(gate) = file_gate(&text).map_err(|error| format!("{name}: {error}"))? else {
            continue;
        };
        if gate.relaxed {
            pinned.insert(gate.area.to_string());
            continue;
        }
        *sizes.entry(gate.area.to_string()).or_insert(0) += text.len() as u64;
        features.extend(gate.feature.map(str::to_string));
        gates.insert(name, gate.area.to_string());
    }
    // A pinned area is in no group, so no pass is given its setting and its
    // files are ordinary files of every pass.
    gates.retain(|_, area| !pinned.contains(area));
    sizes.retain(|area, _| !pinned.contains(area));
    Ok(GatedFiles {
        gates,
        sizes,
        features,
    })
}

/// The first feature a gate needs that `default` does not name directly.
/// The passes build with the default features, so a gate on any other
/// feature could leave its file out of every pass.
fn missing_default_feature<'a>(
    features: &'a BTreeSet<String>,
    default: Option<&Vec<Value>>,
) -> Option<&'a String> {
    features.iter().find(|feature| {
        !default.is_some_and(|names| names.iter().any(|name| name.as_str() == Some(feature)))
    })
}

/// Split the areas into `count` groups of similar source size: largest area
/// first, each into the currently smallest group. Deterministic for a tree.
pub(crate) fn group_areas(sizes: &BTreeMap<String, u64>, count: usize) -> Vec<Vec<String>> {
    let mut ordered = sizes.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| right.1.cmp(left.1).then(left.0.cmp(right.0)));
    let mut groups = vec![(0_u64, Vec::new()); count.max(1)];
    for (area, size) in ordered {
        if let Some(group) = groups.iter_mut().min_by_key(|group| group.0) {
            group.0 += *size;
            group.1.push(area.clone());
        }
    }
    groups
        .into_iter()
        .map(|(_, mut areas)| {
            areas.sort();
            areas
        })
        .filter(|areas| !areas.is_empty())
        .collect()
}

fn clippy_head(root: &Path) -> Vec<String> {
    vec![
        "clippy".to_string(),
        "--manifest-path".to_string(),
        root.join("Cargo.toml").display().to_string(),
        "-p".to_string(),
        "ripr".to_string(),
    ]
}

fn with_tail(mut args: Vec<String>, selection: &[&str], tail: &[&str]) -> Vec<String> {
    args.extend(selection.iter().map(|arg| (*arg).to_string()));
    args.push("--".to_string());
    args.extend(tail.iter().map(|arg| (*arg).to_string()));
    args
}

/// The two calls that lint every `ripr` target except the lib-test unit.
pub(crate) fn other_target_args(root: &Path, plan: &Plan) -> [Vec<String>; 2] {
    let mut selection = vec!["--lib", "--bins", "--examples"];
    for name in &plan.integration_tests {
        selection.extend(["--test", name.as_str()]);
    }
    [
        with_tail(clippy_head(root), &selection, &["-D", "warnings"]),
        with_tail(
            clippy_head(root),
            &["--bins", "--profile", "test"],
            &["-D", "warnings"],
        ),
    ]
}

/// The call that lints the lib-test unit with only `group`'s gated areas.
/// The skip settings reach the unit through Clippy's own arguments, so no
/// other unit is rebuilt, and `ripr_lib_tests` stays unset, so the three
/// usage lints stay on.
pub(crate) fn lib_test_pass_args(root: &Path, plan: &Plan, group: usize) -> Vec<String> {
    let mut args = with_tail(
        clippy_head(root),
        &["--lib", "--profile", "test", "--message-format=json"],
        &["-D", "warnings"],
    );
    for (index, areas) in plan.groups.iter().enumerate() {
        if index != group {
            for area in areas {
                args.push("--cfg".to_string());
                args.push(format!("ripr_lib_test_skip=\"{area}\""));
            }
        }
    }
    args
}

/// A source range one usage lint flagged.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Range {
    file: String,
    start: u64,
    end: u64,
}

/// One flagged place of a usage-lint diagnostic. rustc can report several
/// places in one diagnostic (`methods `a` and `b` are never used`), and the
/// passes can group them differently, so each place is judged on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
struct UsageFinding {
    lint: String,
    range: Range,
    /// The flagged source text, for example an item's name.
    name: String,
    /// The diagnostic's other marked places with their source text: the
    /// struct of a flagged field, the enum of a variant, the `impl` header of
    /// a method. They name the item whose own finding would hide this one.
    context: Vec<(Range, String)>,
    /// The macro calls that made the flagged code, when it comes from a
    /// macro. A pass that does not hold their files never made the code.
    call_sites: Vec<Range>,
    rendered: String,
}

/// What one failed pass printed, read from Cargo's JSON lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PassFindings {
    usage: Vec<UsageFinding>,
    /// Rendered errors that fail the run whatever the other passes say.
    hard: Vec<String>,
}

impl PassFindings {
    /// Whether the pass has a finding that is judged across passes.
    pub(crate) fn has_usage_findings(&self) -> bool {
        !self.usage.is_empty()
    }
}

/// A source file name with `.` and `..` resolved, so one file has one name
/// however a `#[path]` spells it. rustc keeps the spelling in diagnostics
/// and dependency files alike.
fn normal_name(name: &str) -> String {
    let name = name.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in name.split('/') {
        match part {
            "." => {}
            ".." if parts
                .last()
                .is_some_and(|last| !last.is_empty() && *last != "..") =>
            {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// The macro calls a span was expanded from, outermost last.
fn call_sites(span: &Value) -> Option<Vec<Range>> {
    let mut calls = Vec::new();
    let mut expansion = &span["expansion"];
    while !expansion.is_null() {
        let call = &expansion["span"];
        calls.push(span_range(call)?);
        expansion = &call["expansion"];
    }
    Some(calls)
}

fn span_range(span: &Value) -> Option<Range> {
    Some(Range {
        file: normal_name(span["file_name"].as_str()?),
        start: span["byte_start"].as_u64()?,
        end: span["byte_end"].as_u64()?,
    })
}

/// The source text a span marks, its lines joined by a space.
fn span_text(span: &Value) -> String {
    span["text"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|line| {
            let text = line["text"].as_str()?;
            let start = usize::try_from(line["highlight_start"].as_u64()?).ok()?;
            let end = usize::try_from(line["highlight_end"].as_u64()?).ok()?;
            Some(
                text.chars()
                    .skip(start.saturating_sub(1))
                    .take(end.saturating_sub(start))
                    .collect::<String>(),
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What Cargo itself printed after its last JSON line: its closing error
/// text, where no source snippet of a diagnostic can appear. `None` when
/// Cargo never printed its closing JSON line.
fn cargo_closing_text(output: &str) -> Option<&str> {
    output
        .rsplit_once("\"reason\":\"build-finished\"")
        .map(|(_, closing)| closing)
}

/// How many errors Cargo says stopped the lib-test unit, from its closing
/// `could not compile ... due to N previous errors` line.
fn reported_error_count(closing: &str) -> Option<usize> {
    let mut total = None;
    for line in closing.lines() {
        let Some((_, rest)) = line.split_once("could not compile `ripr` (lib test) due to ") else {
            continue;
        };
        let count = rest
            .split_whitespace()
            .next()
            .and_then(|word| word.parse::<usize>().ok())
            // Older Cargo wrote `due to previous error` for a single error.
            .unwrap_or(1);
        total = Some(total.unwrap_or(0) + count);
    }
    total
}

/// Read a failed pass's output. `Err` when it cannot be read with certainty:
/// a malformed line, truncated output, a compiler that was stopped rather than
/// finishing (Cargo says the process did not exit successfully), or a
/// diagnostic count that differs from the one Cargo reports. A stopped
/// compiler may already have printed some findings, so the ones it printed
/// are never taken for the whole list. With `CARGO_TERM_VERBOSE` Cargo
/// prints the same words for an ordinary lint failure; that pass is refused
/// as well, which fails closed.
pub(crate) fn pass_findings(output: &str) -> Result<PassFindings, String> {
    if output.contains("output truncated") {
        return Err("the pass's output was truncated".to_string());
    }
    let closing = cargo_closing_text(output)
        .ok_or_else(|| "Cargo did not report the end of the pass".to_string())?;
    // Cargo names an error count for a compiler stopped from outside too, so
    // the count alone does not show that the compiler finished.
    if closing.contains("process didn't exit successfully") || closing.contains("(signal:") {
        return Err("the pass's compiler was stopped before it finished".to_string());
    }
    let mut findings = PassFindings::default();
    let mut errors = 0_usize;
    for line in output.lines() {
        // Cargo prints one compact JSON object per line; the runner may put
        // its own failure text in front of the first.
        if !line.contains("\"reason\":\"compiler-message\"") {
            continue;
        }
        let record = line
            .find('{')
            .and_then(|start| {
                serde_json::Deserializer::from_str(&line[start..])
                    .into_iter::<Value>()
                    .next()
            })
            .and_then(Result::ok)
            .filter(|record| record["reason"] == "compiler-message")
            .ok_or_else(|| "a Cargo diagnostic line could not be parsed".to_string())?;
        let message = &record["message"];
        if message["level"] != "error" {
            continue;
        }
        let text = message["message"].as_str().unwrap_or_default();
        let lint = message["code"]["code"].as_str();
        if lint.is_none() && text.starts_with("aborting due to") {
            continue;
        }
        errors += 1;
        let rendered = message["rendered"]
            .as_str()
            .filter(|rendered| !rendered.trim().is_empty())
            .unwrap_or(text)
            .trim_end()
            .to_string();
        let spans = message["spans"].as_array().map_or(&[][..], Vec::as_slice);
        let places = spans
            .iter()
            .filter(|span| span["is_primary"] == true)
            .map(|span| Some((span_range(span)?, span_text(span), call_sites(span)?)))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        let context = spans
            .iter()
            .filter(|span| span["is_primary"] != true)
            .filter_map(|span| span_range(span).map(|range| (range, span_text(span))))
            .collect::<Vec<_>>();
        match lint {
            Some(lint) if USAGE_LINTS.contains(&lint) && !places.is_empty() => {
                for (range, name, call_sites) in places {
                    findings.usage.push(UsageFinding {
                        lint: lint.to_string(),
                        range,
                        name,
                        context: context.clone(),
                        call_sites,
                        rendered: rendered.clone(),
                    });
                }
            }
            _ => findings.hard.push(rendered),
        }
    }
    match reported_error_count(closing) {
        Some(reported) if reported == errors && errors > 0 => Ok(findings),
        Some(reported) => Err(format!(
            "the pass printed {errors} error diagnostic(s) but Cargo reports {reported}"
        )),
        None => Err("the pass did not report that its compiler finished".to_string()),
    }
}

/// One finished lib-test pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pass {
    /// `None` when the pass succeeded.
    pub(crate) findings: Option<PassFindings>,
    /// The source files the pass compiled, as Cargo's dependency file names
    /// them; `None` when that could not be read.
    pub(crate) compiled: Option<BTreeSet<String>>,
}

fn overlaps(left: &Range, right: &Range) -> bool {
    left.file == right.file && left.start < right.end && right.start < left.end
}

fn has_word(text: &str, word: &str) -> bool {
    !word.is_empty()
        && text
            .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .any(|token| token == word)
}

/// The source range of the item that owns the name at `start`: the nearest
/// enclosing item, enum variant or field. `None` when the place cannot be
/// found in the tree.
fn item_extent(tree: &ra_ap_syntax::SyntaxNode, start: u64) -> Option<(u64, u64)> {
    let offset = TextSize::from(u32::try_from(start).ok()?);
    if offset > tree.text_range().end() {
        return None;
    }
    let token = tree.token_at_offset(offset).right_biased()?;
    let node = token.parent_ancestors().find(|node| {
        ast::Item::can_cast(node.kind())
            || matches!(
                node.kind(),
                SyntaxKind::VARIANT | SyntaxKind::RECORD_FIELD | SyntaxKind::TUPLE_FIELD
            )
    })?;
    let range = node.text_range();
    Some((
        u32::from(range.start()).into(),
        u32::from(range.end()).into(),
    ))
}

/// Whether the place at `start` is one rustc can stay silent about without
/// marking anything this module reads: it sits inside a function, constant
/// or closure body, below an item whose name starts with `_` (rustc does not
/// report such an item and stays silent about its fields and variants; a
/// finding below one is simply always kept) or, for a macro call (`call`),
/// inside another macro call's tokens. A flagged place of macro-made code
/// lies in the macro's own definition tokens, which says nothing.
/// `None` when the place cannot be found.
fn silently_owned(tree: &ra_ap_syntax::SyntaxNode, start: u64, call: bool) -> Option<bool> {
    let offset = TextSize::from(u32::try_from(start).ok()?);
    if offset > tree.text_range().end() {
        return None;
    }
    let token = tree.token_at_offset(offset).right_biased()?;
    Some(token.parent_ancestors().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::BLOCK_EXPR | SyntaxKind::STMT_LIST | SyntaxKind::CLOSURE_EXPR
        ) || (call && node.kind() == SyntaxKind::TOKEN_TREE)
            || node.children().any(|child| {
                child.kind() == SyntaxKind::NAME
                    && child.text_range().start() != offset
                    && child.text().to_string().starts_with('_')
            })
    }))
}

fn has_underscore_word(text: &str) -> bool {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(|word| word.len() > 1 && word.starts_with('_'))
}

/// Parsed source files, read once each through the caller's reader.
struct Sources<'a> {
    read: &'a dyn Fn(&str) -> Option<String>,
    trees: BTreeMap<String, Option<ra_ap_syntax::SyntaxNode>>,
}

impl Sources<'_> {
    fn tree(&mut self, file: &str) -> Option<&ra_ap_syntax::SyntaxNode> {
        let read = self.read;
        self.trees
            .entry(file.to_string())
            .or_insert_with(|| {
                read(file).map(|text| SourceFile::parse(&text, Edition::CURRENT).syntax_node())
            })
            .as_ref()
    }

    /// The extent of the item a finding names, `None` when unknown.
    fn extent(&mut self, range: &Range) -> Option<(u64, u64)> {
        item_extent(self.tree(&range.file)?, range.start)
    }

    /// Whether a place is silently owned ([`silently_owned`]); unknown counts.
    fn silently_owned(&mut self, range: &Range, call: bool) -> bool {
        self.tree(&range.file)
            .and_then(|tree| silently_owned(tree, range.start, call))
            .unwrap_or(true)
    }
}

/// Whether `outer`, a `dead_code` finding of another pass, may be the reason
/// that pass says nothing about `finding`. rustc reports an unused item once
/// and stays silent about what it holds: the fields and variants of a type,
/// the items of a trait, and anything declared inside a function or constant
/// body. So silence about a place means "used" only when the pass flags
/// nothing that holds it: no item whose source extent encloses the place, no
/// item the finding's own diagnostic marks beside it, and none an `impl`
/// header beside it names, and none inside a macro call that made the place.
/// An extent that cannot be read counts as enclosing.
fn may_hide(outer: &UsageFinding, finding: &UsageFinding, sources: &mut Sources<'_>) -> bool {
    if outer.lint != "dead_code" || finding.lint != "dead_code" {
        return false;
    }
    if finding
        .context
        .iter()
        .any(|(range, text)| overlaps(&outer.range, range) || has_word(text, &outer.name))
    {
        return true;
    }
    // A macro can name the owner by an argument: the pass then flags the
    // owner inside the call, away from what the macro's own tokens made.
    if finding.call_sites.iter().any(|call| {
        call.file == outer.range.file
            && call.start <= outer.range.start
            && outer.range.end <= call.end
    }) {
        return true;
    }
    // The call can sit inside the owner without any body around it, as in a
    // constant's initializer or an array length: what it made is the
    // owner's, wherever the macro's own tokens are written.
    for call in &finding.call_sites {
        if call.file == outer.range.file
            && sources
                .extent(&outer.range)
                .is_none_or(|(start, end)| start <= call.start && call.end <= end)
        {
            return true;
        }
    }
    outer.range.file == finding.range.file
        && !overlaps(&outer.range, &finding.range)
        && sources
            .extent(&outer.range)
            .is_none_or(|(start, end)| start <= finding.range.start && finding.range.end <= end)
}

/// The rendered findings that fail the staged lint; empty when it passes.
/// `read` returns the text of a source file a finding names.
///
/// A usage-lint finding is one the whole unit reports when no pass shows the
/// place in use. A pass shows that by holding the file and staying silent
/// about the place while flagging nothing that holds it ([`may_hide`]). What
/// remains of the flagged range after every such pass has had its say fails
/// the run. When any pass's file list is unknown, nothing is reasoned about
/// and every usage finding fails.
pub(crate) fn failing_findings(
    passes: &[Pass],
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut sources = Sources {
        read,
        trees: BTreeMap::new(),
    };
    let lists_known = passes.iter().all(|pass| pass.compiled.is_some());
    let mut failing = BTreeSet::new();
    for (index, pass) in passes.iter().enumerate() {
        let Some(findings) = &pass.findings else {
            continue;
        };
        failing.extend(findings.hard.iter().cloned());
        for finding in &findings.usage {
            let file = &finding.range.file;
            // A pass made the flagged code only when it holds the file and,
            // for code a macro made, the files of the calls that made it.
            let compiles = |pass: &Pass| {
                pass.compiled.as_ref().is_some_and(|files| {
                    files.contains(file)
                        && finding
                            .call_sites
                            .iter()
                            .all(|site| files.contains(&site.file))
                })
            };
            // An item declared inside a body can be named only there, and
            // rustc stays silent about it wherever the body's owner is
            // unused or is a trait method of an unused type. A pass that
            // flags it has a live owner, so the whole unit flags it too.
            // The same holds for code made by a macro call inside a body,
            // and no silence settles a place below a `_`-named owner.
            let local = finding.lint == "dead_code"
                && (sources.silently_owned(&finding.range, false)
                    || finding
                        .call_sites
                        .iter()
                        .any(|site| sources.silently_owned(site, true))
                    || finding
                        .context
                        .iter()
                        .any(|(_, text)| has_underscore_word(text)));
            if !lists_known || !compiles(pass) || local {
                failing.insert(finding.rendered.clone());
                continue;
            }
            let mut remaining = vec![(finding.range.start, finding.range.end)];
            for (other_index, other) in passes.iter().enumerate() {
                if other_index == index || !compiles(other) {
                    continue;
                }
                let others = other
                    .findings
                    .as_ref()
                    .map_or(&[][..], |findings| findings.usage.as_slice());
                let confirming = others
                    .iter()
                    // One macro can make the same tokens in several calls;
                    // only a finding about the same call confirms this one.
                    .filter(|candidate| {
                        candidate.lint == finding.lint
                            && candidate.range.file == *file
                            && candidate.call_sites == finding.call_sites
                    })
                    .map(|candidate| (candidate.range.start, candidate.range.end))
                    .collect::<Vec<_>>();
                let narrowed = remaining
                    .iter()
                    .flat_map(|&(start, end)| {
                        confirming
                            .iter()
                            .map(move |&(other_start, other_end)| {
                                (start.max(other_start), end.min(other_end))
                            })
                            .filter(|(start, end)| start < end)
                    })
                    .collect::<Vec<_>>();
                // The pass is silent about part of the place. That shows use
                // only when it flags nothing that would hide the place.
                if narrowed != remaining
                    && others
                        .iter()
                        .any(|outer| may_hide(outer, finding, &mut sources))
                {
                    continue;
                }
                remaining = narrowed;
            }
            if !remaining.is_empty() {
                failing.insert(finding.rendered.clone());
            }
        }
    }
    failing.into_iter().collect()
}

/// The source files a rustc dependency file lists for its first output.
pub(crate) fn dep_info_sources(text: &str) -> BTreeSet<String> {
    let Some(rule) = text.lines().find(|line| line.contains(": ")) else {
        return BTreeSet::new();
    };
    let Some((_, sources)) = rule.split_once(": ") else {
        return BTreeSet::new();
    };
    let mut files = BTreeSet::new();
    let mut current = String::new();
    let mut chars = sources.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.peek() == Some(&' ') => {
                chars.next();
                current.push(' ');
            }
            ' ' => {
                if !current.is_empty() {
                    files.insert(normal_name(&std::mem::take(&mut current)));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        files.insert(normal_name(&current));
    }
    files
}

/// Mark the start of a lib-test pass and return the mark's time. The mark is
/// a file beside Cargo's output, so its time and a dependency file's come from
/// the same clock; the process clock can run ahead of file times.
pub(crate) fn pass_start(target_dir: &Path) -> Result<SystemTime, String> {
    let mark = target_dir.join(".ripr-staged-clippy-pass");
    std::fs::create_dir_all(target_dir)
        .and_then(|()| std::fs::write(&mark, b""))
        .and_then(|()| std::fs::metadata(&mark))
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("{}: {error}", mark.display()))
}

/// The directory that holds the modules below the module file `file`,
/// with a closing `/`: `a/` for `a/mod.rs`, `a/b/` for `a/b.rs`.
fn module_dir(file: &str) -> String {
    let stem = file.strip_suffix(".rs").unwrap_or(file);
    match stem.strip_suffix("/mod") {
        Some(dir) => format!("{dir}/"),
        None => format!("{stem}/"),
    }
}

fn fresh_dep_info(
    dir: &Path,
    since: SystemTime,
    found: &mut Vec<BTreeSet<String>>,
) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("ripr-") && name.ends_with(".d")) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .map_err(|error| format!("{name}: {error}"))?;
        if modified < since {
            continue;
        }
        let text =
            std::fs::read_to_string(entry.path()).map_err(|error| format!("{name}: {error}"))?;
        let sources = dep_info_sources(&text);
        if sources.contains(&format!("{SOURCE_ROOT}/lib.rs")) {
            found.push(sources);
        }
    }
    Ok(())
}

/// The files the lib-test pass for `group` that started at `since` held: the
/// one `ripr-*.d` written since then that lists the library root, less the
/// gated files of the areas the pass skips. rustc lists a file it opened and
/// then left out by the file's own gate; the modules below such a file are
/// never opened. Cargo keeps the dependency file in `debug/deps` or, from
/// 1.100, in `debug/build/ripr/<hash>/out`.
pub(crate) fn compiled_since(
    plan: &Plan,
    group: usize,
    since: SystemTime,
) -> Result<BTreeSet<String>, String> {
    let debug = plan.target_dir.join("debug");
    let mut dirs = vec![debug.join("deps")];
    if let Ok(units) = std::fs::read_dir(debug.join("build").join("ripr")) {
        for unit in units {
            let unit = unit.map_err(|error| format!("{}: {error}", debug.display()))?;
            dirs.push(unit.path().join("out"));
        }
    }
    let mut found = Vec::new();
    for dir in &dirs {
        fresh_dep_info(dir, since, &mut found)?;
    }
    let sources = match (found.pop(), found.is_empty()) {
        (Some(sources), true) => sources,
        (None, _) => {
            return Err(format!(
                "no dependency file for the pass under {}",
                debug.display()
            ));
        }
        (Some(_), false) => {
            return Err(format!(
                "more than one dependency file for the pass under {}",
                debug.display()
            ));
        }
    };
    // A dependency file also lists what the unit only read, such as an
    // `include_str!` of a module file below a skipped gated file. So nothing
    // in a skipped file's module directory counts as held either.
    let kept = plan.groups.get(group).map_or(&[][..], Vec::as_slice);
    let skipped_dirs = plan
        .gates
        .iter()
        .filter(|(_, area)| !kept.contains(area))
        .map(|(file, _)| module_dir(file))
        .collect::<Vec<_>>();
    Ok(sources
        .into_iter()
        .filter(|file| plan.gates.get(file).is_none_or(|area| kept.contains(area)))
        .filter(|file| {
            !skipped_dirs
                .iter()
                .any(|dir| file.starts_with(dir.as_str()))
        })
        .collect())
}

/// Whether this host lints the lib tests in passes: its memory is known and
/// below the job cap's limit, and the opt-out variable is unset, empty or `0`.
pub(crate) fn staging_wanted(memory_bytes: Option<u64>, opt_out: Option<&std::ffi::OsStr>) -> bool {
    memory_bytes.is_some_and(|memory| memory < crate::cargo_job_cap::LOW_MEMORY_BYTES)
        && opt_out.is_none_or(|value| value.is_empty() || value == "0")
}

/// The staged lint for this host, or `None` to lint `ripr` in one call: the
/// host is not memory-constrained, the caller opted out, or something about
/// the tree is not the shape staging was checked on. `None` is always sound.
pub(crate) fn host_plan(root: &Path) -> Option<Plan> {
    if !staging_wanted(
        crate::cargo_job_cap::host_memory_bytes(),
        std::env::var_os(WHOLE_UNIT_VARIABLE).as_deref(),
    ) {
        return None;
    }
    let decline = |reason: String| {
        eprintln!("precommit: staged ripr Clippy unavailable ({reason})");
        None
    };
    // The build script turns the same gates on from this variable and allows
    // the three usage lints with them.
    if std::env::var_os("RIPR_LIB_TEST_AREAS").is_some_and(|value| !value.is_empty()) {
        return decline("RIPR_LIB_TEST_AREAS already selects lib test areas".to_string());
    }
    if std::env::var_os("CARGO_BUILD_TARGET").is_some_and(|value| !value.is_empty()) {
        return decline("CARGO_BUILD_TARGET moves the dependency files".to_string());
    }
    match tree_plan(root) {
        Ok(plan) => Some(plan),
        Err(reason) => decline(reason),
    }
}

/// Read Cargo's actual selection and the area gates independently of the host budget.
pub(crate) fn tree_plan(root: &Path) -> Result<Plan, String> {
    let args = vec![
        "metadata".to_string(),
        "--manifest-path".to_string(),
        root.join("Cargo.toml").display().to_string(),
        "--format-version".to_string(),
        "1".to_string(),
        "--no-deps".to_string(),
    ];
    let output =
        crate::run::capture_output_without_timeout("cargo", &args, &[], "staged Clippy metadata")?;
    if !output.status.is_some_and(|status| status.success()) {
        return Err("cargo metadata failed".to_string());
    }
    let metadata: Value =
        serde_json::from_str(&output.stdout).map_err(|error| format!("cargo metadata: {error}"))?;
    // Cargo keeps dependency files in its build directory, which is the
    // target directory unless `build.build-dir` moves it.
    let target_dir = metadata["build_directory"]
        .as_str()
        .or_else(|| metadata["target_directory"].as_str())
        .ok_or_else(|| "cargo metadata names no target directory".to_string())?;
    let package = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|package| package["name"] == "ripr")
        .ok_or_else(|| "cargo metadata names no ripr package".to_string())?;
    let path = package["manifest_path"]
        .as_str()
        .ok_or_else(|| "cargo metadata names no ripr manifest".to_string())?;
    let manifest = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let integration_tests = package["targets"]
        .as_array()
        .and_then(|targets| integration_tests(targets, &manifest))
        .ok_or_else(|| "the ripr package has a target staging does not cover".to_string())?;
    let GatedFiles {
        gates,
        sizes,
        features,
    } = gated_files(root)?;
    if let Some(feature) =
        missing_default_feature(&features, package["features"]["default"].as_array())
    {
        return Err(format!(
            "a lib test gate needs the feature `{feature}`, which is not a default feature"
        ));
    }
    let groups = group_areas(&sizes, LIB_TEST_GROUPS);
    if groups.len() < 2 {
        return Err("fewer than two lib test areas are gated".to_string());
    }
    Ok(Plan {
        integration_tests,
        groups,
        gates,
        target_dir: PathBuf::from(target_dir),
    })
}

#[cfg(test)]
#[path = "staged_clippy_tests.rs"]
mod tests;
