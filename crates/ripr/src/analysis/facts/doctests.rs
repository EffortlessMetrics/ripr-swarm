//! Doc examples that rustdoc runs as tests (#6648, RIPR-SPEC-0279).
//!
//! `cargo test` compiles each runnable fenced example in a library's `///`
//! comments as its own crate that depends on the library, and runs it. Code
//! pinned only by such an example is tested, so this pass registers each one
//! as a `TestFact` of the file that holds it. The synthetic body is the
//! example's code with hidden `# ` lines restored, wrapped in a `#[test]`
//! function whose lines match the comment lines, so every fact points at
//! the source the user wrote.
//!
//! The admission is narrow and fails closed:
//!
//! - the file composes, through resolved `mod` edges only, under its
//!   package's `src/lib.rs` library root, and the manifest keeps that root
//!   (`autolib` on or a `[lib]` table, no `[lib] path` elsewhere; the paths of other targets do
//!   not matter), keeps `[lib] doctest` on and builds a Rust library (`lib`, `rlib`, or no `crate-type`; not `proc-macro`);
//! - the example documents a public production function of that file,
//!   declared on the line that follows the comment (a doc comment on a
//!   statement, or on a private function whose example cannot compile,
//!   is not one);
//! - the comment is the item's only doc fragment (no second `///` run
//!   and no `#[doc]` or doc-bearing attribute on the item, which rustdoc
//!   would join into one document);
//! - the comment holds no `<!--`, no line opening an HTML block, no `~~~`,
//!   no tab-indented line and no fence indented four or more spaces, where
//!   CommonMark may read the backticks as something other than a code
//!   block;
//! - its fence is plain or names only `rust` or an edition (`ignore`,
//!   `no_run`, `compile_fail`, `should_panic`, `text` and every other
//!   attribute refuse);
//! - its code declares no `fn main` (rustdoc then runs the code as written,
//!   not wrapped) and parses cleanly;
//! - no `#[cfg(..)]` or `#[cfg_attr(..)]` sits between the comment and the
//!   item except `#[cfg(doctest)]`, which is active when rustdoc runs
//!   doctests, and a gate that is provably true under the package's default
//!   features ([`gate_is_provably_true`]); the file carries no inner
//!   `#![cfg(..)]` gate that is not.
//!
//! Target, custom cfg and non-default feature values are not resolved here:
//! any other cfg gate on the item or the crate root is refused rather than
//! guessed (#8639), and a negation is never resolved (#12230).
//!
//! A doctest is its own crate: call identity reads its scopes from the
//! synthetic text and names the library by its import names, never through
//! `crate::` (`RustIndex::doctest_source`).

mod enclosing;
mod gated;

use self::enclosing::enclosing_gate_refuses;
pub(crate) use self::gated::owner_gate_atoms;
use super::cfg_predicates::rust_ident_name;
use super::{FunctionSourceRole, RustIndex, SourceRoleProvenanceEdgeKind, TestFact};
use crate::analysis::syntax::ra::summarize_file_with_parser;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The synthetic function name the parser sees; the registered test takes
/// rustdoc's display name instead.
pub(crate) const SYNTHETIC_NAME: &str = "ripr_doctest";

/// Fence attributes that leave a block compiled and run as an ordinary
/// test. rustdoc treats any other word as a language or a mode that does not
/// run the assertions as written.
const RUNNABLE_FENCE_WORDS: &[&str] = &[
    "rust",
    "edition2015",
    "edition2018",
    "edition2021",
    "edition2024",
];

/// One runnable fenced example from a `///` comment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DocExample {
    /// 1-based line of the opening fence.
    pub(super) fence_line: usize,
    /// The example's code with hidden lines restored, one entry per line
    /// between the fences.
    pub(super) code: Vec<String>,
    /// 1-based line of the item the comment documents.
    pub(super) item_line: usize,
}

impl DocExample {
    /// A source whose `#[test]` function opens on the fence line and closes
    /// on the closing fence line, so parsed fact lines are source lines.
    pub(super) fn synthetic_source(&self) -> String {
        let mut text = "\n".repeat(self.fence_line.saturating_sub(1));
        text.push_str("#[test] fn ");
        text.push_str(SYNTHETIC_NAME);
        text.push_str("() {\n");
        for line in &self.code {
            text.push_str(line);
            text.push('\n');
        }
        text.push_str("}\n");
        text
    }
}

/// What one file contributes to [`register_doctests`]: the gate atoms of
/// the examples refused for a gate, under the file's library root, and the
/// admitted examples in source order.
#[derive(Default)]
struct FileDoctests {
    refused_gate_atoms: Option<(PathBuf, BTreeSet<String>)>,
    generated: Vec<(TestFact, Arc<str>)>,
}

