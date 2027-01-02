//! #23209: an earlier exit in an `else` arm, an `else if` arm or a `switch`
//! clause keeps a test from the changed line like a plain `if (c) return`.

use super::*;

/// The finding for a change of the last `if`, which stands after `before`. The
/// earlier exits return what the changed branch returns.
fn class_after(label: &str, before: &str, call: &str, expected: &str) -> Result<Finding, String> {
    let source = format!(
        "export function price(n: number, kind: string): number {{\n{before}  if (n >= 50) {{\n    return 1;\n  }}\n  return 2;\n}}\n"
    );
    let line = source.lines().count() - 4;
    finding_at(
        label,
        &source,
        line,
        "  if (n > 50) {",
        "  if (n >= 50) {",
        &test_with(&[(call, expected)]).replace("(\"price\"", "(\"exits\""),
    )
}

/// The first is the plain guard the others must read like.
const EXITS: [(&str, &str); 9] = [
    ("plain", "  if (kind === 'b') return 1;\n"),
    (
        "else-arm",
        "  if (kind === 'a') {\n    log(n);\n  } else {\n    return 1;\n  }\n",
    ),
    (
        "else-line",
        "  if (kind === 'a') {\n    log(n);\n  } else return 1;\n",
    ),
    (
        "else-if-arm",
        "  if (n < 3) {\n    log(n);\n  } else if (kind !== 'a') {\n    return 1;\n  }\n",
    ),
    (
        "third-arm",
        "  if (n < 3) {\n    log(n);\n  } else if (kind === 'a') {\n    log(kind);\n  } else {\n    return 1;\n  }\n",
    ),
    (
        "switch",
        "  switch (kind) {\n    case 'c':\n      log(n);\n      break;\n    case 'b':\n      log(kind);\n      return 1;\n  }\n",
    ),
    (
        "switch-line",
        "  switch (kind) {\n    case 'b': return 1;\n  }\n",
    ),
    (
        "mixed-semicolons",
        "  if (kind === 'b') {\n    log(n)\n    return 1;\n  }\n",
    ),
    (
        "mixed-statement",
        "  log(n)\n  if (kind === 'b') return 1;\n",
    ),
];

#[test]
fn an_input_that_takes_the_earlier_exit_gets_no_credit() -> Result<(), String> {
    for (label, before) in EXITS {
        let finding = class_after(&format!("exit-{label}"), before, "price(50, 'b')", "1")?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn an_input_that_passes_the_earlier_exit_keeps_exposed() -> Result<(), String> {
    for (label, before) in EXITS {
        let finding = class_after(&format!("pass-{label}"), before, "price(50, 'a')", "1")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Shapes in which the changed line may still run for the tested input.
#[test]
fn an_exit_that_may_not_run_keeps_exposed() -> Result<(), String> {
    for (label, before) in [
        (
            "label",
            "  out: if (kind === 'a') {\n    log(n);\n  } else {\n    if (n > 5) break out;\n    return 1;\n  }\n",
        ),
        (
            "nested-if",
            "  if (kind === 'a') {\n    log(n);\n  } else {\n    if (n < 5) return 1;\n  }\n",
        ),
        (
            "break",
            "  switch (kind) {\n    case 'b':\n      if (n > 5) break;\n      return 1;\n  }\n",
        ),
        (
            "other-label",
            "  switch (kind) {\n    case current():\n      break;\n    case 'b':\n      return 1;\n  }\n",
        ),
        (
            "loop",
            "  for (const item of items) {\n    if (item === kind) {\n      log(n);\n    } else {\n      return 1;\n    }\n  }\n",
        ),
        (
            "try",
            "  try {\n    if (kind === 'a') {\n      log(n);\n    } else {\n      load(n);\n      return 1;\n    }\n  } catch {\n    log(n);\n  }\n",
        ),
    ] {
        let finding = class_after(&format!("may-{label}"), before, "price(50, 'b')", "1")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}
