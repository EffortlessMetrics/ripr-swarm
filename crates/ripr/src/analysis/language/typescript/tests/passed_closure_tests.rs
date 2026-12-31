//! A changed line inside a closure the owner only hands to a call that need
//! not invoke it (#18457, ts-pattern `P.set`'s `selector`). The assertion on
//! the owner's result can pass without the closure running, so the edit keeps
//! no `exposed` reading. Closures the owner calls itself, returns, or hands to
//! an always-invoking callee keep the earlier reading.

use super::*;

const TEST: &str = "import { it, expect } from 'vitest';\nimport { total } from '../src/m';\n\nit('sums', () => {\n  expect(total([1, 2])).toBe(3);\n});\n";
const CHANGED: &str = "    sum = sum + x;";

fn source(body: &str) -> String {
    format!(
        "function each(xs: number[], f: (x: number) => void): void {{\n  for (const x of xs) {{\n    f(x);\n  }}\n}}\nexport function total(xs: number[]): number {{\n  let sum = 0;\n{body}  return sum;\n}}\n"
    )
}

fn finding(label: &str, owner: &str) -> Result<Finding, String> {
    let mut lines = owner.lines().enumerate();
    let (index, changed) = lines
        .find(|(_, text)| text.contains(CHANGED.trim()))
        .ok_or_else(|| format!("{label}: changed line missing"))?;
    let line = index + 1;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), owner)?;
    ts_write_file(&root.join("tests/m.test.ts"), TEST)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/m.ts", &[(line, changed)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: no finding on line {line}"))
}