/// [`register_doctests`]'s reading of one file. It reads the index and
/// writes nothing, so files can be read on separate threads.
fn file_doctests(index: &RustIndex, path: &Path, source: &str) -> FileDoctests {
    let mut found = FileDoctests::default();
    // Most files hold no fenced example; check that before the manifest.
    if !source.contains("```") {
        return found;
    }
    let Some(root) = doctested_library_root(index, path) else {
        return found;
    };
    let defaults = index.member_crates.default_library_features(&root);
    let defaults = defaults.as_ref();
    // As for the admission below, only a document on a public production
    // function counts: rustdoc compiles no example in a `#[cfg(test)]` module.
    let mut refused = BTreeSet::new();
    let mut any_refused = false;
    for (item_line, atoms) in gated::refused_example_gate_atoms(source, defaults) {
        if documents_production_function(index, path, item_line) {
            any_refused = true;
            refused.extend(atoms);
        }
    }
    if any_refused {
        found.refused_gate_atoms = Some((root, refused));
    }
    if file_has_inner_cfg_gate(source, defaults) {
        return found;
    }
    for example in doc_examples(source, defaults) {
        if !documents_production_function(index, path, example.item_line) {
            continue;
        }
        // A gate on an enclosing mod, impl or `mod name;` declaration
        // gates the example as a gate on the item does (#12453).
        if enclosing_gate_refuses(index, path, example.item_line, defaults) {
            continue;
        }
        let synthetic = example.synthetic_source();
        let Ok(facts) = summarize_file_with_parser(path, &synthetic) else {
            continue;
        };
        let Some(mut test) = facts
            .tests
            .into_iter()
            .find(|test| test.name == SYNTHETIC_NAME)
        else {
            continue;
        };
        test.name = display_name(path, source, &example);
        test.file = path.to_path_buf();
        found.generated.push((test, Arc::from(synthetic)));
    }
    found
}

pub(super) fn register_doctests(index: &mut RustIndex) {
    use rayon::prelude::*;
    // Every file's examples are read from the index alone and each example
    // is parsed on its own, so the files are read on the rayon pool. The
    // indexed collect keeps file order, so the merge below sees what the
    // serial walk produced. Only files that hold a fence are dispatched.
    let token = crate::analysis::cancellation::current_token();
    let per_file: Vec<FileDoctests> = {
        let shared: &RustIndex = index;
        let fenced: Vec<(&PathBuf, &Arc<str>)> = shared
            .files
            .iter()
            .filter(|(_, file)| file.data.source.contains("```"))
            .map(|(path, file)| (path, &file.data.source))
            .collect();
        fenced
            .par_iter()
            .map(|(path, source)| {
                crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                    file_doctests(shared, path, source)
                })
            })
            .collect()
    };
    let mut generated: Vec<(TestFact, Arc<str>)> = Vec::new();
    // Rebuilt whole on every pass, so a reused index never keeps the atoms
    // of a file whose examples changed or went away (#14935).
    let mut refused_gate_atoms: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for file in per_file {
        if let Some((root, atoms)) = file.refused_gate_atoms {
            refused_gate_atoms.entry(root).or_default().extend(atoms);
        }
        generated.extend(file.generated);
    }
    index.refused_doctest_gate_atoms = refused_gate_atoms;
    let mut touched = std::collections::BTreeSet::new();
    for (test, source) in generated {
        let key = (test.file.clone(), test.start_line);
        // Idempotent re-registration (#8547 reuse): skip only while the
        // doctest registered by an earlier pass is still live. A reused
        // index re-runs every post-parse phase, and earlier phases can
        // drop the synthetic test; the recorded source alone must not
        // suppress registering it again, or reuse loses the example.
        let already_live = index.tests().iter().any(|live| {
            live.file == test.file && live.start_line == test.start_line && live.name == test.name
        });
        if already_live {
            continue;
        }
        index
            .doctest_sources
            .insert(key, (test.name.clone(), source));
        let file_path = test.file.clone();
        let id = index.test_facts.allocate(test);
        index.test_order.push(id);
        if let Some(file) = index.files.get_mut(&file_path) {
            file.tests.push(id);
            touched.insert(file_path);
        }
    }
    // One sort per file that gained examples, not one per example.
    for path in touched {
        if let Some(file) = index.files.get_mut(&path) {
            file.tests.sort_by(|&left, &right| {
                let left = &index.test_facts[left];
                let right = &index.test_facts[right];
                left.start_line
                    .cmp(&right.start_line)
                    .then(left.end_line.cmp(&right.end_line))
                    .then(left.name.cmp(&right.name))
            });
        }
    }
}

/// The library root `path` composes under, through resolved `mod` edges
/// only, when that root is a package's default library root whose manifest
/// runs doctests.
fn doctested_library_root(index: &RustIndex, path: &Path) -> Option<PathBuf> {
    let file = index.files.get(path)?;
    let provenance = &file.data.role_provenance;
    if provenance.earliest_unresolved_reason.is_some()
        || index.include_targets.contains(path)
        || provenance.edges.iter().any(|edge| {
            edge.kind != SourceRoleProvenanceEdgeKind::Module
                || edge.requires_test
                || index.include_targets.contains(&edge.parent)
        })
    {
        return None;
    }
    let root = provenance
        .edges
        .first()
        .map_or(path, |edge| edge.parent.as_path());
    (root.ends_with(Path::new("src").join("lib.rs"))
        && index.member_crates.runs_library_doctests(root))
    .then(|| root.to_path_buf())
}

