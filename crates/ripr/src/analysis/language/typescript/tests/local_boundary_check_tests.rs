//! #22023: beside a test ripr cannot read, a finding on a value the owner
//! computes names the exact check it can read.

use super::*;

const OLD: &str = "  if (depth >= 0) {";
const NEW: &str = "  if (depth > 0) {";
const HEAD: &str =
    "import { describe, expect, test } from \"vitest\";\nimport { f } from \"../src/f\";\n";
const SPREAD: &str = "const rows = [{ name: \"n\", input: [\"a\"], out: \"in\" }]; for (const t of rows) {\n  test(t.name, () => {\n    expect(f(...t.input)).toBe(t.out);\n  });\n}\n";
const IMPORTED: &str = "test(\"imported\", () => {\n  expect(f(rows.a)).toBe(rows.b);\n});\n";
const LITERAL: &str = "test(\"literal\", () => {\n  expect(f(\"a\", \"..\")).toBe(\"in\");\n});\n";

const COUNTED: &str = "let depth = 0; for (const p of parts) { depth += p === \"..\" ? -1 : 1; }";

fn run(label: &str, signature: &str, body: &str, tests: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let source = format!(
        "{signature} {{\n  {body}\n{NEW}\n    return \"in\";\n  }}\n  return \"out\";\n}}\n"
    );
    ts_write_file(&root.join("src/f.ts"), &source)?;
    ts_write_file(&root.join("src/index.ts"), "export { f } from \"./f\";\n")?;
    // A row that writes its own imports stands alone.
    let head = if tests.starts_with("import") {
        ""
    } else {
        HEAD
    };
    ts_write_file(&root.join("test/f.test.ts"), &format!("{head}{tests}"))?;
    let line = 3;
    let changed_line = |text: &str| crate::analysis::diff::ChangedLine {
        line,
        text: text.to_string(),
        new_side_line: line,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/f.ts"),
        added_lines: vec![changed_line(NEW)],
        removed_lines: vec![changed_line(OLD)],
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

fn checks(finding: &Finding) -> Option<&str> {
    finding
        .evidence
        .iter()
        .find_map(|line| line.strip_prefix("typescript_boundary_local_checks: "))
}

#[test]
fn the_readable_check_is_named_beside_an_unreadable_one() -> Result<(), String> {
    let rest = "export function f(...parts: string[]): string";
    for (label, tests, expected) in [
        (
            "literal",
            LITERAL.to_string(),
            Some("1 at test/f.test.ts:4"),
        ),
        (
            "spread-first",
            format!("{SPREAD}{LITERAL}"),
            Some("1 at test/f.test.ts:9"),
        ),
        (
            "literal-first",
            format!("{LITERAL}{SPREAD}"),
            Some("1 at test/f.test.ts:4"),
        ),
        (
            "imported-first",
            format!("{IMPORTED}{LITERAL}"),
            Some("1 at test/f.test.ts:7"),
        ),
        (
            "two-literals",
            format!("{LITERAL}{SPREAD}{LITERAL}"),
            Some("2 at test/f.test.ts:12, test/f.test.ts:4"),
        ),
        ("spread-only", SPREAD.to_string(), None),
        ("imported-only", IMPORTED.to_string(), None),
        // A loose check says nothing exact, and another function's is no check.
        (
            "loose",
            format!(
                "{SPREAD}{}",
                LITERAL.replace("toBe(\"in\")", "toBeTruthy()")
            ),
            None,
        ),
        // The bare name is another module's function; the alias is the owner.
        (
            "rival-import",
            format!(
                "import {{ expect, test }} from \"vitest\";\nimport {{ f as real }} from \"../src/f\";\nimport {{ f }} from \"./other\";\n{}{LITERAL}{}",
                SPREAD.replace("f(...", "real(..."),
                LITERAL.replace("expect(f(", "expect(real(")
            ),
            Some("1 at test/f.test.ts:13"),
        ),
        (
            "rival-beside-namespace",
            format!(
                "import {{ expect, test }} from \"vitest\";\nimport * as m from \"../src/f\";\nimport {{ f }} from \"./other\";\n{}{LITERAL}{}",
                SPREAD.replace("f(...", "m.f(..."),
                LITERAL.replace("expect(f(", "expect(m.f(")
            ),
            Some("1 at test/f.test.ts:13"),
        ),
        // A re-export of the owner is no other module.
        (
            "barrel",
            format!(
                "import {{ expect, test }} from \"vitest\";\nimport {{ f }} from \"../src\";\n{SPREAD}{LITERAL}"
            ),
            Some("1 at test/f.test.ts:9"),
        ),
        (
            "other-callee",
            format!("{SPREAD}{}", LITERAL.replace("expect(f(", "expect(g(")),
            None,
        ),
    ] {
        let finding = run(&format!("local-check-{label}"), rest, COUNTED, &tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert_eq!(
            checks(&finding),
            expected,
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("reads `depth`, which `f` sets itself")),
            "{label}: {:?}",
            finding.missing
        );
        // The surfaces that send the reader to the existing tests first agree.
        assert!(
            expected.is_none() || crate::output::gap_vocabulary::existing_check_unread(&finding),
            "{label}"
        );
        // The summary gives the same reason as `missing`, not the spread.
        assert!(
            !finding.ripr.reveal.discriminate.summary.contains("spread"),
            "{label}: {}",
            finding.ripr.reveal.discriminate.summary
        );
    }
    Ok(())
}

/// A boundary on a parameter keeps its reading: the unreadable test may be the
/// one that passes the boundary value.
#[test]
fn a_boundary_on_a_parameter_still_names_the_spread_test() -> Result<(), String> {
    let finding = run(
        "local-check-parameter",
        "export function f(parts: string[], depth: number): string",
        "void parts;",
        &format!(
            "{SPREAD}{}",
            LITERAL.replace("f(\"a\", \"..\")", "f([], 7)")
        ),
    )?;
    assert_eq!(checks(&finding), None);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("with spread arguments")),
        "{:?}",
        finding.missing
    );
    Ok(())
}
