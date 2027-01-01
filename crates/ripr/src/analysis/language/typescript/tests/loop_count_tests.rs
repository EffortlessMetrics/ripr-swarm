//! RIPR-SPEC-0246 rule 8: a counted-loop header change that a related test
//! reads only through a mock call count is `static_unknown`, not a gap.

use super::*;

const RETRY: &str = "export async function withRetry<T>(fn: () => Promise<T>, attempts: number): Promise<T> {\n  let lastError: unknown;\n  for (let i = 0; i < attempts; i++) {\n    try {\n      return await fn();\n    } catch (error) {\n      lastError = error;\n    }\n  }\n  throw lastError;\n}\n";
const HEAD: &str = "import { it, mock } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { withRetry } from \"../src/retry\";\n";
const OLD: &str = "  for (let i = 0; i < attempts; i++) {";
const NEW: &str = "  for (let i = 0; i < attempts - 1; i++) {";

fn run(
    label: &str,
    source: &str,
    removed: &str,
    added: &str,
    test: &str,
) -> Result<Finding, String> {
    // Most controls describe the pre-edit fixture. Match a complete line so
    // an already-edited header with an extra statement is never edited twice.
    let source = source.replacen(&format!("{removed}\n"), &format!("{added}\n"), 1);
    run_with_source(label, &source, removed, added, test)
}