impl RustIndex {
    /// The cfg atoms that gate a doc example ripr refused to read in the
    /// doctested library `file` composes under (#14935); `None` when the file
    /// is not in such a library or no example there was refused for a gate.
    pub(crate) fn refused_doctest_gate_atoms(&self, file: &Path) -> Option<&BTreeSet<String>> {
        if self.refused_doctest_gate_atoms.is_empty() {
            return None;
        }
        let root = doctested_library_root(self, file)?;
        self.refused_doctest_gate_atoms.get(&root)
    }
}

/// Whether the item on `item_line` is a public production function of
/// `path`. Doc comments inside `#[cfg(test)]` modules and on tests are not
/// compiled by rustdoc, and an example calling a private function from
/// outside the crate does not compile.
fn documents_production_function(index: &RustIndex, path: &Path, item_line: usize) -> bool {
    let Some(file) = index.files.get(path) else {
        return false;
    };
    file.functions.iter().any(|&id| {
        let function = &index.function_facts[id];
        function.source_role == FunctionSourceRole::Production
            && function.start_line <= item_line
            && item_line <= function.end_line
            && function_line_is(&file.data.source, item_line, &function.name)
    })
}

/// Whether source line `line` is a `pub fn name` item head: only bare `pub`
/// and the function qualifiers may precede `fn`, so a statement that only
/// mentions `fn` (`let x = 1; // fn name`) is not one.
fn function_line_is(source: &str, line: usize, name: &str) -> bool {
    let Some(line) = source.lines().nth(line.saturating_sub(1)) else {
        return false;
    };
    let code = line.trim_start();
    let Some(rest) = code.strip_prefix("pub ") else {
        return false;
    };
    let mut words = rest.split_whitespace();
    let qualified = words.by_ref().take_while(|word| *word != "fn").all(|word| {
        matches!(
            word,
            "const" | "async" | "unsafe" | "extern" | "\"C\"" | "\"Rust\""
        )
    });
    qualified
        && rest.split_whitespace().any(|word| word == "fn")
        && declared_fn_name(rest).is_some_and(|declared| declared == name)
}

/// rustdoc's display name, `<path> - <item> (line <fence>)`, with the bare
/// function name as the item: rustdoc qualifies a function in a submodule
/// (`codec::read_u16`), which this name does not.
fn display_name(path: &Path, source: &str, example: &DocExample) -> String {
    let item = source
        .lines()
        .nth(example.item_line.saturating_sub(1))
        .and_then(declared_fn_name)
        .unwrap_or_default();
    format!(
        "{} - {} (line {})",
        path.to_string_lossy().replace('\\', "/"),
        item,
        example.fence_line
    )
}

/// The name after `fn` on a declaration line (`pub(crate) const fn x(`).
fn declared_fn_name(line: &str) -> Option<&str> {
    let mut words = line.split(|c: char| !(c.is_alphanumeric() || c == '_'));
    words.by_ref().find(|word| *word == "fn")?;
    words.find(|word| !word.is_empty())
}

/// Every runnable fenced example in the file's `///` comment runs.
pub(super) fn doc_examples(source: &str, defaults: Option<&BTreeSet<String>>) -> Vec<DocExample> {
    // Most files hold no fence at all; skip the line scan for them.
    if !source.contains("```") {
        return Vec::new();
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut examples = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if outer_doc_text(lines[index]).is_none() {
            index += 1;
            continue;
        }
        let start = index;
        while index < lines.len() && outer_doc_text(lines[index]).is_some() {
            index += 1;
        }
        let item_line = item_after(&lines, index, defaults);
        // rustdoc joins every doc fragment on an item into one document, so
        // a run that shares its item with another `///` run or a `#[doc]`
        // attribute may sit inside a fence opened elsewhere: refuse it.
        if shares_its_document(&lines, start, index) {
            continue;
        }
        examples.extend(
            run_examples(&lines[start..index], start + 1)
                .into_iter()
                .filter_map(|(fence_line, info, code)| {
                    let item_line = item_line?;
                    (runnable_fence(info) && !declares_main(&code)).then_some(DocExample {
                        fence_line,
                        code,
                        item_line,
                    })
                }),
        );
    }
    examples
}

/// The text of an outer doc comment line (`///`, not `////`), with the one
/// space rustdoc strips.
fn outer_doc_text(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("///")?;
    if rest.starts_with('/') {
        return None;
    }
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// The 1-based line of the first line after a doc run that is neither a
/// whole-line attribute, a blank line nor a plain comment: the documented
/// item. `#[inline] pub fn f` on one line is the item line itself, which
/// then reads as no function head and registers nothing.
fn item_after(lines: &[&str], from: usize, defaults: Option<&BTreeSet<String>>) -> Option<usize> {
    for (position, line) in lines.iter().enumerate().skip(from) {
        let trimmed = line.trim_start();
        if between_doc_and_item_cfg_refuses(trimmed, defaults) {
            return None;
        }
        if !is_between_doc_and_item(line) {
            return Some(position + 1);
        }
    }
    None
}

/// A blank line, a plain or doc comment, or an attribute that closes on its
/// line with at most a trailing comment after it. An attribute that does not
/// close there is the item line itself, which refuses.
fn is_between_doc_and_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.is_empty() || trimmed.starts_with("//") || whole_line_attribute(trimmed)
}

