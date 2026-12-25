#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Tests for removed-only TypeScript probes (#7689, RIPR-SPEC-0156): a
//! deleted behavior line no added line pairs with is base-side evidence on
//! its owner, never nothing and never a candidate edit target.

use super::*;
use crate::domain::{ExposureClass, SourceCurrentness};

const TEST_SOURCE: &str = "import { expect } from \"chai\";\nimport { cappedTotal, Cart } from \"../src/cart\";\n\ndescribe(\"cart\", () => {\n  it(\"caps the total\", () => {\n    expect(cappedTotal([80, 50])).to.equal(100);\n    expect(new Cart().capped(150)).to.equal(100);\n  });\n});\n";

/// One file's diff written as its lines, each opened by ` `, `-` or `+`.
/// The candidate source is the kept and added lines, so the diff and the
/// source on disk cannot disagree.
fn diff_and_source(lines: &[&str]) -> Result<(String, String), String> {
    let mut old_count = 0;
    let mut new_count = 0;
    let mut source = String::new();
    for line in lines {
        match line.chars().next() {
            Some(' ') => {
                old_count += 1;
                new_count += 1;
                source.push_str(&line[1..]);
                source.push('\n');
            }
            Some('-') => old_count += 1,
            Some('+') => {
                new_count += 1;
                source.push_str(&line[1..]);
                source.push('\n');
            }
            _ => {
                return Err(format!(
                    "diff line must open with ' ', '-' or '+': {line:?}"
                ));
            }
        }
    }
    let mut diff = format!(
        "diff --git a/src/cart.ts b/src/cart.ts\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -1,{old_count} +1,{new_count} @@\n"
    );
    for line in lines {
        diff.push_str(line);
        diff.push('\n');
    }
    Ok((diff, source))
}

/// Runs the adapter over the diff in a mocha package and returns every
/// finding.
fn analyze(label: &str, lines: &[&str]) -> Result<Vec<Finding>, String> {
    analyze_with_test(label, lines, TEST_SOURCE)
}

/// [`analyze`] with another test file.
fn analyze_with_test(
    label: &str,
    lines: &[&str],
    test_source: &str,
) -> Result<Vec<Finding>, String> {
    let (diff, source) = diff_and_source(lines)?;
    let root = super::tests::ts_unique_tempdir(label)?;
    let write =
        |path: &str, contents: &str| super::tests::ts_write_file(&root.join(path), contents);
    write(
        "package.json",
        r#"{"name":"pkg","scripts":{"test":"mocha"},"devDependencies":{"mocha":"^12.0.0","chai":"^6.0.0"}}"#,
    )?;
    write("src/cart.ts", &source)?;
    write("test/cart.test.ts", test_source)?;
    let changed_files = crate::analysis::diff::parse_unified_diff(&diff);
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let result = TypeScriptAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    Ok(result?.findings)
}

/// Each base-side finding as (line, owner name, currentness).
fn base_side(findings: &[Finding]) -> Vec<(usize, String, SourceCurrentness)> {
    findings
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
        .map(|finding| {
            (
                finding.probe.location.line,
                finding
                    .probe
                    .owner
                    .as_ref()
                    .map(|owner| owner.0.rsplit("::").next().unwrap_or_default().to_string())
                    .unwrap_or_default(),
                finding.source_currentness,
            )
        })
        .collect()
}

fn record(line: usize, owner: &str) -> (usize, String, SourceCurrentness) {
    (line, owner.to_string(), SourceCurrentness::BaseDeleted)
}

/// A statement deleted from a live function, with nothing added, is a
/// `base_deleted` record on that function at its projected line.
#[test]
fn pure_deletion_is_base_side_evidence_on_its_owner() -> Result<(), String> {
    let findings = analyze(
        "pure-deletion",
        &[
            " const CAP = 100;",
            " ",
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, CAP);",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(5, "cappedTotal")],
        "{findings:?}"
    );
    let finding = findings
        .iter()
        .find(|finding| finding.source_currentness.is_base_side())
        .ok_or("no base-side finding")?;
    assert_eq!(
        finding.probe.before.as_deref().map(str::trim),
        Some("total = Math.min(total, CAP);")
    );
    assert_eq!(finding.probe.after, None);
    assert!(!finding.is_candidate_actionable());
    Ok(())
}

/// #7587's shape in TypeScript: the comment above the deleted line is
/// re-added at column 0 and pairs with the old comment by content, so no
/// added line pairs with the deleted clamp.
#[test]
fn deleted_line_beside_a_moved_comment_is_base_side_evidence() -> Result<(), String> {
    let findings = analyze(
        "moved-comment",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  // clamp to the cap",
            "-  total = Math.min(total, 100);",
            "+// clamp to the cap",
            "   return total;",
            " }",
        ],
    )?;
    // Every removed line of a block shares the new-side line where its added
    // run starts, here the re-added comment.
    assert_eq!(
        base_side(&findings),
        vec![record(3, "cappedTotal")],
        "{findings:?}"
    );
    Ok(())
}

/// An even block pairs every removed line with an added one, so the old
/// line is read through its replacement and leaves no base-side record.
#[test]
fn even_block_leaves_no_base_side_record() -> Result<(), String> {
    let findings = analyze(
        "even-block",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, 100);",
            "+  total = Math.min(total, 99);",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|finding| finding.probe.location.line == 3),
        "the replacement keeps its candidate finding: {findings:?}"
    );
    Ok(())
}

/// A statement replaced by an empty statement is removed all the same: the
/// `;` carries no behavior, so it does not stand in for the old line, and
/// the removal is a `base_deleted` record on the live function (#15335).
#[test]
fn statement_replaced_by_an_empty_statement_is_base_side_evidence() -> Result<(), String> {
    let findings = analyze(
        "empty-statement",
        &[
            " const CAP = 100;",
            " ",
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, CAP);",
            "+  ;",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(5, "cappedTotal")],
        "{findings:?}"
    );
    let finding = findings
        .iter()
        .find(|finding| finding.source_currentness.is_base_side())
        .ok_or("no base-side finding")?;
    assert_eq!(
        finding.probe.before.as_deref().map(str::trim),
        Some("total = Math.min(total, CAP);")
    );
    assert!(!finding.is_candidate_actionable());
    let commented = analyze(
        "commented-empty-statement",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, 100);",
            "+  ; // no clamp for now",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&commented),
        vec![record(3, "cappedTotal")],
        "{commented:?}"
    );
    Ok(())
}