#[test]
fn a_closure_only_passed_to_a_helper_is_no_exposed_credit() -> Result<(), String> {
    for (label, body) in [
        (
            "named",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  each(xs, add);\n",
        ),
        (
            "inline",
            "  each(xs, (x: number) => {\n    sum = sum + x;\n  });\n",
        ),
        (
            "function expression",
            "  each(xs, function (x: number) {\n    sum = sum + x;\n  });\n",
        ),
    ] {
        let finding = finding(&format!("passed-{label}"), &source(body))?;
        assert!(!finding.related_tests.is_empty(), "{label}: relates");
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| missing.contains("hands to `each`")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_closure_the_owner_runs_keeps_exposed() -> Result<(), String> {
    for (label, body) in [
        (
            "called locally",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  for (const x of xs) {\n    add(x);\n  }\n",
        ),
        (
            "array callback",
            "  xs.forEach((x: number) => {\n    sum = sum + x;\n  });\n",
        ),
        (
            "named array callback",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  xs.forEach(add);\n",
        ),
        (
            "promise executor",
            "  new Promise<void>((resolve) => {\n    for (const x of xs) {\n    sum = sum + x;\n    }\n    resolve();\n  });\n",
        ),
        (
            "no closure",
            "  for (const x of xs) {\n    sum = sum + x;\n  }\n",
        ),
    ] {
        let finding = finding(&format!("kept-{label}"), &source(body))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_passed_closure_also_called_in_the_owner_keeps_exposed() -> Result<(), String> {
    let body =
        "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  add(0);\n  each(xs, add);\n";
    let finding = finding("passed-and-called", &source(body))?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_same_named_call_in_another_function_does_not_keep_the_credit() -> Result<(), String> {
    // `add(1)` in a sibling function binds its own `add`: only uses inside
    // the declaring function count.
    let body = "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  each(xs, add);\n";
    let owner = format!(
        "{}export function other(): number {{\n  const add = (x: number) => x;\n  return add(1);\n}}\n",
        source(body)
    );
    let finding = finding("same-name-elsewhere", &owner)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_line_that_opens_the_closure_keeps_exposed() -> Result<(), String> {
    // The changed line also holds `sum + 1`, which runs in `total` itself.
    let owner = "function apply(n: number, f: (k: number) => number): number {\n  return n;\n}\nexport function total(xs: number[]): number {\n  const sum = xs.length;\n  return apply(sum + 1, (k: number) => {\n    return k;\n  });\n}\n";
    let changed = "  return apply(sum + 1, (k: number) => {";
    let line = owner
        .lines()
        .position(|text| text == changed)
        .map(|index| index + 1)
        .ok_or("changed line missing")?;
    let root = ts_unique_tempdir("opens-closure")?;
    ts_write_file(&root.join("src/m.ts"), owner)?;
    ts_write_file(&root.join("tests/m.test.ts"), TEST)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/m.ts", &[(line, changed)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or("no finding")?;
    assert!(
        !finding
            .missing
            .iter()
            .any(|missing| missing.contains("hands to")),
        "{:?}",
        finding.missing
    );
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn an_array_from_map_function_keeps_exposed() -> Result<(), String> {
    let body = "  Array.from(xs, (x: number) => {\n    sum = sum + x;\n    return x;\n  });\n";
    let finding = finding("kept-array-from", &source(body))?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_chained_callee_is_named_by_its_last_member() {
    // The callee span of `.tap` holds the whole `filter` call and its body;
    // the finding names only `.tap`.
    let source = source(
        "  xs.filter((y: number) => {\n    return y > 0;\n  }).tap((x: number) => {\n    sum = sum + x;\n  });\n",
    );
    let changed = source
        .lines()
        .position(|text| text == CHANGED)
        .map(|index| index + 1);
    let passed = changed.and_then(|line| {
        super::super::passed_closure_guard::changed_line_in_passed_closure(
            Path::new("src/m.ts"),
            &source,
            (6, 14),
            line,
            CHANGED,
        )
    });
    assert_eq!(
        passed.and_then(|passed| passed.callee),
        Some(".tap".to_string())
    );
}

#[test]
fn the_owners_own_body_handed_to_a_wrapper_is_no_passed_closure() {
    // `export const run = wrap(\n  (p, v) => {...})`: the arrow is the owner
    // itself however it is formatted.
    let source = "const wrap = <T>(f: T): T => f;\nexport const run = wrap(\n  (p: number, v: number) => {\n    return p + v;\n  },\n);\n";
    for owner_start in [2, 3] {
        assert_eq!(
            super::super::passed_closure_guard::changed_line_in_passed_closure(
                Path::new("src/m.ts"),
                source,
                (owner_start, 6),
                4,
                "    return p + v;",
            ),
            None,
            "owner from line {owner_start}"
        );
    }
}

#[test]
fn the_reader_places_the_closure_and_its_callee() {
    let source = source("  each(xs, (x: number) => {\n    sum = sum + x;\n  });\n");
    let changed = source
        .lines()
        .position(|text| text == CHANGED)
        .map(|index| index + 1);
    let passed = changed.and_then(|line| {
        super::super::passed_closure_guard::changed_line_in_passed_closure(
            Path::new("src/m.ts"),
            &source,
            (6, 12),
            line,
            CHANGED,
        )
    });
    assert_eq!(
        passed.map(|passed| (passed.closure, passed.callee)),
        Some(("a callback".to_string(), Some("each".to_string())))
    );
    // A line the file does not hold (another revision) places nothing.
    let stale = changed.and_then(|line| {
        super::super::passed_closure_guard::changed_line_in_passed_closure(
            Path::new("src/m.ts"),
            &source,
            (6, 12),
            line,
            "    sum = sum - x;",
        )
    });
    assert_eq!(stale, None);
}

#[test]
fn only_the_callback_position_of_an_invoking_member_keeps_exposed() -> Result<(), String> {
    // `xs.map(cb)` runs `cb`; `xs.map(transform, cb)` passes `cb` as the
    // `thisArg`, which `map` never calls.
    for (label, body, expected) in [
        (
            "map callback",
            "  xs.map((x: number) => {\n    sum = sum + x;\n    return x;\n  });\n",
            ExposureClass::Exposed,
        ),
        (
            "map thisArg",
            "  xs.map((x: number) => x, (x: number) => {\n    sum = sum + x;\n  });\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "named map thisArg",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  xs.map((x: number) => x, add);\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "replace callback",
            "  String(xs).replace(/,/g, (x: string) => {\n    sum = sum + x;\n    return x;\n  });\n",
            ExposureClass::Exposed,
        ),
    ] {
        let finding = finding(&format!("position-{label}"), &source(body))?;
        assert_eq!(finding.class, expected, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

#[test]
fn an_inner_function_nothing_uses_is_no_exposed_credit() -> Result<(), String> {
    for (label, body, named) in [
        (
            "closure",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  sum = 3;\n",
            "the closure `add`, which no running code of `total` uses",
        ),
        (
            "declaration",
            "  function add(x: number) {\n    sum = sum + x;\n  }\n  sum = 3;\n",
            "the inner function `add`, which no running code of `total` uses",
        ),
        (
            "recursion only",
            "  function add(x: number) {\n    sum = sum + x;\n    if (x > 0) add(x - 1);\n  }\n  sum = 3;\n",
            "the inner function `add`, which no running code of `total` uses",
        ),
        (
            "one line",
            "  const add = (x: number) => { sum = sum + x; };\n  sum = 3;\n",
            "the closure `add`, which no running code of `total` uses",
        ),
        (
            "each other",
            "  const add = (x: number) => {\n    sum = sum + x;\n    if (x > 0) again(x - 1);\n  };\n  const again = (x: number) => add(x);\n  sum = 3;\n",
            "the closure `add`, which no running code of `total` uses",
        ),
        (
            "from an unused one",
            "  function add(x: number) {\n    sum = sum + x;\n  }\n  const all = () => xs.forEach((x) => add(x));\n  sum = 3;\n",
            "the inner function `add`, which no running code of `total` uses",
        ),
        (
            "a parameter of the same name",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  sum = 3;\n  xs.forEach((add) => { sum = sum + add * 0; });\n",
            "the closure `add`, which no running code of `total` uses",
        ),
    ] {
        let finding = finding(&format!("unused-{label}"), &source(body))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| missing.contains(named)),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn an_inner_function_something_uses_keeps_exposed() -> Result<(), String> {
    for (label, body) in [
        (
            "called before its declaration",
            "  xs.forEach((x) => add(x));\n  function add(x: number) {\n    sum = sum + x;\n  }\n",
        ),
        (
            "passed on",
            "  function add(x: number) {\n    sum = sum + x;\n  }\n  each(xs, add);\n",
        ),
        (
            "one line",
            "  const add = (x: number) => { sum = sum + x; };\n  xs.forEach((x) => add(x));\n",
        ),
        (
            "through another one",
            "  function add(x: number) {\n    sum = sum + x;\n  }\n  const all = () => xs.forEach((x) => add(x));\n  all();\n",
        ),
        (
            "stored",
            "  function add(x: number) {\n    sum = sum + x;\n  }\n  const ops = { add };\n  xs.forEach((x) => ops.add(x));\n",
        ),
        (
            "beside its name in a type",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  const all = (k: (add: number) => void) => xs.forEach((x) => add(x));\n  all(() => {});\n",
        ),
        (
            "beside its name in a local type",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  const all = () => {\n    interface K { m(add: number): void }\n    xs.forEach((x) => add(x));\n  };\n  all();\n",
        ),
        (
            "beside its name in a block",
            "  const add = (x: number) => {\n    sum = sum + x;\n  };\n  const all = () => {\n    if (xs.length > 100) {\n      const add = () => 1;\n      return add();\n    }\n    return xs.forEach((x) => add(x));\n  };\n  all();\n",
        ),
    ] {
        let finding = finding(&format!("used-{label}"), &source(body))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}