/// Whether the file is gated by an inner `#![cfg(..)]` attribute rustdoc
/// may not satisfy in the default library build.
fn file_has_inner_cfg_gate(source: &str, defaults: Option<&BTreeSet<String>>) -> bool {
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        // Only `#![cfg(..)]` gates the file; `#![cfg_attr(docsrs, ..)]` and
        // `#![cfg_attr(not(test), no_std)]` are ordinary crate-root headers.
        if trimmed.starts_with("#![") && inner_attribute_may_gate_file(trimmed, defaults) {
            return true;
        }
        if !trimmed.starts_with('#') {
            break;
        }
    }
    false
}

/// `#![cfg(..)]`, or an inner `#![cfg_attr(.., cfg(..))]` that can add a
/// `cfg` gate. A `cfg_attr` that only sets other attributes
/// (`no_std`, `feature(doc_cfg)`) does not gate the file.
fn inner_attribute_may_gate_file(trimmed: &str, defaults: Option<&BTreeSet<String>>) -> bool {
    match attribute_cfg_family(trimmed) {
        AttributeCfgFamily::Cfg => !attribute_gate_is_provably_true(trimmed, defaults),
        AttributeCfgFamily::CfgAttr => attribute_path_and_optional_args(trimmed)
            .and_then(|(_, args)| args)
            .is_some_and(|args| {
                let compact: String = args.split_whitespace().collect();
                compact.contains(",cfg(")
            }),
        AttributeCfgFamily::Other => false,
    }
}

/// A `#[cfg(..)]` other than `#[cfg(doctest)]`, or any `#[cfg_attr(..)]`,
/// between the doc comment and the item: rustdoc may not run the example.
fn between_doc_and_item_cfg_refuses(trimmed: &str, defaults: Option<&BTreeSet<String>>) -> bool {
    if !whole_line_attribute(trimmed) {
        return false;
    }
    match attribute_cfg_family(trimmed) {
        AttributeCfgFamily::CfgAttr => true,
        AttributeCfgFamily::Cfg => {
            !attribute_is_cfg_doctest(trimmed)
                && !attribute_gate_is_provably_true(trimmed, defaults)
        }
        AttributeCfgFamily::Other => false,
    }
}

/// Whether the `#[cfg(..)]` / `#![cfg(..)]` attribute `trimmed` is provably
/// true in a plain `cargo test` of the package (RIPR-SPEC-0279, #12230).
fn attribute_gate_is_provably_true(trimmed: &str, defaults: Option<&BTreeSet<String>>) -> bool {
    let Some(defaults) = defaults else {
        return false;
    };
    attribute_path_and_optional_args(trimmed)
        .filter(|(path, _)| *path == "cfg")
        .and_then(|(_, args)| args)
        .is_some_and(|args| gate_is_provably_true(args, defaults))
}

/// Whether the cfg predicate `predicate` is true when exactly the `defaults`
/// features are on. Only "provably true" answers; every other result,
/// unparsable text included, is false. `not(..)` is never true: a feature
/// outside the default set can be switched on by a workspace sibling or
/// `--features`, and one inside it off by `--no-default-features`, so no
/// negation is resolved (#8639 false-clean risk).
fn gate_is_provably_true(predicate: &str, defaults: &BTreeSet<String>) -> bool {
    gate_is_provably_true_in(predicate, defaults, "doctest")
}

/// Whether the `#[cfg(..)]` / `#![cfg(..)]` attribute `attribute` is provably
/// true when a plain `cargo test` compiles the package's test targets: the
/// same rule as a doc example's gate (RIPR-SPEC-0279), with `test` in place
/// of `doctest` as the build's own flag (#8780). `None` defaults (no readable
/// manifest), a `cfg_attr`, a negation, a target or custom atom and
/// unparsable text all answer false, except the negation of a WebAssembly
/// target (#17399) and an `any(..)` naming both `unix` and `windows` (#22552)
/// on a native host build ([`NATIVE_HOST_TEST_BUILD`]).
pub(crate) fn test_gate_is_default_enabled(
    attribute: &str,
    defaults: Option<&BTreeSet<String>>,
) -> bool {
    let Some(defaults) = defaults else {
        return false;
    };
    let attribute = attribute.trim();
    match attribute_path_and_optional_args(attribute) {
        Some(("cfg", Some(args))) => gate_is_provably_true_in(args, defaults, "test"),
        Some(("cfg_attr", Some(args))) => {
            !attribute.starts_with("#!")
                && defaults.contains(NATIVE_HOST_TEST_BUILD)
                && cfg_attr_applies_nothing_on_native_host(args)
        }
        _ => false,
    }
}

/// Whether `cfg_attr(args)` is dropped on every native host: its predicate is
/// one [`gate_is_false_on_native_host`] accepts (#20686). One that would make
/// the item a test there (`cfg_attr(target_family = "wasm", test)`) answers
/// false, because on the host that function is no test at all.
fn cfg_attr_applies_nothing_on_native_host(args: &str) -> bool {
    let Some(operands) = split_top_level_operands(args) else {
        return false;
    };
    let Some((predicate, applied)) = operands.split_first() else {
        return false;
    };
    gate_is_false_on_native_host(predicate)
        && applied.iter().all(|attribute| {
            let path = attribute.split(['(', '=']).next().unwrap_or(attribute);
            path.rsplit("::")
                .next()
                .is_some_and(|name| name.trim().trim_start_matches("r#") != "test")
        })
}