/// A replacement that still runs behavior keeps the pairing, a reflowed
/// call whose last argument line becomes a bare `);` keeps it too, an
/// initializer joined onto its declaration line leaves a blank behind but
/// still runs, and a removed comment replaced by `;` was never behavior:
/// none leaves a record.
#[test]
fn empty_statement_counterpart_needs_a_removed_behavior_line() -> Result<(), String> {
    let reflowed = analyze(
        "reflowed-call",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total,",
            "-    100);",
            "+  total = Math.min(total, 100",
            "+  );",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&reflowed), Vec::new(), "{reflowed:?}");
    let joined = analyze(
        "joined-initializer",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  const cap =",
            "-    Math.min(total, 100);",
            "+  const cap = Math.min(total, 100);",
            "+",
            "   return cap;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&joined), Vec::new(), "{joined:?}");
    let behavior = analyze(
        "behavior-replacement",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, 100);",
            "+  total = Math.min(total, 100) + 0;",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&behavior), Vec::new(), "{behavior:?}");
    let comment = analyze(
        "comment-replacement",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  // clamp to the cap",
            "+  ;",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&comment), Vec::new(), "{comment:?}");
    Ok(())
}

/// A whole deleted function deletes its owner; its body is not given to the
/// function that now stands where it was.
#[test]
fn deleted_function_body_is_not_given_to_a_neighbour() -> Result<(), String> {
    let findings = analyze(
        "deleted-function",
        &[
            "-export function clamp(total: number): number {",
            "-  total = Math.min(total, 100);",
            "-  return total;",
            "-}",
            "-",
            " export function cappedTotal(items: number[]): number {",
            "   const total = items.reduce((sum, item) => sum + item, 0);",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A deleted method inside a class that lives on is lost with its header;
/// a line deleted from a live method stays that method's.
#[test]
fn deleted_method_is_lost_and_live_method_keeps_its_line() -> Result<(), String> {
    let findings = analyze(
        "class-methods",
        &[
            " export class Cart {",
            "-  clamp(total: number): number {",
            "-    total = Math.min(total, 100);",
            "-    return total;",
            "-  }",
            "   capped(total: number): number {",
            "-    total = Math.min(total, 100);",
            "     return total;",
            "   }",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(3, "capped")],
        "{findings:?}"
    );
    Ok(())
}

/// An added line interrupting a deleted function's body does not hide the
/// deleted header: the walk follows old-file order.
#[test]
fn interrupted_deleted_function_body_is_not_given_to_a_neighbour() -> Result<(), String> {
    let findings = analyze(
        "interrupted-deleted",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  return items.length;",
            "-}",
            "-function clamp(total: number): number {",
            "-  total = Math.min(total, 100);",
            "+  const size = items.length;",
            "-  return total * 2;",
            "+  return size;",
            " }",
        ],
    )?;
    assert!(
        !findings
            .iter()
            .any(|finding| finding.source_currentness.is_base_side()
                && finding
                    .probe
                    .before
                    .as_deref()
                    .is_some_and(|text| text.contains("Math.min") || text.contains("total * 2"))),
        "the deleted clamp body has no live owner: {findings:?}"
    );
    Ok(())
}

/// A callback deleted from a live function is not an owner: its body lines
/// belong to the function that held the call.
#[test]
fn deleted_callback_body_stays_with_the_live_function() -> Result<(), String> {
    let findings = analyze(
        "deleted-callback",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = 0;",
            "-  items.forEach((item) => {",
            "-    total += item;",
            "-  });",
            "   return Math.min(total, 100);",
            " }",
        ],
    )?;
    let owners: Vec<String> = base_side(&findings)
        .into_iter()
        .map(|(_, owner, _)| owner)
        .collect();
    assert!(!owners.is_empty(), "{findings:?}");
    assert!(
        owners.iter().all(|owner| owner == "cappedTotal"),
        "{findings:?}"
    );
    Ok(())
}

/// A header whose types changed pairs with its replacement, so the function
/// is live and its deleted body line keeps its record.
#[test]
fn deleted_body_line_under_a_type_only_header_edit_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "type-only-header",
        &[
            "-export function cappedTotal(items: number[]): number {",
            "+export function cappedTotal(items: readonly number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, 100);",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(3, "cappedTotal")],
        "{findings:?}"
    );
    Ok(())
}

/// The same text re-added elsewhere in the file is movement evidence.
#[test]
fn deleted_line_re_added_elsewhere_is_moved_or_renamed() -> Result<(), String> {
    let findings = analyze(
        "moved-line",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  const cap = 100;",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "+  const cap = 100;",
            "   return Math.min(total, cap);",
            " }",
        ],
    )?;
    let moved: Vec<_> = base_side(&findings)
        .into_iter()
        .filter(|(_, _, currentness)| *currentness == SourceCurrentness::MovedOrRenamed)
        .collect();
    assert_eq!(moved.len(), 1, "{findings:?}");
    Ok(())
}

/// A module statement has no owner, as the same line added there has none.
#[test]
fn module_level_deletion_leaves_no_record() -> Result<(), String> {
    let findings = analyze(
        "module-level",
        &[
            "-const FLOOR = 10;",
            " export function cappedTotal(items: number[]): number {",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// Two identical deleted lines in one owner get distinct ids.
#[test]
fn repeated_deleted_line_gets_an_ordinal_id() -> Result<(), String> {
    let findings = analyze(
        "repeated",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, 100);",
            "   total = total + 1;",
            "-  total = Math.min(total, 100);",
            "   return total;",
            " }",
        ],
    )?;
    let ids: Vec<&str> = findings
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
        .map(|finding| finding.probe.id.0.as_str())
        .collect();
    assert_eq!(ids.len(), 2, "{findings:?}");
    assert_ne!(ids[0], ids[1]);
    assert!(ids[1].ends_with(".2"), "{ids:?}");
    Ok(())
}

/// The owner of every base-side record, in order.
fn base_side_owners(findings: &[Finding]) -> Vec<String> {
    base_side(findings)
        .into_iter()
        .map(|(_, owner, _)| owner)
        .collect()
}

/// An assignment whose value passes a callback is a behavior line, not a
/// named arrow function's header.
#[test]
fn deleted_assignment_holding_a_callback_is_base_side_evidence() -> Result<(), String> {
    let findings = analyze(
        "assignment-with-callback",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = 0;",
            "-  total = items.reduce((sum, item) => sum + item, 0);",
            "   return Math.min(total, 100);",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(3, "cappedTotal")],
        "{findings:?}"
    );
    Ok(())
}