fn run_with_source(
    label: &str,
    source: &str,
    removed: &str,
    added: &str,
    test: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/retry.ts"), source)?;
    ts_write_file(&root.join("test/retry.test.ts"), test)?;
    let line = 3;
    let changed = ChangedFile {
        path: PathBuf::from("src/retry.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: added.to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: removed.to_string(),
            new_side_line: line,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn retry_test(body: &str) -> String {
    format!("{HEAD}\nit(\"x\", async () => {{\n{body}\n}});\n")
}

const COUNTED: &str = "  const fn = mock.fn(async () => { throw new Error(\"down\"); });\n  await assert.rejects(withRetry(fn, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);";

#[test]
fn a_call_count_over_a_changed_loop_bound_is_unknown() -> Result<(), String> {
    let uncertain = COUNTED.replace(
        "throw new Error(\"down\");",
        "if (Math.random()) throw new Error(\"down\");",
    );
    let finding = run("loop-count", RETRY, OLD, NEW, &retry_test(&uncertain))?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    assert_eq!(
        finding.stop_reasons,
        vec![StopReason::GapEvidenceUnresolved]
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("counted loop header")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_value_assertion_alone_is_not_made_unknown() -> Result<(), String> {
    let body = "  const fn = mock.fn(async () => \"ok\");\n  assert.equal(await withRetry(fn, 3), \"ok\");";
    let finding = run("loop-value", RETRY, OLD, NEW, &retry_test(body))?;
    assert_ne!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_changed_condition_that_is_not_a_loop_header_is_not_made_unknown() -> Result<(), String> {
    let source = RETRY.replace(OLD, "  if (attempts > 0) {");
    let finding = run(
        "loop-if",
        &source,
        "  if (attempts > 0) {",
        "  if (attempts > 1) {",
        &retry_test(COUNTED),
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_for_of_loop_header_change_is_not_made_unknown() -> Result<(), String> {
    let source = RETRY.replace(OLD, "  for (const step of steps) {");
    let finding = run(
        "loop-for-of",
        &source,
        "  for (const step of steps) {",
        "  for (const step of steps.slice(1)) {",
        &retry_test(COUNTED),
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_call_count_on_a_mock_the_owner_never_receives_is_not_made_unknown() -> Result<(), String> {
    let body = "  const fn = mock.fn(async () => \"ok\");\n  const log = mock.fn();\n  assert.equal(await withRetry(fn, 3), \"ok\");\n  assert.equal(log.mock.callCount(), 0);";
    let finding = run("loop-unrelated-count", RETRY, OLD, NEW, &retry_test(body))?;
    assert_ne!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

const REAL_VALUE: &str = "  const real = mock.fn(async () => \"ok\");\n  assert.equal(await withRetry(real, 3), \"ok\");";

fn assert_gap(label: &str, finding: &Finding) {
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{label}: {:?}",
        finding.missing
    );
    assert!(
        !finding
            .stop_reasons
            .contains(&StopReason::GapEvidenceUnresolved),
        "{label}: {:?}",
        finding.stop_reasons
    );
}

fn assert_abstains(label: &str, finding: &Finding) {
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{label}: {:?}",
        finding.missing
    );
    assert_eq!(
        finding.stop_reasons,
        vec![StopReason::GapEvidenceUnresolved],
        "{label}"
    );
}

fn assert_stays_a_gap(label: &str, body: &str) -> Result<(), String> {
    let finding = run(label, RETRY, OLD, NEW, &retry_test(body))?;
    assert_gap(label, &finding);
    Ok(())
}

#[test]
fn a_member_argument_is_not_the_counted_mock() -> Result<(), String> {
    assert_stays_a_gap(
        "loop-member-arg",
        "  const fn = mock.fn(async () => \"ok\");\n  const other = { fn: mock.fn(async () => \"ok\") };\n  assert.equal(await withRetry(other.fn, 3), \"ok\");\n  assert.equal(fn.mock.callCount(), 0);",
    )
}

#[test]
fn an_unrelated_member_call_or_a_comment_is_not_the_owner_call() -> Result<(), String> {
    let counted =
        "  const fn = mock.fn(async () => \"ok\");\n  assert.equal(fn.mock.callCount(), 2);";
    assert_stays_a_gap(
        "loop-member-call",
        &format!(
            "{REAL_VALUE}\n  const other = {{ withRetry: (f: unknown, n: number) => n }};\n  other.withRetry(fn, 2);\n{counted}"
        ),
    )?;
    assert_stays_a_gap(
        "loop-comment",
        &format!("{REAL_VALUE}\n  // withRetry(fn, 2)\n{counted}"),
    )
}

#[test]
fn an_optional_call_passing_the_mock_is_unknown() -> Result<(), String> {
    let body = COUNTED.replace("withRetry(fn, 2)", "withRetry?.(fn, 2)");
    let finding = run("loop-optional-call", RETRY, OLD, NEW, &retry_test(&body))?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_renamed_import_passing_the_mock_is_unknown() -> Result<(), String> {
    let test = format!(
        "{}\nit(\"x\", async () => {{\n{}\n}});\n",
        HEAD.replace("{ withRetry }", "{ withRetry as retry }"),
        COUNTED.replace("withRetry(fn, 2)", "retry(fn, 2)")
    );
    let finding = run("loop-alias", RETRY, OLD, NEW, &test)?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn trivia_after_a_member_dot_is_still_a_member_call() -> Result<(), String> {
    let declared = "  const fn = mock.fn(async () => \"ok\");";
    let counted = "  assert.equal(fn.mock.callCount(), 2);";
    for (label, call) in [
        ("loop-dot-space", "other. withRetry(fn, 2);"),
        ("loop-dot-comment", "other./* member */withRetry(fn, 2);"),
    ] {
        assert_stays_a_gap(
            label,
            &format!(
                "{REAL_VALUE}\n{declared}\n  const other = {{ withRetry: (f: unknown, n: number) => n }};\n  {call}\n{counted}"
            ),
        )?;
    }
    Ok(())
}

#[test]
fn a_default_import_passing_the_mock_is_unknown() -> Result<(), String> {
    let source = RETRY.replace("export async function", "export default async function");
    let head = HEAD.replace("import { withRetry }", "import retry");
    let test = format!(
        "{head}\nit(\"x\", async () => {{\n{}\n}});\n",
        COUNTED.replace("withRetry(fn, 2)", "retry(fn, 2)")
    );
    let finding = run("loop-default-import", &source, OLD, NEW, &test)?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    assert_eq!(
        finding.stop_reasons,
        vec![StopReason::GapEvidenceUnresolved]
    );
    Ok(())
}

#[test]
fn a_local_canonical_name_beside_a_renamed_import_is_not_the_owner_call() -> Result<(), String> {
    let head = HEAD.replace("{ withRetry }", "{ withRetry as retry }");
    let wrap = |body: &str| format!("{head}\nit(\"x\", async () => {{\n{body}\n}});\n");
    let shadowed = wrap(
        "  const real = mock.fn(async () => \"ok\");\n  const fn = mock.fn();\n  const withRetry = (f: unknown, n: number) => n;\n  assert.equal(await retry(real, 3), \"ok\");\n  withRetry(fn, 2);\n  assert.equal(fn.mock.callCount(), 0);",
    );
    let finding = run("loop-alias-local-canonical", RETRY, OLD, NEW, &shadowed)?;
    assert_ne!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    // The same test with the lawful alias call counted still abstains.
    let lawful = wrap(
        "  const fn = mock.fn(async () => { throw new Error(\"down\"); });\n  const withRetry = (f: unknown, n: number) => n;\n  await assert.rejects(retry(fn, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);",
    );
    let finding = run("loop-alias-local-lawful", RETRY, OLD, NEW, &lawful)?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn every_way_of_handing_the_counted_mock_to_the_owner_abstains() -> Result<(), String> {
    for (label, call) in [
        ("loop-arrow", "withRetry(() => fn(), 2)"),
        ("loop-bind", "withRetry(fn.bind(null), 2)"),
        ("loop-cast", "withRetry(fn as any, 2)"),
        ("loop-paren", "withRetry((fn), 2)"),
        ("loop-spread", "withRetry(...[fn, 2])"),
    ] {
        let body = format!(
            "  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  await assert.rejects({call}, /down/);\n  assert.equal(fn.mock.callCount(), 2);"
        );
        let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
        assert_abstains(label, &finding);
    }
    for (label, setup, call, count) in [
        (
            "loop-helper-arrow",
            "const go = (f: any) => withRetry(f, 2);",
            "go(fn)",
            "fn.mock.callCount()",
        ),
        (
            "loop-helper-function",
            "function go(f: any) {\n    return withRetry(f, 2);\n  }",
            "go(fn)",
            "fn.mock.callCount()",
        ),
        (
            "loop-args-carrier",
            "const args = [fn, 2] as const;",
            "withRetry(...args)",
            "fn.mock.callCount()",
        ),
        (
            "loop-container-carrier",
            "const h = { fn };",
            "withRetry(h.fn, 2)",
            "fn.mock.callCount()",
        ),
        (
            "loop-count-alias",
            "",
            "withRetry(fn, 2)",
            "(() => { const calls = fn.mock.calls; return calls.length; })()",
        ),
        (
            "loop-count-cast",
            "",
            "withRetry(fn, 2)",
            "(fn as any).mock.callCount()",
        ),
    ] {
        let body = format!(
            "  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  {setup}\n  await assert.rejects({call}, /down/);\n  assert.equal({count}, 2);"
        );
        let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
        assert_abstains(label, &finding);
    }
    let labelled = RETRY.replace(OLD, "  outer: for (let i = 0; i < attempts; i++) {");
    let labelled_new = "  outer: for (let i = 0; i < attempts - 1; i++) {";
    let finding = run(
        "loop-label",
        &labelled,
        "  outer: for (let i = 0; i < attempts; i++) {",
        labelled_new,
        &retry_test(COUNTED),
    )?;
    assert_abstains("loop-label", &finding);
    let alias = "  const fn = mock.fn(async () => { throw new Error(\"down\"); });\n  const task = fn;\n  await assert.rejects(withRetry(task, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);";
    let finding = run("loop-carrier", RETRY, OLD, NEW, &retry_test(alias))?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// A spelling the adapter does not link to the owner as a call has only a
/// heuristic relation, so its finding is advisory and never a repair target;
/// the guard still reads these spellings as handoffs once a relation exists.
#[test]
fn owner_spellings_without_a_direct_relation_are_never_actionable() -> Result<(), String> {
    for (label, call) in [
        ("loop-generic", "withRetry<number>(fn, 2)"),
        ("loop-nonnull", "withRetry!(fn, 2)"),
        ("loop-comma", "(0, withRetry)(fn, 2)"),
        ("loop-call", "withRetry.call(null, fn, 2)"),
        ("loop-apply", "withRetry.apply(null, [fn, 2])"),
        ("loop-owner-alias", "(withRetry as typeof withRetry)(fn, 2)"),
    ] {
        let body = format!(
            "  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  await assert.rejects({call}, /down/);\n  assert.equal(fn.mock.callCount(), 2);"
        );
        let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
        // Only a heuristic-only link is `ambiguous_related_test`: the finding
        // never routes a repair packet.
        let heuristic_only = finding
            .missing
            .iter()
            .any(|line| line.contains("ambiguous_related_test"));
        assert!(
            finding.class == ExposureClass::StaticUnknown || heuristic_only,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_method_owner_called_through_a_receiver_abstains() -> Result<(), String> {
    let source = "export class Svc {\n  async retry<T>(fn: () => Promise<T>, attempts: number): Promise<T> {\n  for (let i = 0; i < attempts; i++) {\n    try {\n      return await fn();\n    } catch (error) {}\n  }\n  throw new Error(\"down\");\n  }\n}\n";
    let test = "import { it, mock } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { Svc } from \"../src/retry\";\n\nit(\"x\", async () => {\n  const svc = new Svc();\n  const fn = mock.fn(async () => { throw new Error(\"down\"); });\n  await assert.rejects(svc.retry(fn, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);\n});\n";
    let finding = run("loop-method", source, OLD, NEW, test)?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// #18389: a method called straight on a call of a factory of its class runs
/// the owner as a factory-built local does, so a counted mock handed to it
/// abstains in both forms.
#[test]
fn a_method_owner_called_on_an_inline_factory_call_abstains() -> Result<(), String> {
    let source = "export class Svc {\n  async retry<T>(fn: () => Promise<T>, attempts: number): Promise<T> {\n  for (let i = 0; i < attempts; i++) {\n    try {\n      return await fn();\n    } catch (error) {}\n  }\n  throw new Error(\"down\");\n  }\n}\nexport function makeSvc(): Svc { return new Svc(); }\n";
    let test = |call: &str| {
        format!(
            "import {{ it, expect, vi }} from \"vitest\";\nimport {{ makeSvc }} from \"../src/retry\";\n\nit(\"x\", async () => {{\n  const fn = vi.fn(async () => {{ throw new Error(\"down\"); }});\n  {call}\n  expect(fn.mock.calls.length).toBe(2);\n}});\n"
        )
    };
    for (label, call) in [
        (
            "loop-factory-local",
            "const svc = makeSvc();\n  await expect(svc.retry(fn, 2)).rejects.toThrow(\"down\");",
        ),
        (
            "loop-factory-inline",
            "await expect(makeSvc().retry(fn, 2)).rejects.toThrow(\"down\");",
        ),
        (
            "loop-factory-inline-multi-line",
            "await expect(\n    makeSvc()\n      .retry(fn, 2),\n  ).rejects.toThrow(\"down\");",
        ),
    ] {
        let finding = run(label, source, OLD, NEW, &test(call))?;
        assert!(!finding.related_tests.is_empty(), "{label}: relates");
        assert_abstains(label, &finding);
    }
    Ok(())
}

#[test]
fn assignment_and_annotated_carriers_abstain() -> Result<(), String> {
    for (label, setup) in [
        ("loop-reassigned", "let task = real;\n  task = fn;"),
        ("loop-annotated", "const task: () => Promise<string> = fn;"),
    ] {
        let body = format!(
            "  const real = mock.fn(async () => \"ok\");\n  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  {setup}\n  await assert.rejects(withRetry(task, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);"
        );
        let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
        assert_abstains(label, &finding);
    }
    Ok(())
}

#[test]
fn a_callback_parameter_named_like_the_mock_is_not_the_mock() -> Result<(), String> {
    assert_stays_a_gap(
        "loop-param-shadow",
        "  const fn = mock.fn();\n  assert.equal(await withRetry(async (fn = async () => \"ok\") => fn(), 3), \"ok\");\n  assert.equal(fn.mock.callCount(), 0);",
    )?;
    // A local declared inside the callback shadows the outer mock.
    assert_stays_a_gap(
        "loop-callback-local",
        "  const fn = mock.fn();\n  assert.equal(await withRetry(async () => { const fn = async () => \"ok\"; return fn(); }, 3), \"ok\");\n  assert.equal(fn.mock.callCount(), 0);",
    )?;
    // An outer call before a nested block that declares the same name is
    // still the outer mock.
    let label = "loop-local-outer-call";
    let callback = "() => { fn(); { const fn = () => 0; } throw new Error(\"down\"); }";
    let body = format!(
        "  const fn = mock.fn();\n  await assert.rejects(withRetry({callback}, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);"
    );
    let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
    assert_abstains(label, &finding);
    // A destructuring default reads the outer mock; it is not a binding.
    let label = "loop-local-destructure-default";
    let body = "  const fn = mock.fn(async () => { throw new Error(\"down\"); });\n  await assert.rejects(withRetry(async () => { const { a = fn } = {}; return a(); }, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);";
    let finding = run(label, RETRY, OLD, NEW, &retry_test(body))?;
    assert_abstains(label, &finding);
    // A second declarator shadows the mock like the first.
    let label = "loop-local-multi-declarator";
    let callback = "async () => { const a = 1, fn = async () => \"ok\"; return fn(); }";
    let body = format!(
        "  const fn = mock.fn();\n  assert.equal(await withRetry({callback}, 3), \"ok\");\n  assert.equal(fn.mock.callCount(), 0);"
    );
    let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
    assert_gap(label, &finding);
    // A block inside an expression-bodied arrow is the nested function's own.
    let label = "loop-local-expression-arrow";
    let callback = "(x: boolean) => x ? fn : async () => { const fn = 1; return fn; }";
    let body = format!(
        "  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  await assert.rejects(withRetry({callback}, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);"
    );
    let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
    assert_abstains(label, &finding);
    // A declaration in a nested block or function, a type annotation or a
    // loop head does not rebind the callback's own `fn`.
    for (label, callback) in [
        (
            "loop-local-block",
            "async () => { if (false) { const fn = 1; } return fn(); }",
        ),
        (
            "loop-local-nested-fn",
            "async () => { const g = () => { const fn = 1; return fn; }; g(); return fn(); }",
        ),
        (
            "loop-local-annotation",
            "async () => { const r: ReturnType<typeof fn> = fn(); return r; }",
        ),
        (
            "loop-local-loop-head",
            "async () => { for (const c of fn.mock.calls) {} return fn(); }",
        ),
    ] {
        let body = format!(
            "  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  await assert.rejects(withRetry({callback}, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);"
        );
        let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
        assert_abstains(label, &finding);
    }
    assert_stays_a_gap(
        "loop-function-shadow",
        "  const fn = mock.fn();\n  assert.equal(await withRetry(async function (fn: any) { return fn(); }, 3), \"ok\");\n  assert.equal(fn.mock.callCount(), 0);",
    )
}

const SVC: &str = "export class Svc {\n  async retry<T>(fn: () => Promise<T>, attempts: number): Promise<T> {\n  for (let i = 0; i < attempts; i++) {\n    try {\n      return await fn();\n    } catch (error) {}\n  }\n  throw new Error(\"down\");\n  }\n}\n";

fn svc_test(body: &str) -> String {
    format!(
        "import {{ it, mock }} from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport {{ Svc }} from \"../src/retry\";\n\nit(\"x\", async () => {{\n  const svc = new Svc();\n{body}\n}});\n"
    )
}

#[test]
fn a_method_owner_keeps_its_receiver_identity() -> Result<(), String> {
    let counted = "  const fn = mock.fn(async () => { throw new Error(\"down\"); });\n  await assert.rejects(svc.retry(fn, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);";
    // A same-named local cannot shadow the method property.
    let beside_local = format!("  const retry = () => \"unrelated\";\n  retry();\n{counted}");
    let finding = run("loop-method-local", SVC, OLD, NEW, &svc_test(&beside_local))?;
    assert_abstains("loop-method-local", &finding);
    // Another receiver's same-named member is another binding.
    let other = "  const real = mock.fn(async () => \"ok\");\n  const fn = mock.fn();\n  const other = { retry: (f: unknown, n: number) => n };\n  assert.equal(await svc.retry(real, 3), \"ok\");\n  other.retry(fn, 2);\n  assert.equal(fn.mock.callCount(), 0);";
    let finding = run("loop-method-other", SVC, OLD, NEW, &svc_test(other))?;
    assert_gap("loop-method-other", &finding);
    // A bare local of the method's name is not the method.
    let bare = "  const real = mock.fn(async () => \"ok\");\n  const fn = mock.fn();\n  const retry = (f: () => unknown) => f();\n  assert.equal(await svc.retry(real, 3), \"ok\");\n  retry(fn);\n  assert.equal(fn.mock.callCount(), 1);";
    let finding = run("loop-method-bare-local", SVC, OLD, NEW, &svc_test(bare))?;
    assert_gap("loop-method-bare-local", &finding);
    // A foreign inline constructor does not authenticate the receiver.
    let foreign = "  class Other { retry(_task: unknown, attempts: number) { return attempts; } }\n  const real = mock.fn(async () => \"ok\");\n  const fn = mock.fn();\n  assert.equal(await svc.retry(real, 3), \"ok\");\n  (new Other()).retry(fn, 2);\n  assert.equal(fn.mock.callCount(), 0);";
    let finding = run("loop-inline-foreign", SVC, OLD, NEW, &svc_test(foreign))?;
    assert_gap("loop-inline-foreign", &finding);
    // A `new` inside the constructor arguments is not the receiver's class.
    for (label, receiver) in [
        ("loop-inline-nested-date", "new Svc(1, new Date())"),
        ("loop-inline-nested-map", "new Svc(new Map())"),
        ("loop-inline-arg-cast", "new Svc(opts as any)"),
        ("loop-inline-arg-number-cast", "new Svc(1 as number)"),
        ("loop-inline-arg-object-cast", "new Svc({ a: 1 } as Cfg)"),
    ] {
        let body = format!(
            "  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  await assert.rejects({receiver}.retry(fn, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);"
        );
        let finding = run(label, SVC, OLD, NEW, &svc_test(&body))?;
        assert_abstains(label, &finding);
    }
    // The owner's own inline constructor still hands the mock over.
    let genuine = "  const fn = mock.fn(async () => { throw new Error(\"down\"); });\n  await assert.rejects(new Svc().retry(fn, 2), /down/);\n  assert.equal(fn.mock.callCount(), 2);";
    let finding = run("loop-inline-genuine", SVC, OLD, NEW, &svc_test(genuine))?;
    assert_abstains("loop-inline-genuine", &finding);
    Ok(())
}

#[test]
fn every_asserted_count_spelling_abstains_and_an_unasserted_read_does_not() -> Result<(), String> {
    let thrower = "  const fn = mock.fn(async () => { throw new Error(\"down\"); });\n  await assert.rejects(withRetry(fn, 2), /down/);";
    for (label, count) in [
        (
            "loop-mock-alias",
            "const m = fn.mock;\n  assert.equal(m.callCount(), 2);",
        ),
        (
            "loop-calls-destructure",
            "const { calls } = fn.mock;\n  assert.equal(calls.length, 2);",
        ),
        (
            "loop-count-local",
            "const n = fn.mock.callCount();\n  assert.equal(n, 2);",
        ),
        ("loop-sinon-count", "assert.equal(fn.callCount, 2);"),
        ("loop-sinon-called", "assert.equal(fn.calledTwice, true);"),
        ("loop-reversed", "assert.equal(2, fn.mock.callCount());"),
    ] {
        let body = format!("{thrower}\n  {count}");
        let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
        assert_abstains(label, &finding);
    }
    // A count that no assertion reads cannot fail the test.
    let unasserted = "  const fn = mock.fn(async () => \"ok\");\n  assert.equal(await withRetry(fn, 3), \"ok\");\n  fn.mock.callCount();\n  console.log(fn.mock.callCount());";
    assert_stays_a_gap("loop-unasserted", unasserted)?;
    // A property mock is not the local handed to the owner.
    let property = "  const fn = mock.fn(async () => \"ok\");\n  const other = { fn: mock.fn(async () => \"ok\") };\n  assert.equal(await withRetry(fn, 3), \"ok\");\n  assert.equal(other.fn.mock.callCount(), 0);";
    assert_stays_a_gap("loop-property-count", property)
}

#[test]
fn a_count_read_through_an_alias_or_container_of_the_mock_abstains() -> Result<(), String> {
    for (label, setup, count) in [
        (
            "loop-count-alias",
            "const spy = fn;",
            "spy.mock.callCount()",
        ),
        (
            "loop-count-paren-alias",
            "const spy = (fn);",
            "spy.mock.callCount()",
        ),
        (
            "loop-count-cast-alias",
            "const spy = (fn as any);",
            "spy.mock.callCount()",
        ),
        (
            "loop-count-array",
            "const fns = [fn];",
            "fns[0].mock.callCount()",
        ),
        (
            "loop-count-object",
            "const o = { fn };",
            "o.fn.mock.callCount()",
        ),
    ] {
        let body = format!(
            "  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  {setup}\n  await assert.rejects(withRetry(fn, 2), /down/);\n  assert.equal({count}, 2);"
        );
        let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
        assert_abstains(label, &finding);
    }
    Ok(())
}

#[test]
fn storing_the_mock_on_a_callee_or_in_a_callback_abstains() -> Result<(), String> {
    for (label, flow) in [
        (
            "loop-push-binding",
            "const h: any[] = [];\n  const n = h.push(fn);\n  await assert.rejects(withRetry(h[0], 2), /down/);",
        ),
        (
            "loop-mock-impl",
            "const outer = mock.fn();\n  outer.mock.mockImplementation(fn);\n  await assert.rejects(withRetry(outer, 2), /down/);",
        ),
        (
            "loop-callback-body",
            "await Promise.all([fn].map(async (f) => {\n    await assert.rejects(withRetry(f, 2), /down/);\n  }));",
        ),
        (
            "loop-closure-install",
            "mock.method(deps, \"load\", () => fn());\n  await assert.rejects(withRetry(() => deps.load(), 2), /down/);",
        ),
        (
            "loop-closure-stash",
            "const stash: any[] = [];\n  stash.push(() => fn());\n  await assert.rejects(withRetry(stash[0], 2), /down/);",
        ),
        (
            "loop-t-mock-method",
            "t.mock.method(deps, \"load\", fn);\n  await assert.rejects(withRetry(() => deps.load(), 2), /down/);",
        ),
    ] {
        let body = format!(
            "  const fn = mock.fn(async () => {{ throw new Error(\"down\"); }});\n  {flow}\n  assert.equal(fn.mock.callCount(), 2);"
        );
        let finding = run(label, RETRY, OLD, NEW, &retry_test(&body))?;
        assert_abstains(label, &finding);
    }
    Ok(())
}

#[test]
fn calling_or_configuring_an_unrelated_mock_stays_a_gap() -> Result<(), String> {
    for (label, uses) in [
        ("loop-lg-call", "lg('x');\n  await lg();"),
        (
            "loop-lg-config",
            "lg.mock.mockImplementation(() => 1);\n  lg.mock.resetCalls();",
        ),
        ("loop-lg-timer", "setTimeout(lg, 0);"),
    ] {
        let body = format!(
            "{REAL_VALUE}\n  const lg = mock.fn();\n  {uses}\n  assert.equal(lg.mock.callCount(), 0);"
        );
        assert_stays_a_gap(label, &body)?;
    }
    Ok(())
}

#[test]
fn rejecting_callback_count_discriminates_exact_loop_bound() -> Result<(), String> {
    let finding = run(
        "loop-count-credit",
        &RETRY.replace(OLD, NEW),
        OLD,
        NEW,
        &retry_test(COUNTED),
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    assert!(
        finding
            .ripr
            .reveal
            .discriminate
            .summary
            .contains("modeled rejecting path")
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|item| item.contains("modeled rejecting path"))
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|item| item.contains("typescript_loop_count_witness:")
                // #3922: the witness file renders the normalized path, so
                // include the directory separator in the pinned spelling.
                && item.contains("test/retry.test.ts:8")
                && item.contains("old 2, new 1")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn arithmetic_bounds_must_change_the_asserted_retry_count() -> Result<(), String> {
    for (label, before, after, count) in [
        ("literal", "attempts", "1", 1),
        ("grouped", "attempts", "(attempts - 1)", 1),
        ("reverse", "attempts", "3 - attempts", 1),
        ("sum", "attempts", "attempts + attempts - 3", 1),
        ("product", "attempts", "attempts * 2", 4),
        ("grouped-product", "attempts", "(attempts + 1) * 2", 6),
        ("precedence", "attempts", "attempts + 1 * 2", 4),
        ("old-expression", "4 - attempts", "attempts + 1", 3),
    ] {
        let old = OLD.replace("attempts", before);
        let new = OLD.replace("attempts", after);
        let finding = run(
            label,
            &RETRY.replace(OLD, &old),
            &old,
            &new,
            &retry_test(COUNTED),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|entry| entry.contains(&format!("old 2, new {count}"))),
            "{label}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn arithmetic_alone_does_not_prove_a_loop_count() -> Result<(), String> {
    for (label, expression) in [
        ("equal", "attempts * 2 - 2"),
        ("zero", "2 - attempts"),
        ("unknown-name", "attempts + extra"),
        ("loop-variable", "i + attempts"),
        ("unsupported", "Math.max(1, attempts - 1)"),
        ("division", "attempts / 2"),
        ("over-budget", "(10000 + 1) - 10000"),
    ] {
        let new = OLD.replace("attempts", expression);
        let finding = run(label, RETRY, OLD, &new, &retry_test(COUNTED))?;
        assert_abstains(label, &finding);
    }
    // Both versions still call the mock twice. The update in the comment
    // must not hide the real step of two.
    let disguised = "  for (let i = 0; i < attempts * 2 /* ; i++) */ ; i += 2) {";
    let finding = run(
        "comment-update",
        RETRY,
        OLD,
        disguised,
        &retry_test(COUNTED),
    )?;
    assert_abstains("comment-update", &finding);
    let new = OLD.replace("attempts", "attempts * 2");
    for (label, source, test) in [
        (
            "wrong-pin",
            RETRY.to_owned(),
            COUNTED.replace("callCount(), 2", "callCount(), 4"),
        ),
        (
            "early-exit",
            RETRY.replace("lastError = error;", "lastError = error; break;"),
            COUNTED.to_owned(),
        ),
    ] {
        let finding = run(label, &source, OLD, &new, &retry_test(&test))?;
        assert_abstains(label, &finding);
    }
    Ok(())
}

#[test]
fn renamed_counter_and_increased_bound_are_credited() -> Result<(), String> {
    let source = RETRY
        .replace("lastError", "failure")
        .replace("let i = 0", "let j = 0")
        .replace("i < attempts", "j < attempts")
        .replace("i++", "j++");
    let old = "  for (let j = 0; j < attempts; j++) {";
    let new = "  for (let j = 0; j < attempts + 1; j++) {";
    let finding = run(
        "loop-count-increase",
        &source.replace(old, new),
        old,
        new,
        &retry_test(COUNTED),
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|item| item.contains("old 2, new 3")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn loop_count_credit_refuses_unproven_paths_and_targets() -> Result<(), String> {
    let controls = [
        (
            "non-decimal-input",
            RETRY.to_string(),
            COUNTED.replace("withRetry(fn, 2)", "withRetry(fn, 2.0)"),
        ),
        (
            "oversized-source",
            format!("{RETRY}\n/*{}*/\n", "x".repeat(65_536)),
            COUNTED.to_string(),
        ),
        (
            "counter-shadows-callback",
            RETRY
                .replace("fn: () => Promise<T>", "i: () => Promise<T>")
                .replace("return await fn();", "return await i();"),
            COUNTED.to_string(),
        ),
        (
            "counter-shadows-error-state",
            RETRY
                .replace("let lastError: unknown;", "let i: unknown;")
                .replace("lastError = error;", "i = error;")
                .replace("throw lastError;", "throw i;"),
            COUNTED.to_string(),
        ),
        (
            "not-a-declaration",
            RETRY.replace("let lastError: unknown;", "letlastError: unknown;"),
            COUNTED.to_string(),
        ),
        (
            "module-side-effect",
            format!("{RETRY}\nunknownSetup();\n"),
            COUNTED.to_string(),
        ),
        (
            "unexported-owner",
            RETRY.replacen("export ", "", 1),
            COUNTED.to_string(),
        ),
        (
            "mock-shadows-owner",
            RETRY.to_string(),
            COUNTED
                .replace("const fn =", "const withRetry =")
                .replace("withRetry(fn, 2)", "withRetry(withRetry, 2)")
                .replace("fn.mock.callCount()", "withRetry.mock.callCount()"),
        ),
        (
            "extra-header-statement",
            RETRY.replace(OLD, "  for (let i = 0; i < attempts; i++) { break;"),
            COUNTED.to_string(),
        ),
        (
            "conditional-rejection",
            RETRY.to_string(),
            COUNTED.replace(
                "throw new Error(\"down\");",
                "if (Math.random()) throw new Error(\"down\");",
            ),
        ),
        (
            "early-success",
            RETRY.to_string(),
            COUNTED.replace("throw new Error(\"down\");", "return \"ok\";"),
        ),
        (
            "break",
            RETRY.replace("    try {", "    break;\n    try {"),
            COUNTED.to_string(),
        ),
        (
            "continue",
            RETRY.replace("    try {", "    continue;\n    try {"),
            COUNTED.to_string(),
        ),
        (
            "break-after-rejection",
            RETRY.replace("lastError = error;", "lastError = error;\n      break;"),
            COUNTED.replace("callCount(), 2", "callCount(), 1"),
        ),
        (
            "conditional",
            RETRY.replace("    try {", "    if (Math.random()) continue;\n    try {"),
            COUNTED.to_string(),
        ),
        (
            "wrong-count",
            RETRY.to_string(),
            COUNTED.replace("callCount(), 2", "callCount(), 1"),
        ),
        (
            "dynamic-count",
            RETRY.to_string(),
            COUNTED.replace("callCount(), 2", "callCount(), expected"),
        ),
        (
            "wrong-mock",
            RETRY.to_string(),
            COUNTED.replace(
                "  assert.equal(fn.mock",
                "  const other = mock.fn();\n  assert.equal(other.mock",
            ),
        ),
        (
            "conditional-call",
            RETRY.to_string(),
            COUNTED.replace(
                "  await assert.rejects",
                "  if (Math.random()) await assert.rejects",
            ),
        ),
        (
            "dynamic-bound",
            RETRY.to_string(),
            COUNTED.replace("withRetry(fn, 2)", "withRetry(fn, attempts)"),
        ),
        (
            "wrong-target",
            RETRY.to_string(),
            COUNTED.replace("withRetry(fn, 2)", "other.withRetry(fn, 2)"),
        ),
    ];
    for (label, source, body) in controls {
        let source = source.replace(OLD, NEW);
        let finding = run(label, &source, OLD, NEW, &retry_test(&body))?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
        if [
            "early-success",
            "conditional-rejection",
            "break",
            "continue",
            "conditional",
            "break-after-rejection",
            "wrong-count",
            "dynamic-count",
            "conditional-call",
            "dynamic-bound",
        ]
        .contains(&label)
        {
            assert_abstains(label, &finding);
        }
    }
    for (label, extra) in [
        (
            "missing-owner-export",
            "import { missing } from \"../src/retry\";",
        ),
        (
            "missing-runner-export",
            "import { missing } from \"node:test\";",
        ),
    ] {
        let test = format!("{extra}\n{}", retry_test(COUNTED));
        let finding = run(label, &RETRY.replace(OLD, NEW), OLD, NEW, &test)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    let test_body = retry_test(COUNTED);
    let callback = test_body.strip_prefix(HEAD).ok_or("missing test header")?;
    let exclusive = format!("{HEAD}\nit.only(\"other\", () => {{}});\n{callback}");
    let finding = run(
        "exclusive-other",
        &RETRY.replace(OLD, NEW),
        OLD,
        NEW,
        &exclusive,
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "exclusive-other: {:?}",
        finding.missing
    );
    let dormant = format!("{HEAD}\nfunction register() {{\n{callback}\n}}");
    let finding = run("dormant", &RETRY.replace(OLD, NEW), OLD, NEW, &dormant)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "dormant: {:?}",
        finding.missing
    );
    let stale = run_with_source("stale-source", RETRY, OLD, NEW, &retry_test(COUNTED))?;
    assert_abstains("stale-source", &stale);
    let split_old = "  for (let i = 0; i < at tempts; i++) {";
    let finding = run(
        "invalid-split-identifier",
        &RETRY.replace(OLD, NEW),
        split_old,
        NEW,
        &retry_test(COUNTED),
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "invalid-split-identifier: {:?}",
        finding.missing
    );
    let malformed_old = "  for (let i = 0; i < attempts + 01; i++) {";
    let finding = run(
        "invalid-old-number",
        &RETRY.replace(OLD, NEW),
        malformed_old,
        NEW,
        &retry_test(COUNTED),
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "invalid-old-number: {:?}",
        finding.missing
    );
    let added_with_break = "  for (let i = 0; i < attempts - 1; i++) { break;";
    let source_with_break = RETRY.replace(OLD, added_with_break);
    let finding = run(
        "same-line-break",
        &source_with_break,
        OLD,
        added_with_break,
        &retry_test(COUNTED),
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "same-line-break: {:?}",
        finding.missing
    );
    let skipped = format!("{HEAD}\nit(\"x\", async (t) => {{\n  t.skip();\n{COUNTED}\n}});\n");
    let finding = run("skip", &RETRY.replace(OLD, NEW), OLD, NEW, &skipped)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "skip: {:?}",
        finding.missing
    );
    let finding = run(
        "same-count",
        &RETRY.replace(OLD, "  for (let i = 0; i < attempts - 0; i++) {"),
        OLD,
        "  for (let i = 0; i < attempts - 0; i++) {",
        &retry_test(COUNTED),
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "same-count: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn wrong_changed_coordinate_does_not_establish_the_loop_header() -> Result<(), String> {
    let root = ts_unique_tempdir("loop-wrong-coordinate")?;
    ts_write_file(&root.join("src/retry.ts"), &RETRY.replace(OLD, NEW))?;
    ts_write_file(&root.join("test/retry.test.ts"), &retry_test(COUNTED))?;
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 4,
        text: text.to_owned(),
        new_side_line: 4,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/retry.ts"),
        added_lines: vec![line(NEW)],
        removed_lines: vec![line(OLD)],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 4)
        .ok_or("missing wrong-coordinate finding")?;
    assert_abstains("wrong changed coordinate", &finding);
    Ok(())
}

#[test]
fn multiple_changed_lines_do_not_establish_the_old_loop_body() -> Result<(), String> {
    let root = ts_unique_tempdir("loop-multi-line")?;
    ts_write_file(&root.join("src/retry.ts"), &RETRY.replace(OLD, NEW))?;
    ts_write_file(&root.join("test/retry.test.ts"), &retry_test(COUNTED))?;
    let line = |number, text: &str| crate::analysis::diff::ChangedLine {
        line: number,
        text: text.to_owned(),
        new_side_line: number,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/retry.ts"),
        added_lines: vec![line(3, NEW), line(5, "      return await fn();")],
        removed_lines: vec![line(3, OLD), line(5, "      return await other();")],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 3)
        .ok_or("missing loop finding")?;
    assert_abstains("multiple changed lines", &finding);
    Ok(())
}