/// Whether a hint-only `cfg_attr` predicate is provably on in a plain `cargo
/// test` build (#15274, #7724). Used when owner-pin nesting sees a `cfg_attr`
/// that cannot remove the item but may still name a feature or `test`.
pub(crate) fn cfg_attr_hint_only_holds_by_default(
    attribute: &str,
    defaults: Option<&BTreeSet<String>>,
) -> bool {
    let Some(defaults) = defaults else {
        return false;
    };
    if !crate::analysis::facts::cfg_predicates::cfg_attr_cannot_gate_item(attribute) {
        return false;
    }
    let Some((path, args)) = attribute_path_and_optional_args(attribute.trim()) else {
        return false;
    };
    if path != "cfg_attr" {
        return false;
    };
    let Some(args) = args else {
        return false;
    };
    let Some(operands) = split_top_level_operands(args) else {
        return false;
    };
    let Some(predicate) = operands.first() else {
        return false;
    };
    gate_is_provably_true_in(predicate, defaults, "test")
}

/// Marker in a test target's default set (never a Cargo feature name, which
/// cannot hold a space or parenthesis): the plain `cargo test` builds for
/// the host, as no in-checkout Cargo configuration selects another target
/// (`MemberCrates::default_test_features`, #17399).
pub(crate) const NATIVE_HOST_TEST_BUILD: &str = "cfg(native host build)";

/// Marker in a test target's default set for a `cfg` predicate that every
/// build under consideration satisfies (#22553): the changed function sits
/// under it, so a build without it holds no changed function to test.
pub(crate) fn satisfied_condition(predicate: &str) -> String {
    let mut in_quote = false;
    let text: String = predicate
        .chars()
        .filter(|ch| {
            in_quote ^= *ch == '"';
            in_quote || !ch.is_whitespace()
        })
        .collect();
    format!("cfg({text})")
}

/// The function and the operands of a predicate such as `any(..)`; `None` for
/// an option (`unix`, `feature = "x"`).
pub(crate) fn cfg_operands(predicate: &str) -> Option<(&str, Vec<&str>)> {
    let (function, rest) = predicate.trim().split_once('(')?;
    let function = function.trim();
    let operands = split_top_level_operands(rest.trim_end().strip_suffix(')')?)?;
    (!function.contains('=')).then_some((function, operands))
}

/// The operands of a predicate that is one `all(..)` list, which is true only
/// when each of them is.
pub(crate) fn top_level_all_operands(predicate: &str) -> Option<Vec<&str>> {
    let (function, rest) = predicate.trim().split_once('(')?;
    (function.trim() == "all").then_some(())?;
    split_top_level_operands(rest.trim_end().strip_suffix(')')?)
}

/// Target atoms false on every host a plain `cargo test` executes on: a
/// WebAssembly target needs a configured runner and an explicit `--target`
/// or `[build] target`, so a native host never has these values (#17399).
pub(crate) const NON_HOST_TARGET_ATOMS: &[(&str, &str)] = &[
    ("target_family", "wasm"),
    ("target_arch", "wasm32"),
    ("target_arch", "wasm64"),
];

/// Whether `predicate` is false on every native host: one of
/// [`NON_HOST_TARGET_ATOMS`], an `any(..)` of only such predicates, or an
/// `all(..)` with at least one. Every other predicate answers false.
fn gate_is_false_on_native_host(predicate: &str) -> bool {
    let predicate = predicate.trim();
    let paren = predicate.find('(').unwrap_or(predicate.len());
    if let Some((key, value)) = predicate
        .split_once('=')
        .filter(|(key, _)| key.len() < paren)
    {
        let (key, value) = (key.trim(), value.trim());
        return value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .is_some_and(|value| NON_HOST_TARGET_ATOMS.contains(&(key, value)));
    }
    let Some((function, rest)) = predicate.split_once('(') else {
        return false;
    };
    let Some(operands) = rest
        .trim_end()
        .strip_suffix(')')
        .and_then(split_top_level_operands)
    else {
        return false;
    };
    match function.trim() {
        "any" => {
            !operands.is_empty()
                && operands
                    .iter()
                    .all(|operand| gate_is_false_on_native_host(operand))
        }
        "all" => operands
            .iter()
            .any(|operand| gate_is_false_on_native_host(operand)),
        _ => false,
    }
}

/// Whether an `any(..)` of `operands` is true on every native host because it
/// names both target families one can have (#22552): `unix` or
/// `target_family = "unix"`, and `windows` or `target_family = "windows"`.
fn operands_name_both_native_families(operands: &[&str]) -> bool {
    ["unix", "windows"].iter().all(|family| {
        operands.iter().any(|operand| {
            operand == family
                || operand.split_once('=').is_some_and(|(key, value)| {
                    key.trim() == "target_family"
                        && value
                            .trim()
                            .strip_prefix('"')
                            .and_then(|value| value.strip_suffix('"'))
                            == Some(*family)
                })
        })
    })
}