/// A deleted `const x = items.map((item) => {` block is a callback inside
/// the live function: every line of it is that function's.
#[test]
fn deleted_assigned_callback_block_stays_with_the_live_function() -> Result<(), String> {
    let findings = analyze(
        "assigned-callback",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  const doubled = items.map((item) => {",
            "-    return item * 2;",
            "-  });",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side_owners(&findings),
        vec!["cappedTotal".to_string(), "cappedTotal".to_string()],
        "{findings:?}"
    );
    Ok(())
}

/// A call whose object argument opens on the call's line is not a method
/// header.
#[test]
fn deleted_call_with_an_object_argument_stays_with_the_live_function() -> Result<(), String> {
    let findings = analyze(
        "call-with-object",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  emit(\"total\", {",
            "-    size: items.length,",
            "-  });",
            "   return items.length;",
            " }",
        ],
    )?;
    let owners = base_side_owners(&findings);
    assert!(!owners.is_empty(), "{findings:?}");
    assert!(
        owners.iter().all(|owner| owner == "cappedTotal"),
        "{findings:?}"
    );
    Ok(())
}

/// A deleted `if` block leads on to the function that held it.
#[test]
fn deleted_control_block_stays_with_the_live_function() -> Result<(), String> {
    let findings = analyze(
        "control-block",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.length;",
            "-  if (total > 100) {",
            "-    total = 100;",
            "-  }",
            "   return total;",
            " }",
        ],
    )?;
    let owners = base_side_owners(&findings);
    assert!(
        base_side(&findings)
            .iter()
            .any(|(_, owner, _)| owner == "cappedTotal"),
        "the clamp inside the deleted block is the function's: {findings:?}"
    );
    assert!(
        owners.iter().all(|owner| owner == "cappedTotal"),
        "{findings:?}"
    );
    Ok(())
}

/// A method whose parameter list Prettier wrapped is still a header: when
/// it is deleted, its lines are not given to the object that held it.
#[test]
fn deleted_method_with_a_wrapped_signature_records_nothing() -> Result<(), String> {
    let findings = analyze(
        "wrapped-signature",
        &[
            " export const api = {",
            "   size: 100,",
            "-  save(",
            "-    id: string,",
            "-  ) {",
            "-    persist(id);",
            "-  },",
            " };",
            " export function cappedTotal(items: number[]): number {",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// Git lists a block's removed lines before its added ones, so a header
/// whose types changed and the body line deleted under it both project to
/// the replacement header's line. The function lives on and keeps the line.
#[test]
fn deleted_line_under_a_replaced_header_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "replaced-header",
        &[
            "-export function cappedTotal(items: number[]): number {",
            "-  audit(items);",
            "+export function cappedTotal(items: readonly number[]): number {",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(1, "cappedTotal")],
        "{findings:?}"
    );
    Ok(())
}

#[test]
fn owner_headers_are_told_from_lines_that_only_hold_a_callback() {
    for header in [
        "export function cappedTotal(items: number[]): number {",
        "  async *pages() {",
        "  capped(total: number): number {",
        "  subscribe(listener: (state: State) => void): () => void {",
        "export const cappedTotal = (items: number[]): number => {",
        "const load = async (id: string) => {",
        "  handler = (event: Event) => {",
        "  onClick: (event) => {",
        "const parse: Parser = (text) => {",
        "export class Cart {",
        "  save({ id }: { id: string }) {",
        "  configure(opts = {}) {",
        "  onSave: (opts = {}) => {",
        "export const pick = <T extends Record<string, unknown>>(obj: T) => {",
        "const handler = function (request) {",
        "  save: function (id) {",
        "const f: <T = string>(a: T) => void = (a) => {",
        "export default function (",
        "export default class {",
        "export default (x) => {",
        "  get = (id) => {",
        "  set = (id) => {",
        "  get total() {",
        "  set total(value) {",
    ] {
        assert!(super::deleted_lines::opens_an_owner(header), "{header}");
    }
    for line in [
        "  total = items.reduce((sum, item) => sum + item, 0);",
        "  const doubled = items.map((item) => {",
        "  let found = items.find((item) => item.id === id);",
        "  const message = \"a => b\";",
        "  items.forEach((item) => {",
        "  setState({",
        "  post(url, {",
        "  setTimeout(function () {",
        "  const listener: (state: State) => void = noop;",
        "  if (total > 100) {",
        "  doThing(); {",
    ] {
        assert!(!super::deleted_lines::opens_an_owner(line), "{line}");
    }
}

/// A method whose parameters hold a brace (a destructured parameter, an
/// object default, an inline object type) is still a header: deleted, its
/// body is not given to the object that held it.
#[test]
fn deleted_method_with_a_brace_in_its_parameters_records_nothing() -> Result<(), String> {
    let findings = analyze(
        "brace-parameters",
        &[
            " export const api = {",
            "   size: 100,",
            "-  save({ id }: { id: string }) {",
            "-    persist(id);",
            "-  },",
            " };",
            " export function cappedTotal(items: number[]): number {",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A comment inside a wrapped signature does not hide the header.
#[test]
fn deleted_wrapped_signature_with_a_comment_records_nothing() -> Result<(), String> {
    let findings = analyze(
        "wrapped-signature-comment",
        &[
            " export const api = {",
            "   size: 100,",
            "-  save(",
            "-    id: string, // record id",
            "-  ) {",
            "-    persist(id);",
            "-  },",
            " };",
            " export function cappedTotal(items: number[]): number {",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A header replaced by a differently named one is a different owner: the
/// old function's deleted body is not the new function's evidence.
#[test]
fn deleted_body_under_a_renamed_header_is_not_the_new_owners() -> Result<(), String> {
    let findings = analyze(
        "renamed-header",
        &[
            "-export function oldTotal(items: number[]): number {",
            "-  audit(items);",
            "+export function cappedTotal(items: number[]): number {",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// #7705 shape 3: a typed binding whose type is itself a generic function
/// (`const f: <T = string>(a: T) => void = (a) => {`) still opens an owner.
/// `plain_assignment` must skip the `=` inside `<T = string>`, or the header
/// is missed and a type-only header edit drops the deleted body line.
#[test]
fn deleted_body_under_a_type_parameter_default_header_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "type-param-default",
        &[
            "-export const cappedTotal: <T = number[]>(items: T) => number = (items) => {",
            "-  audit(items);",
            "+export const cappedTotal: <T = readonly number[]>(items: T) => number = (items) => {",
            "   return items.length;",
            " };",
        ],
    )?;
    let base = base_side(&findings);
    assert_eq!(base, vec![record(1, "cappedTotal")], "{findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// #7705 shape 9: an anonymous default function has no `owner_name`, but a
/// type-only header edit still keeps the owner live so the deleted body
/// line is recorded on it. Both headers being nameless is the same owner.
#[test]
fn deleted_body_under_an_anonymous_default_function_header_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "anon-default-function",
        &[
            "-export default function (items: number[]): number {",
            "-  audit(items);",
            "+export default function (items: readonly number[]): number {",
            "   return items.length;",
            " }",
        ],
    )?;
    let base = base_side(&findings);
    assert_eq!(base, vec![record(1, "default")], "{findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// #7705 shape 9: an anonymous default arrow is the same owner across a
/// type-only header edit, so its deleted body line is kept.
#[test]
fn deleted_body_under_an_anonymous_default_arrow_header_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "anon-default-arrow",
        &[
            "-export default (items: number[]): number => {",
            "-  audit(items);",
            "+export default (items: readonly number[]): number => {",
            "   return items.length;",
            " };",
        ],
    )?;
    let base = base_side(&findings);
    assert_eq!(base, vec![record(1, "default")], "{findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// #7705 shape 10: a class field named `get` is an owner header, not a
/// getter modifier. Deleting it with its body does not give those lines to
/// the function that held the class.
#[test]
fn deleted_class_field_named_get_is_not_given_to_the_enclosing_function() -> Result<(), String> {
    let findings = analyze(
        "class-field-named-get",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   class Cart {",
            "-    get = (id: string) => {",
            "-      audit(id);",
            "-    };",
            "   }",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// #7705 shape 1: a replacement header Prettier-wrapped so no single added
/// line opens an owner (`save(` / `id: readonly string,` / `) {`). The
/// method still lives on; the unpaired body line stays base-side on it.
#[test]
fn deleted_body_under_a_wrapped_replacement_header_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "wrapped-replacement-header",
        &[
            " export class Cart {",
            "-  save(id: string) {",
            "-    audit(id);",
            "+  save(",
            "+    id: string | number,",
            "+  ) {",
            "     persist(id);",
            "   }",
            " }",
        ],
    )?;
    let base = base_side(&findings);
    assert_eq!(base, vec![record(2, "save")], "{findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// #7705 shape 4: a wrapped return type (`): Promise<` / `string` / `> {`)
/// still joins as one header, so a type-only header edit keeps the deleted
/// body line on the live method.
#[test]
fn deleted_body_under_a_wrapped_return_type_header_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "wrapped-return-type",
        &[
            " export class Cart {",
            "-  save(id: string): Promise<",
            "-    string",
            "-  > {",
            "-    audit(id);",
            "+  save(id: string | number): Promise<",
            "+    string",
            "+  > {",
            "     return Promise.resolve(id);",
            "   }",
            " }",
        ],
    )?;
    let base = base_side(&findings);
    assert_eq!(base, vec![record(2, "save")], "{findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// #7705 shape 8: a wrapped header whose first line ends in `{` (`save({` /
/// `id,` / `}) {`) is still a header. Deleting it does not give its body to
/// the enclosing live function.
#[test]
fn deleted_wrapped_header_opening_with_a_brace_is_not_given_to_the_enclosing_function()
-> Result<(), String> {
    let findings = analyze(
        "wrapped-header-opens-with-brace",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   const api = {",
            "-    save({",
            "-      id,",
            "-    }) {",
            "-      audit(id);",
            "-    },",
            "   };",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A wrapped replacement whose parameter list contains `>=` must not let
/// that comparison cancel the open `(`, or the unpaired body line is lost.
#[test]
fn deleted_body_under_a_wrapped_header_with_a_comparison_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "wrapped-header-comparison",
        &[
            " export class Cart {",
            "-  save(",
            "-    id: string,",
            "-    limit = a >= b,",
            "-  ) {",
            "-    audit(id);",
            "+  save(",
            "+    id: string | number,",
            "+    limit = a >= b,",
            "+  ) {",
            "     persist(id);",
            "   }",
            " }",
        ],
    )?;
    let base = base_side(&findings);
    assert_eq!(base, vec![record(2, "save")], "{findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// A comparison `>` on the same line as `Promise<` must not cancel that
/// type-open, or the wrapped `Result` / `> {` close is lost and the body
/// line is dropped.
#[test]
fn deleted_body_under_a_header_with_a_comparison_then_a_type_list_keeps_its_owner()
-> Result<(), String> {
    let findings = analyze(
        "comparison-then-type-list",
        &[
            " export class Cart {",
            "-  save(limit = a > b): Promise<",
            "-    string",
            "-  > {",
            "-    audit(limit);",
            "+  save(limit = a > b): Promise<",
            "+    string | number",
            "+  > {",
            "     return Promise.resolve(limit);",
            "   }",
            " }",
        ],
    )?;
    let base = base_side(&findings);
    assert_eq!(base, vec![record(2, "save")], "{findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// A wrap that closes one type list and opens another on the same line
/// (`> | Array<`) must net to zero, or the later `> {` leaves depth open
/// and the unpaired body line is swallowed as header text.
#[test]
fn deleted_body_under_a_wrapped_union_type_header_keeps_its_owner() -> Result<(), String> {
    let findings = analyze(
        "wrapped-union-type",
        &[
            " export class Cart {",
            "-  save(): Promise<",
            "-    string",
            "-  > | Array<",
            "-    string",
            "-  > {",
            "-    audit();",
            "+  save(): Promise<",
            "+    string | number",
            "+  > | Array<",
            "+    string | number",
            "+  > {",
            "     return Promise.resolve(\"ok\");",
            "   }",
            " }",
        ],
    )?;
    let base = base_side(&findings);
    assert_eq!(base, vec![record(2, "save")], "{findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// A line deleted from the body of a kept block comment is not code.
#[test]
fn deleted_comment_body_line_records_nothing() -> Result<(), String> {
    let findings = analyze(
        "comment-body",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   /*",
            "-  total = 100;",
            "   */",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// Type-only declarations are erased: deleting one changes no behavior.
#[test]
fn deleted_type_only_declaration_records_nothing() -> Result<(), String> {
    let findings = analyze(
        "type-only",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  type Total = number;",
            "-  interface Shape {",
            "-    size: number;",
            "-  }",
            "-  type Point = {",
            "-    x: number;",
            "-  };",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A whole deleted function of thousands of lines is read once: every line
/// resolves to the deleted owner, so none is recorded. The work is one pass
/// over the run, not a walk back from each line.
#[test]
fn long_deleted_function_records_nothing() -> Result<(), String> {
    // Compare 10,000 with 20,000 deleted lines on the same runner: one pass
    // roughly doubles, a walk back from each line quadruples.
    crate::testing::scale::assert_growth_within("long deletion", 10_000, 20_000, 3, |count| {
        let body: Vec<String> = (0..count)
            .map(|index| format!("-  total = total + {index};"))
            .collect();
        let mut lines: Vec<&str> = vec!["-export function clamp(total: number): number {"];
        lines.extend(body.iter().map(String::as_str));
        lines.extend([
            "-  return total;",
            "-}",
            " export function cappedTotal(items: number[]): number {",
            "   return items.length;",
            " }",
        ]);
        let findings = analyze("long-deleted-function", &lines);
        assert!(findings.is_ok(), "{findings:?}");
        if let Ok(findings) = findings {
            assert_eq!(base_side(&findings), Vec::new());
        }
    });
    Ok(())
}

/// Unspaced `length<3` is a comparison, not a type list: a later deleted
/// method in the same object stays a removed header, not body of `api`.
#[test]
fn deleted_method_after_an_unspaced_length_comparison_is_not_stolen() -> Result<(), String> {
    let findings = analyze(
        "unspaced-length-comparison",
        &[
            " const items = [1, 2, 3];",
            " export const api = {",
            "-  cap: items.length<3,",
            "-  save(id: string) {",
            "-    audit(id);",
            "-  },",
            " };",
        ],
    )?;
    let stolen = findings.iter().any(|finding| {
        finding.source_currentness.is_base_side()
            && finding
                .probe
                .before
                .as_deref()
                .is_some_and(|text| text.contains("save(id") || text.contains("audit(id)"))
    });
    assert!(!stolen, "save/audit joined into api: {findings:?}");
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// #7705 shape 5: a removed behavior line followed by a removed bare `{`
/// joins as `doThing(); {` and must not be read as a method header. The
/// statement stays base-side evidence on the live owner. The inner block
/// line is also live-enclosing once the false header is refused.
#[test]
fn deleted_statement_then_bare_brace_is_not_swallowed_as_a_header() -> Result<(), String> {
    let findings = analyze(
        "statement-then-bare-brace",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  doThing();",
            "-  {",
            "-    audit(items);",
            "-  }",
            "   return items.length;",
            " }",
        ],
    )?;
    let dos = findings
        .iter()
        .filter(|finding| {
            finding.source_currentness.is_base_side()
                && finding.probe.before.as_deref().map(str::trim) == Some("doThing();")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        dos.len(),
        1,
        "doThing(); must not be swallowed as a header: {findings:?}"
    );
    assert_eq!(
        dos[0]
            .probe
            .owner
            .as_ref()
            .map(|owner| owner.0.rsplit("::").next().unwrap_or_default()),
        Some("cappedTotal"),
        "{findings:?}"
    );
    assert!(
        findings.iter().any(|finding| {
            finding.source_currentness.is_base_side()
                && finding
                    .probe
                    .before
                    .as_deref()
                    .is_some_and(|text| text.contains("audit(items)"))
        }),
        "the block body stays on the live owner: {findings:?}"
    );
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    assert!(
        findings
            .iter()
            .all(|finding| !finding.is_candidate_actionable()),
        "no kept record may become actionable: {findings:?}"
    );
    Ok(())
}

/// An Allman-style method header (`save()` then `{` on the next line) is
/// still a header: deleting it does not give its body to the enclosing
/// live function. Shape 5 must not refuse this join.
#[test]
fn deleted_allman_method_header_is_not_given_to_the_enclosing_function() -> Result<(), String> {
    let findings = analyze(
        "allman-method-header",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   const api = {",
            "-    save()",
            "-    {",
            "-      audit(id);",
            "-    },",
            "   };",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A nested function header inside a deleted `forEach(() => {` callback is
/// its own removed owner: wrap-join must not swallow it into the live
/// enclosing function.
#[test]
fn deleted_nested_header_inside_a_callback_is_not_stolen() -> Result<(), String> {
    let findings = analyze(
        "nested-header-in-callback",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  items.forEach((item) => {",
            "-    function helper() {",
            "-      audit(item);",
            "-    }",
            "-  });",
            "   return items.length;",
            " }",
        ],
    )?;
    let stolen = findings.iter().any(|finding| {
        finding.source_currentness.is_base_side()
            && finding.probe.before.as_deref().is_some_and(|text| {
                text.contains("function helper") || text.contains("audit(item)")
            })
    });
    assert!(
        !stolen,
        "nested helper/audit joined into cappedTotal: {findings:?}"
    );
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

#[test]
fn an_edited_standalone_regex_stays_on_its_candidate_owner() -> Result<(), String> {
    let findings = analyze(
        "standalone-regex",
        &[
            " export const email: RegExp =",
            "-  /[a-z]{2,}$/;",
            "+  /[a-z]{1,}$/;",
        ],
    )?;
    assert_eq!(findings.len(), 1, "{findings:?}");
    let finding = &findings[0];
    assert_eq!(
        finding.source_currentness,
        SourceCurrentness::CandidateCurrent
    );
    assert_eq!(finding.probe.location.line, 2);
    assert_eq!(
        finding.probe.owner.as_ref().map(|owner| owner.0.as_str()),
        Some("typescript:src/cart.ts::email")
    );
    assert!(
        finding.related_tests.is_empty(),
        "the fixture's tests import other owners"
    );
    Ok(())
}

/// #7705 residual 2: a deleted regex literal whose pattern holds `(` must
/// stay a live-owner behavior line. The `(` is not code, so a following
/// removed method in the same run is its own header and does not join the
/// regex line's group.
#[test]
fn deleted_regex_literal_does_not_join_a_header_group() -> Result<(), String> {
    let findings = analyze(
        "regex-literal-paren",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  const re = /\\(/;",
            "-  save(id: string) {",
            "-    audit(id);",
            "-  }",
            "   return items.length;",
            " }",
        ],
    )?;
    let regex_records = findings
        .iter()
        .filter(|finding| {
            finding.source_currentness.is_base_side()
                && finding.probe.before.as_deref().map(str::trim) == Some("const re = /\\(/;")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        regex_records.len(),
        1,
        "deleted regex assignment must stay on the live owner: {findings:?}"
    );
    assert_eq!(
        regex_records[0].probe.owner.as_ref().map(|owner| owner
            .0
            .rsplit("::")
            .next()
            .unwrap_or_default()),
        Some("cappedTotal"),
        "{findings:?}"
    );
    let stolen = findings.iter().any(|finding| {
        finding.source_currentness.is_base_side()
            && finding
                .probe
                .before
                .as_deref()
                .is_some_and(|text| text.contains("save(id") || text.contains("audit(id)"))
    });
    assert!(
        !stolen,
        "regex parens joined save/audit into cappedTotal: {findings:?}"
    );
    assert!(
        findings
            .iter()
            .filter(|finding| finding.source_currentness.is_base_side())
            .all(|finding| !finding.is_candidate_actionable()),
        "base-side records must stay non-actionable: {findings:?}"
    );
    Ok(())
}

/// Division is still code: `(a + b) / (c)` keeps both paren pairs and the
/// deleted line remains base-side evidence on the live owner.
#[test]
fn deleted_division_expression_stays_on_the_live_owner() -> Result<(), String> {
    let findings = analyze(
        "division-vs-regex",
        &[
            " export function cappedTotal(items: number[]): number {",
            "-  total = (a + b) / (c);",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(2, "cappedTotal")],
        "{findings:?}"
    );
    let finding = findings
        .iter()
        .find(|finding| finding.source_currentness.is_base_side())
        .ok_or("no base-side finding")?;
    assert_eq!(
        finding.probe.before.as_deref().map(str::trim),
        Some("total = (a + b) / (c);")
    );
    assert!(!finding.is_candidate_actionable());
    Ok(())
}

/// A `/(` sequence inside a string is string contents, already stripped, and
/// must not be read as a regex literal that eats the rest of the line.
#[test]
fn deleted_slash_inside_a_string_does_not_open_a_regex() -> Result<(), String> {
    let findings = analyze(
        "slash-in-string",
        &[
            " export function cappedTotal(items: number[]): number {",
            r#"-  const msg = "/(/";"#,
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(2, "cappedTotal")],
        "{findings:?}"
    );
    let finding = findings
        .iter()
        .find(|finding| finding.source_currentness.is_base_side())
        .ok_or("no base-side finding")?;
    assert_eq!(
        finding.probe.before.as_deref().map(str::trim),
        Some(r#"const msg = "/(/";"#)
    );
    assert!(!finding.is_candidate_actionable());
    Ok(())
}

/// Code replaced by a comment was deleted. The diff pairs the comment with
/// the removed guard, a comment is never a probe, and the guard used to
/// leave no record at all. It is base-side evidence, as it is when nothing
/// is added in its place.
#[test]
fn code_replaced_by_a_comment_is_base_side_evidence() -> Result<(), String> {
    let block = |replacement: &[&'static str]| {
        let mut lines = vec![
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  if (total > 100) {",
            "-    total = 100;",
            "-  }",
        ];
        lines.extend_from_slice(replacement);
        lines.extend_from_slice(&["   return total;", " }"]);
        lines
    };
    let texts = |findings: &[Finding]| {
        let mut texts: Vec<String> = findings
            .iter()
            .map(|finding| {
                format!(
                    "{} => {:?} {:?}",
                    finding.probe.expression.trim(),
                    finding.source_currentness,
                    finding.class
                )
            })
            .collect();
        texts.sort();
        texts
    };
    let commented = analyze(
        "comment-for-code",
        &block(&["+  // The cap moved to the caller."]),
    )?;
    let mut recorded: Vec<String> = commented
        .iter()
        .filter(|finding| finding.source_currentness == SourceCurrentness::BaseDeleted)
        .map(|finding| finding.probe.expression.trim().to_string())
        .collect();
    recorded.sort();
    assert_eq!(
        recorded,
        vec!["if (total > 100) {".to_string(), "total = 100;".to_string()],
        "{commented:?}"
    );
    assert!(
        commented
            .iter()
            .all(|finding| finding.source_currentness.is_base_side()),
        "a comment is no candidate finding: {commented:?}"
    );
    // The same deletion with nothing added reads the same.
    let pure = analyze("comment-for-code-pure", &block(&[]))?;
    assert_eq!(texts(&commented), texts(&pure));
    Ok(())
}

/// A comment added beside replacement code is not a deletion: the removed
/// line is read through the code that replaced it.
#[test]
fn comment_beside_replacement_code_leaves_no_base_side_record() -> Result<(), String> {
    let findings = analyze(
        "comment-beside-code",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, 100);",
            "-  total = Math.max(total, 0);",
            "+  // one clamp",
            "+  total = Math.min(Math.max(total, 0), 100);",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// A block comment in front of a statement is not a comment-only line: the
/// statement still runs, so the removed line it replaced was not deleted.
#[test]
fn block_comment_before_a_statement_keeps_its_pairing() -> Result<(), String> {
    let findings = analyze(
        "block-comment-before-code",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  total = Math.min(total, 100);",
            "+  /* already positive */ total = Math.min(total, 100);",
            "   return total;",
            " }",
        ],
    )?;
    assert_eq!(base_side(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// The body rows of a block comment are comment text whatever they start
/// with, so a multi-line comment that replaces code holds no code.
#[test]
fn code_replaced_by_a_multi_line_block_comment_is_base_side_evidence() -> Result<(), String> {
    let findings = analyze(
        "block-comment-for-code",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   let total = items.reduce((sum, item) => sum + item, 0);",
            "-  if (total > 100) {",
            "-    total = 100;",
            "-  }",
            "+  /*",
            "+   The cap moved to the caller.",
            "+   */",
            "   return total;",
            " }",
        ],
    )?;
    let mut recorded: Vec<String> = findings
        .iter()
        .filter(|finding| finding.source_currentness == SourceCurrentness::BaseDeleted)
        .map(|finding| finding.probe.expression.trim().to_string())
        .collect();
    recorded.sort();
    assert_eq!(
        recorded,
        vec!["if (total > 100) {".to_string(), "total = 100;".to_string()],
        "{findings:?}"
    );
    assert!(
        findings
            .iter()
            .all(|finding| finding.source_currentness.is_base_side()),
        "a comment body row is no candidate finding: {findings:?}"
    );
    Ok(())
}

/// Candidate (new-side) findings as (line, owner name, classification).
fn candidates(findings: &[Finding]) -> Vec<(usize, String, String)> {
    findings
        .iter()
        .filter(|finding| !finding.source_currentness.is_base_side())
        .map(|finding| {
            (
                finding.probe.location.line,
                finding
                    .probe
                    .owner
                    .as_ref()
                    .map(|owner| owner.0.rsplit("::").next().unwrap_or_default().to_string())
                    .unwrap_or_default(),
                format!("{:?}", finding.class),
            )
        })
        .collect()
}

/// #18932: a pattern Prettier wrapped onto its own row is the only code on
/// the changed line. The stripped line used to be a lone `;`, which reads as
/// no code, so the edit produced no finding at all. It gets the finding the
/// one-line spelling gets, on the same owner.
#[test]
fn changed_regex_alone_on_its_line_is_a_candidate() -> Result<(), String> {
    let wrapped = analyze(
        "regex-wrapped-initializer",
        &[
            " const guard =",
            "-  /^(?:proto|ctor)\\s*:/;",
            "+  /^(?:proto|ctr)\\s*:/;",
            " export function cappedTotal(items: number[]): number {",
            "   return guard.test(String(items.length)) ? 0 : items.length;",
            " }",
        ],
    )?;
    let one_line = analyze(
        "regex-one-line-initializer",
        &[
            "-const guard = /^(?:proto|ctor)\\s*:/;",
            "+const guard = /^(?:proto|ctr)\\s*:/;",
            " export function cappedTotal(items: number[]): number {",
            "   return guard.test(String(items.length)) ? 0 : items.length;",
            " }",
        ],
    )?;
    let one_line = candidates(&one_line);
    assert_eq!(
        one_line.len(),
        1,
        "control must yield one finding: {one_line:?}"
    );
    assert_eq!(
        candidates(&wrapped),
        vec![(2, one_line[0].1.clone(), one_line[0].2.clone())],
        "{wrapped:?}"
    );
    assert_eq!(one_line[0].1, "guard", "{one_line:?}");
    Ok(())
}

/// #18932: the same for a pattern on its own argument row inside a function.
#[test]
fn changed_regex_argument_row_is_a_candidate() -> Result<(), String> {
    let findings = analyze(
        "regex-argument-row",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   return String(items.length).replace(",
            "-    /0+$/,",
            "+    /0*$/,",
            "     \"\",",
            "   ).length;",
            " }",
        ],
    )?;
    let found = candidates(&findings);
    assert_eq!(found.len(), 1, "{findings:?}");
    assert_eq!(
        (found[0].0, found[0].1.as_str()),
        (3, "cappedTotal"),
        "{findings:?}"
    );
    Ok(())
}

/// #18932 control: a comment whose text holds a pattern is still no code, as
/// a line comment and as a one-row block comment.
#[test]
fn comment_holding_a_pattern_is_still_no_candidate() -> Result<(), String> {
    let findings = analyze(
        "regex-in-comment",
        &[
            " export function cappedTotal(items: number[]): number {",
            "+  // was /^(?:proto|ctor)\\s*:/;",
            "+  /* matches /0+$/, */",
            "   return items.length;",
            " }",
        ],
    )?;
    assert_eq!(candidates(&findings), Vec::new(), "{findings:?}");
    Ok(())
}

/// #18932: a deleted row that held only a pattern ran behavior, so it is
/// base-side evidence on its owner like any other deleted statement row.
#[test]
fn deleted_regex_alone_on_its_line_is_base_side_evidence() -> Result<(), String> {
    let findings = analyze(
        "regex-row-deleted",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   const patterns = [",
            "     /^a/,",
            "-    /^b/,",
            "   ];",
            "   return patterns.length + items.length;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&findings),
        vec![record(4, "cappedTotal")],
        "{findings:?}"
    );
    Ok(())
}

/// #18932: a regex literal leaves its placeholder, never its pattern, so the
/// brackets and arrows inside it are still not code, a line holding only a
/// pattern is not a lone bracket or a comment, and a `/` after it divides.
#[test]
fn code_only_keeps_a_placeholder_for_a_regex_literal() {
    assert_eq!(deleted_lines::code_only("  /\\((x) => {/;"), "  / /;");
    assert_eq!(deleted_lines::code_only("    /[/)]+$/g,"), "    / /g,");
    assert_eq!(
        deleted_lines::code_only("x = /a/.source.length / 2; // half"),
        "x = / /.source.length / 2; "
    );
    // The placeholder ends in `/`, which is no expression-position token:
    // the next `/` divides. Before, it opened a second "pattern" that
    // swallowed the rest of the row.
    assert_eq!(
        deleted_lines::code_only("x = /a/ / 2; // half"),
        "x = / / / 2; "
    );
    for line in ["  /^b/,", "  /a|b/;", "/x/"] {
        assert!(
            !should_ignore_typescript_changed_line(&deleted_lines::code_only(line)),
            "{line:?} holds code"
        );
    }
    assert!(should_ignore_typescript_changed_line(
        &deleted_lines::code_only("  // /^b/,")
    ));
}

/// #18932: a wrapped division row (`/ 2;` under its dividend) opens with a
/// `/` this line reader takes for a pattern, so it used to strip to nothing
/// and the edit left no finding. It is code on both sides.
#[test]
fn changed_division_continuation_row_is_a_candidate() -> Result<(), String> {
    let changed = analyze(
        "division-row-changed",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   return items.length",
            "-    / 2;",
            "+    / 3;",
            " }",
        ],
    )?;
    let found = candidates(&changed);
    assert_eq!(found.len(), 1, "{changed:?}");
    assert_eq!(
        (found[0].0, found[0].1.as_str()),
        (3, "cappedTotal"),
        "{changed:?}"
    );
    let removed = analyze(
        "division-row-removed",
        &[
            " export function cappedTotal(items: number[]): number {",
            "   return items.length",
            "-    / 2",
            "   ;",
            " }",
        ],
    )?;
    assert_eq!(
        base_side(&removed),
        vec![record(3, "cappedTotal")],
        "{removed:?}"
    );
    Ok(())
}

/// The class of each deleted line, by its trimmed old text.
fn deleted_classes(findings: &[Finding]) -> Vec<(String, ExposureClass)> {
    findings
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
        .map(|finding| {
            let text = finding.probe.before.as_deref().unwrap_or_default();
            (text.trim().to_string(), finding.class.clone())
        })
        .collect()
}

fn scan_with(branch: &[&'static str]) -> Vec<&'static str> {
    let mut lines = vec![
        " export function scan(size: number, seen: string[]): number {",
        "   const state = { wide: false };",
    ];
    lines.extend_from_slice(branch);
    lines.extend(["   return size + 1;", " }"]);
    lines
}

const SCAN_TEST: &str = "import { expect } from \"chai\";\nimport { scan } from \"../src/cart\";\n\ndescribe(\"scan\", () => {\n  it(\"adds one\", () => {\n    expect(scan(10, [])).to.equal(11);\n  });\n});\n";

fn weak(text: &str) -> (String, ExposureClass) {
    (text.to_string(), ExposureClass::WeaklyExposed)
}

fn credited(text: &str) -> (String, ExposureClass) {
    (text.to_string(), ExposureClass::Exposed)
}

/// #20891: `scan(10, [])` is not shown to take `size > 50`, so what the
/// emptied or removed branch did cannot be credited to `equal(11)`.
#[test]
fn a_statement_deleted_with_its_undecided_branch_is_not_credited() -> Result<(), String> {
    let both = vec![weak("state.wide = true;"), weak("seen.push(\"wide\");")];
    let emptied = scan_with(&[
        "-  if (size > 50) {",
        "-    state.wide = true;",
        "-    seen.push(\"wide\");",
        "-  }",
        "+  if (size > 50) {}",
    ]);
    let findings = analyze_with_test("emptied-branch", &emptied, SCAN_TEST)?;
    assert_eq!(deleted_classes(&findings), both, "{findings:?}");
    for finding in findings
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
    {
        assert!(
            finding
                .missing
                .iter()
                .any(|text| text.contains("takes the branch")),
            "{finding:?}"
        );
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{finding:?}"
        );
    }

    let wrapped = scan_with(&[
        "-  if (",
        "-    size > 50 &&",
        "-    seen.length === 0",
        "-  ) {",
        "-    state.wide = true;",
        "-  }",
    ]);
    let findings = analyze_with_test("removed-wrapped-branch", &wrapped, SCAN_TEST)?;
    let classes = deleted_classes(&findings);
    assert!(classes.contains(&weak("state.wide = true;")), "{classes:?}");

    let other_arm = scan_with(&[
        "   if (size < 50) {",
        "     state.wide = false;",
        "-  } else {",
        "-    state.wide = true;",
        "-  }",
        "+  } else {}",
    ]);
    let findings = analyze_with_test("emptied-else", &other_arm, SCAN_TEST)?;
    assert_eq!(
        deleted_classes(&findings),
        vec![weak("state.wide = true;")],
        "{findings:?}"
    );
    Ok(())
}

/// `label(80, [])` takes the deleted branch through its call of `scan`, so
/// the deleted statements read unknown instead of weak.
#[test]
fn a_tested_caller_leaves_a_statement_deleted_with_its_branch_unknown() -> Result<(), String> {
    let mut lines = scan_with(&["-  if (size > 50) {", "-    seen.push(\"wide\");", "-  }"]);
    lines.extend([
        " export function label(size: number, seen: string[]): string {",
        "   scan(size, seen);",
        "   return seen.length > 0 ? \"wide\" : \"narrow\";",
        " }",
    ]);
    let caller = SCAN_TEST
        .replace("{ scan }", "{ label, scan }")
        .replace("    expect(scan(10, [])).to.equal(11);\n  });\n", "    expect(scan(10, [])).to.equal(11);\n  });\n  it(\"labels\", () => {\n    expect(label(80, [])).to.equal(\"wide\");\n  });\n");
    assert!(caller.contains("label(80, [])"), "{caller}");
    for (label, test, class) in [
        (
            "branch-other-caller",
            SCAN_TEST,
            ExposureClass::WeaklyExposed,
        ),
        (
            "branch-tested-caller",
            caller.as_str(),
            ExposureClass::StaticUnknown,
        ),
    ] {
        let findings = analyze_with_test(label, &lines, test)?;
        let classes = deleted_classes(&findings);
        assert!(
            classes.contains(&("seen.push(\"wide\");".to_string(), class)),
            "{label}: {classes:?}"
        );
    }
    Ok(())
}

/// #20891: the reading stays when the branch is kept, when there is none,
/// and when the branch's own row is credited.
#[test]
fn a_statement_deleted_without_an_undecided_branch_reads_as_before() -> Result<(), String> {
    let kept = scan_with(&[
        "   if (size > 50) {",
        "-    state.wide = true;",
        "     seen.push(\"wide\");",
        "   }",
    ]);
    let findings = analyze_with_test("kept-branch", &kept, SCAN_TEST)?;
    assert_eq!(
        deleted_classes(&findings),
        vec![credited("state.wide = true;")],
        "{findings:?}"
    );

    // The test reads the array it passed in, so it looks at the effect.
    let effect = scan_with(&[
        "-  if (size > 50) {",
        "-    seen.push(\"wide\");",
        "-  }",
        "+  if (size > 50) {}",
    ]);
    let reads_effect = SCAN_TEST.replace(
        "    expect(scan(10, [])).to.equal(11);",
        "    const seen: string[] = [];\n    scan(99, seen);\n    expect(seen).to.deep.equal([\"wide\"]);",
    );
    let findings = analyze_with_test("effect-read", &effect, &reads_effect)?;
    assert_eq!(
        deleted_classes(&findings),
        vec![credited("seen.push(\"wide\");")],
        "{findings:?}"
    );

    let block = scan_with(&["-  run(() => {", "-    state.wide = true;", "-  });"]);
    let findings = analyze_with_test("removed-callback", &block, SCAN_TEST)?;
    let classes = deleted_classes(&findings);
    assert!(
        classes.contains(&credited("state.wide = true;")),
        "{classes:?}"
    );

    let boundary = scan_with(&["-  if (size === 10) {", "-    state.wide = true;", "-  }"]);
    let findings = analyze_with_test("credited-branch", &boundary, SCAN_TEST)?;
    let classes = deleted_classes(&findings);
    assert_eq!(
        classes,
        vec![
            credited("if (size === 10) {"),
            credited("state.wide = true;")
        ],
        "{classes:?}"
    );
    Ok(())
}

/// #21003 review: a tested input that takes the deleted branch, and whose
/// stated result only the old version returns, keeps the credit.
#[test]
fn a_tested_input_that_takes_the_deleted_branch_keeps_the_credit() -> Result<(), String> {
    let lines = [
        " export function scan(size: number): number {",
        "   let wide = 0;",
        "   if (size > 50) {",
        "     wide = 1;",
        "-  } else {",
        "-    wide = 2;",
        "-  }",
        "+  }",
        "   return wide;",
        " }",
    ];
    for (label, call, read) in [
        (
            "deleted-else-taken",
            "scan(10)).to.equal(2)",
            credited("wide = 2;"),
        ),
        (
            "deleted-else-skipped",
            "scan(80)).to.equal(1)",
            weak("wide = 2;"),
        ),
    ] {
        let test = SCAN_TEST.replace("scan(10, [])).to.equal(11)", call);
        let findings = analyze_with_test(label, &lines, &test)?;
        assert_eq!(deleted_classes(&findings), vec![read], "{findings:?}");
    }
    // The statement goes on over three rows.
    let wrapped = [
        " export function scan(size: number): number {",
        "   let wide = 0;",
        "-  if (size > 50) {",
        "-    wide = (",
        "-      size + 1",
        "-    );",
        "-  }",
        "+  if (size > 50) {}",
        "   return wide;",
        " }",
    ];
    for (label, call, read) in [
        (
            "deleted-wrapped-taken",
            "scan(80)).to.equal(81)",
            credited("wide = ("),
        ),
        (
            "deleted-wrapped-skipped",
            "scan(10)).to.equal(0)",
            weak("wide = ("),
        ),
    ] {
        let test = SCAN_TEST.replace("scan(10, [])).to.equal(11)", call);
        let findings = analyze_with_test(label, &wrapped, &test)?;
        assert!(deleted_classes(&findings).contains(&read), "{findings:?}");
    }
    Ok(())
}
