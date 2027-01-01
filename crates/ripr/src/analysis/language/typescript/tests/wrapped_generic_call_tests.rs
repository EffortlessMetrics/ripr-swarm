//! #23023: a call with type arguments reads the same whether its argument
//! list sits on one line or is wrapped over several.

use super::*;

const PICK: &str = "export function pick<K, V = K>(o: { n: number }, by = 1): number {\n  if (o.n === 2) {\n    return by;\n  }\n  return 0;\n}\n";

fn finding(label: &str, body: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/pick.ts"), PICK)?;
    ts_write_file(
        &root.join("test/pick.test.ts"),
        &format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ pick }} from '../src/pick';\nit('picks', () => {{\n  const two = 2;\n  {body}\n}});\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/pick.ts",
            &[(2, "  if (o.n === 2) {")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("{label}: expected a finding"))
}

#[test]
fn a_wrapped_argument_list_reads_like_the_same_call_on_one_line() -> Result<(), String> {
    for (label, body, class) in [
        (
            "stored",
            "const r = CALL({\n    n: 2,\n  });\n  expect(r).toBe(1);",
            ExposureClass::Exposed,
        ),
        (
            "stored-second",
            "const r = CALL(\n    { n: 2 },\n    3,\n  );\n  expect(r).toBe(3);",
            ExposureClass::Exposed,
        ),
        (
            "inline",
            "expect(\n    CALL({\n      n: 2,\n    }),\n  ).toBe(1);",
            ExposureClass::Exposed,
        ),
        // The input stays on one side of the boundary, or is not read.
        (
            "far",
            "const r = CALL({\n    n: 9,\n  });\n  expect(r).toBe(0);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "opaque",
            "const r = CALL({\n    n: Number('9'),\n  });\n  expect(r).toBe(0);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "loose",
            "const r = CALL({\n    n: 2,\n  });\n  expect(r).toBeTruthy();",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let wrapped = body.replace("CALL", "pick<number, string>");
        let line = wrapped.replace('\n', " ");
        let wrapped = finding(&format!("ts-23023-{label}-wrapped"), &wrapped)?;
        let line = finding(&format!("ts-23023-{label}-line"), &line)?;
        assert_eq!(wrapped.class, class, "{label}: {:?}", wrapped.missing);
        assert_eq!(line.class, class, "{label}: {:?}", line.missing);
        assert_eq!(wrapped.missing, line.missing, "{label}");
        assert_eq!(
            wrapped
                .related_tests
                .iter()
                .map(|test| test.relation_reason)
                .collect::<Vec<_>>(),
            [Some(crate::domain::RelationReason::DirectOwnerCall)],
            "{label}"
        );
    }
    Ok(())
}