/// Whether the plain `#[cfg(..)]` attribute `attribute` is false on every
/// native host (#17829): its predicate is one [`gate_is_false_on_native_host`]
/// accepts, such as `target_family = "wasm"` or
/// `all(target_family = "wasm", not(target_os = "wasi"))`. The item it gates
/// is not compiled by a plain `cargo test` that builds for the host. The
/// caller establishes that build ([`NATIVE_HOST_TEST_BUILD`]). An inner
/// `#![cfg(..)]`, a `cfg_attr` and unparsable text answer false.
pub(crate) fn cfg_gate_is_off_on_native_host(attribute: &str) -> bool {
    let attribute = attribute.trim();
    !attribute.starts_with("#!")
        && attribute_path_and_optional_args(attribute)
            .filter(|(path, _)| *path == "cfg")
            .and_then(|(_, args)| args)
            .is_some_and(gate_is_false_on_native_host)
}

/// [`gate_is_provably_true`] for a build whose own flag is `ambient`
/// (`doctest` for a doc example, `test` for a test target). A test target's
/// `not(..)` of a predicate false on every native host, and its `any(..)`
/// naming both `unix` and `windows`, are true when the defaults carry
/// [`NATIVE_HOST_TEST_BUILD`]. A predicate the defaults mark as satisfied
/// ([`satisfied_condition`]) is true as written; no other negation or target
/// atom resolves.
fn gate_is_provably_true_in(predicate: &str, defaults: &BTreeSet<String>, ambient: &str) -> bool {
    let predicate = predicate.trim();
    if predicate == ambient {
        return true;
    }
    if ambient == "test" && defaults.contains(&satisfied_condition(predicate)) {
        return true;
    }
    let paren = predicate.find('(').unwrap_or(predicate.len());
    if let Some((key, value)) = predicate
        .split_once('=')
        .filter(|(key, _)| key.len() < paren)
    {
        let (key, value) = (key.trim(), value.trim());
        return key == "feature"
            && value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .is_some_and(|name| {
                    !name.is_empty()
                        && !name.contains(['"', '\\', ' ', '(', ')'])
                        && defaults.contains(name)
                });
    }
    let Some((function, rest)) = predicate.split_once('(') else {
        return false;
    };
    let Some(operands) = rest.trim_end().strip_suffix(')') else {
        return false;
    };
    let Some(operands) = split_top_level_operands(operands) else {
        return false;
    };
    match function.trim() {
        "not" => {
            ambient == "test"
                && defaults.contains(NATIVE_HOST_TEST_BUILD)
                && matches!(operands.as_slice(), [operand] if gate_is_false_on_native_host(operand))
        }
        "all" => {
            !operands.is_empty()
                && operands
                    .iter()
                    .all(|operand| gate_is_provably_true_in(operand, defaults, ambient))
        }
        "any" => {
            (ambient == "test"
                && defaults.contains(NATIVE_HOST_TEST_BUILD)
                && operands_name_both_native_families(&operands))
                || operands
                    .iter()
                    .any(|operand| gate_is_provably_true_in(operand, defaults, ambient))
        }
        _ => false,
    }
}

/// The comma-separated operands of an `all(..)` / `any(..)` list at the top
/// nesting level; `None` for unbalanced parentheses or a quote that does not
/// close. A trailing comma is allowed, an empty operand elsewhere is not.
fn split_top_level_operands(text: &str) -> Option<Vec<&str>> {
    let mut operands = Vec::new();
    let (mut depth, mut start, mut in_quote) = (0usize, 0usize, false);
    for (position, ch) in text.char_indices() {
        match ch {
            '"' => in_quote = !in_quote,
            '(' if !in_quote => depth += 1,
            ')' if !in_quote => depth = depth.checked_sub(1)?,
            ',' if !in_quote && depth == 0 => {
                operands.push(text.get(start..position)?.trim());
                start = position + 1;
            }
            _ => {}
        }
    }
    if in_quote || depth != 0 {
        return None;
    }
    let last = text.get(start..)?.trim();
    if !last.is_empty() {
        operands.push(last);
    }
    (!operands.iter().any(|operand| operand.is_empty())).then_some(operands)
}

/// Whether the predicate in a Cargo `[target.'cfg(..)'.…]` table key is
/// provably active for a plain host `cargo test` build (#21894).
pub(crate) fn cargo_target_cfg_predicate_is_active(
    predicate: &str,
    _consumer_defaults: &BTreeSet<String>,
    native_host_test_build: bool,
) -> bool {
    if !native_host_test_build {
        return false;
    }
    target_cfg_predicate_holds(predicate) == Some(true)
}

fn target_cfg_predicate_holds(predicate: &str) -> Option<bool> {
    let predicate = predicate.trim();
    // `[target.'cfg(..)']` keys are evaluated like `rustc --print cfg`: no `test`
    // flag and no `feature = "..."` predicates.
    if predicate == "test" {
        return Some(false);
    }
    let paren = predicate.find('(').unwrap_or(predicate.len());
    if let Some((key, value)) = predicate
        .split_once('=')
        .filter(|(key, _)| key.len() < paren)
    {
        let key = key.trim();
        if key == "feature" {
            return Some(false);
        }
        let value = value.trim();
        return host_cfg_key_value_holds(key, value);
    }
    if let Some(atom) = host_cfg_atom_holds(predicate) {
        return Some(atom);
    }
    if gate_is_false_on_native_host(predicate) {
        return Some(false);
    }
    let (function, rest) = predicate.split_once('(')?;
    let operands = rest.trim_end().strip_suffix(')')?;
    let operands = split_top_level_operands(operands)?;
    match function.trim() {
        "not" => {
            if operands.len() != 1 {
                return None;
            }
            target_cfg_predicate_holds(operands[0]).map(|value| !value)
        }
        "all" => {
            if operands.is_empty() {
                return Some(true);
            }
            let mut unknown = false;
            for operand in &operands {
                match target_cfg_predicate_holds(operand) {
                    Some(false) => return Some(false),
                    None => unknown = true,
                    Some(true) => {}
                }
            }
            if unknown { None } else { Some(true) }
        }
        "any" => {
            if operands.is_empty() {
                return Some(false);
            }
            let mut unknown = false;
            for operand in &operands {
                match target_cfg_predicate_holds(operand) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => unknown = true,
                }
            }
            if unknown { None } else { Some(false) }
        }
        _ => None,
    }
}

/// Bare cfg options rustc defines for target-table keys (`unix`, `windows`).
/// Names such as `linux` are not Cargo target predicates unless written as
/// `target_os = "linux"`.
fn host_cfg_atom_holds(atom: &str) -> Option<bool> {
    match atom {
        "unix" => Some(cfg!(unix)),
        "windows" => Some(cfg!(windows)),
        _ => None,
    }
}

fn host_cfg_key_value_holds(key: &str, value: &str) -> Option<bool> {
    let value = value
        .strip_prefix('"')
        .and_then(|quoted| quoted.strip_suffix('"'))?;
    match key {
        "target_os" => Some(
            (cfg!(target_os = "linux") && value == "linux")
                || (cfg!(target_os = "windows") && value == "windows")
                || (cfg!(target_os = "macos") && value == "macos"),
        ),
        "target_family" => {
            Some((cfg!(unix) && value == "unix") || (cfg!(windows) && value == "windows"))
        }
        "target_arch" => Some(value == std::env::consts::ARCH),
        _ => None,
    }
}

enum AttributeCfgFamily {
    Cfg,
    CfgAttr,
    Other,
}

fn attribute_cfg_family(trimmed: &str) -> AttributeCfgFamily {
    let Some((path, _)) = attribute_path_and_optional_args(trimmed) else {
        // An attribute whose arguments do not balance is not read; one that
        // starts like a cfg gate is refused rather than let through.
        let body = attribute_bracket_body(trimmed).unwrap_or(trimmed);
        let body = body
            .trim_start()
            .trim_start_matches(['#', '!', '['])
            .trim_start();
        return if body.starts_with("cfg_attr") {
            AttributeCfgFamily::CfgAttr
        } else if body.starts_with("cfg") {
            AttributeCfgFamily::Cfg
        } else {
            AttributeCfgFamily::Other
        };
    };
    match path {
        "cfg" => AttributeCfgFamily::Cfg,
        "cfg_attr" => AttributeCfgFamily::CfgAttr,
        _ => AttributeCfgFamily::Other,
    }
}

/// True only for `#[cfg(doctest)]`, active when rustdoc runs doctests.
fn attribute_is_cfg_doctest(trimmed: &str) -> bool {
    let Some((path, args)) = attribute_path_and_optional_args(trimmed) else {
        return false;
    };
    path == "cfg"
        && args.is_some_and(|args| {
            let collapsed: String = args.split_whitespace().collect();
            rust_ident_name(&collapsed) == "doctest"
        })
}

fn attribute_path_and_optional_args(trimmed: &str) -> Option<(&str, Option<&str>)> {
    let body = attribute_bracket_body(trimmed)?;
    let body = body.trim_start();
    let path_end = body
        .find(|c: char| c == '(' || c.is_whitespace())
        .unwrap_or(body.len());
    let path = rust_ident_name(body.get(..path_end)?.trim());
    let rest = body.get(path_end..)?.trim_start();
    let Some(rest) = rest.strip_prefix('(') else {
        return Some((path, None));
    };
    let mut depth = 1usize;
    for (position, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((path, Some(rest.get(..position)?.trim())));
                }
            }
            _ => {}
        }
    }
    None
}

fn attribute_bracket_body(trimmed: &str) -> Option<&str> {
    let mut rest = trimmed.trim_start().strip_prefix('#')?;
    rest = rest.strip_prefix('!').unwrap_or(rest);
    rest = rest.trim_start().strip_prefix('[')?;
    let mut depth = 1usize;
    for (position, ch) in rest.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(rest.get(..position)?.trim());
                }
            }
            _ => {}
        }
    }
    None
}

fn whole_line_attribute(trimmed: &str) -> bool {
    let Some(body) = trimmed.strip_prefix("#[") else {
        return false;
    };
    let mut depth = 1usize;
    for (position, ch) in body.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    let rest = body[position + 1..].trim();
                    return rest.is_empty() || rest.starts_with("//");
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether an attribute line carries doc metadata (`#[doc ..]` or a
/// `cfg_attr(.., doc = ..)`), as opposed to a name that merely contains `doc`.
fn attribute_bears_doc_metadata(trimmed: &str) -> bool {
    if !trimmed.starts_with("#[") {
        return false;
    }
    // Whitespace is insignificant between `#[` and the path and around `=`
    // (`#[ doc = ".."]` is a doc fragment), so compare the compacted text.
    let compact: String = trimmed.split_whitespace().collect();
    compact.starts_with("#[doc") || compact.contains(",doc=")
}

/// Whether the doc run `lines[start..end]` shares its item's document with
/// another `///` run or a doc-bearing attribute (`#[doc = ..]`,
/// `#[cfg_attr(.., doc = ..)]`), before or after it.
fn shares_its_document(lines: &[&str], start: usize, end: usize) -> bool {
    let doc_fragment = |line: &str| {
        let trimmed = line.trim_start();
        outer_doc_text(line).is_some() || attribute_bears_doc_metadata(trimmed)
    };
    let after = lines
        .iter()
        .skip(end)
        .take_while(|line| is_between_doc_and_item(line))
        .any(|line| doc_fragment(line));
    let before = lines[..start]
        .iter()
        .rev()
        .take_while(|line| is_between_doc_and_item(line))
        .any(|line| doc_fragment(line));
    after || before
}

type FencedBlock<'a> = (usize, &'a str, Vec<String>);

/// The fenced blocks of one doc run, as (fence line, info, restored code).
/// An unclosed fence yields nothing. So does a run where the backticks may
/// not open a code block: an HTML comment (a commented-out example), an
/// HTML block, a `~~~` fence that may wrap them, a tab-indented line, or a
/// fence line indented four or more spaces (an indented code block). The
/// scanner does not model Markdown block structure, so it refuses rather
/// than guesses.
fn run_examples<'a>(run: &[&'a str], first_line: usize) -> Vec<FencedBlock<'a>> {
    let markdown_context = run
        .iter()
        .filter_map(|line| outer_doc_text(line))
        .any(|text| {
            let trimmed = text.trim_start();
            let indent = text.len() - trimmed.len();
            text.contains("<!--")
                || opens_html_block(trimmed)
                || trimmed.starts_with("~~~")
                || text.starts_with('\t')
                || (indent >= 4 && trimmed.starts_with("```"))
        });
    if markdown_context {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    let mut open: Option<(usize, usize, &str, Vec<String>)> = None;
    for (offset, line) in run.iter().enumerate() {
        let Some(text) = outer_doc_text(line) else {
            continue;
        };
        let line_number = first_line + offset;
        let trimmed = text.trim_start();
        let ticks = trimmed.chars().take_while(|c| *c == '`').count();
        match open.take() {
            None => {
                if ticks >= 3 {
                    open = Some((line_number, ticks, trimmed[ticks..].trim(), Vec::new()));
                }
            }
            Some((fence_line, fence_ticks, info, mut code)) => {
                if ticks >= fence_ticks && trimmed[ticks..].trim().is_empty() {
                    blocks.push((fence_line, info, code));
                } else {
                    code.push(restore_hidden(text));
                    open = Some((fence_line, fence_ticks, info, code));
                }
            }
        }
    }
    blocks
}

/// A line starting with a tag (`<details>`, `</div>`) may open a CommonMark
/// HTML block, inside which backticks are raw HTML that rustdoc does not
/// run. An autolink (`<https://..>`, `<a@b.c>`) opens none.
fn opens_html_block(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix('<') else {
        return false;
    };
    let tag_start = rest
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '/');
    // An autolink holds no whitespace; `<img src="https://..">` is a tag.
    let link = rest.split('>').next().is_some_and(|inner| {
        !inner.contains(char::is_whitespace) && (inner.contains("://") || inner.contains('@'))
    });
    tag_start && !link
}

/// rustdoc compiles a hidden line (`# code`, or a bare `#`) without the
/// marker and reads `##` as a literal `#`.
fn restore_hidden(text: &str) -> String {
    let trimmed = text.trim_start();
    let indent = &text[..text.len() - trimmed.len()];
    if trimmed == "#" {
        String::new()
    } else if let Some(rest) = trimmed.strip_prefix("# ") {
        format!("{indent}{rest}")
    } else if trimmed.starts_with("##") {
        format!("{indent}{}", &trimmed[1..])
    } else {
        text.to_string()
    }
}

/// Whether a fence's info string leaves the block a runnable Rust test.
fn runnable_fence(info: &str) -> bool {
    info.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .all(|word| RUNNABLE_FENCE_WORDS.contains(&word))
}

/// Whether the code declares `fn main`, which rustdoc runs unwrapped.
fn declares_main(code: &[String]) -> bool {
    code.iter()
        .any(|line| declared_fn_name(line).is_some_and(|name| name == "main"))
}

#[cfg(test)]
mod tests;
