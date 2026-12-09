#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
#[test]
fn unmodeled_producers_carry_a_discriminator_not_established_basis() {
    use crate::domain::ConfidenceCap;
    let path = std::path::Path::new("src/a.ts");
    let limit = TypeScriptParseLimit {
        file: path.to_path_buf(),
        reason: "depth".to_string(),
    };
    let unsupported = unsupported_syntax_finding(path, 1, "x", &limit);
    let member = enum_member_finding(path, 1, "High = 2,", "Level::High");
    for finding in [&unsupported, &member] {
        assert_eq!(
            finding.confidence_basis.last(),
            Some(&ConfidenceCap::DiscriminatorNotEstablished)
        );
    }
}

/// Producer-wide invariant: every committed TypeScript/JavaScript preview
/// finding in the fixture goldens carries a non-empty `confidence_basis`
/// and a `confidence_why_capped` line, whichever producer built it.
#[test]
fn every_ts_js_preview_finding_in_the_goldens_has_a_confidence_basis() -> Result<(), String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut checked = 0usize;
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(&root).map_err(|e| e.to_string())? {
        let path = entry
            .map_err(|e| e.to_string())?
            .path()
            .join("expected/check.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        for finding in value["findings"].as_array().into_iter().flatten() {
            let language = finding["language"].as_str().unwrap_or("");
            if language != "typescript" && language != "javascript" {
                continue;
            }
            checked += 1;
            let has_basis = finding["confidence_basis"]
                .as_array()
                .is_some_and(|basis| !basis.is_empty());
            if !has_basis || finding["confidence_why_capped"].as_str().is_none() {
                missing.push(format!("{} {}", path.display(), finding["id"]));
            }
        }
    }
    assert!(
        checked > 20,
        "expected many TS/JS golden findings, saw {checked}"
    );
    assert!(missing.is_empty(), "findings without a basis: {missing:#?}");
    Ok(())
}

use super::*;

/// Wrap `inner` in `depth` balanced parentheses.
fn nested(depth: usize, inner: &str) -> String {
    let mut source = String::new();
    source.extend(std::iter::repeat_n('(', depth));
    source.push_str(inner);
    source.extend(std::iter::repeat_n(')', depth));
    source
}

/// #11661 family, TypeScript: oxc parses `a < a < a ..` (speculative
/// type arguments) and `Array<Array<..` recursively; 300,000 links
/// overflowed even the 256 MiB worker in a release build.
#[test]
fn nesting_estimate_counts_angle_bracket_runs() {
    let comparisons = format!("const v = a{};", " < a".repeat(5_000));
    let generics = format!(
        "let y: {}number{};",
        "Array<".repeat(5_000),
        ">".repeat(5_000)
    );
    let arrows = format!("const f = {}1;", "() => ".repeat(5_000));
    let ternaries = format!("const v = {}2;", "a ? 1 : ".repeat(5_000));
    let function_types = format!("let y: {}number;", "() => ".repeat(5_000));
    for source in [comparisons, generics, arrows, ternaries, function_types] {
        assert!(
            max_expression_nesting_estimate_with(&source, false) > PARSE_NESTING_BUDGET,
            "{}",
            &source[..30]
        );
    }
    // Ordinary generics, comparisons and arrows stay far below the budget.
    let ordinary = "const f = (a: Map<string, Array<number>>) => a.size < 3 && a.size > 1 ? new Set<Array<Map<K, V>>>() : [1 < 2, 3 > 2];";
    assert!(max_expression_nesting_estimate_with(ordinary, false) < 20);
}

#[test]
fn nesting_estimate_counts_recursive_expression_shapes() {
    assert_eq!(max_expression_nesting_estimate("((((a))))"), 4);
    assert_eq!(max_expression_nesting_estimate("[[[{a}]]]"), 4);
    // Nested ternaries: each `?` opens a chain link, each `:` closes one.
    assert_eq!(max_expression_nesting_estimate("a ? b ? c : d : e"), 2);
    // Prefix operator runs.
    assert_eq!(max_expression_nesting_estimate("!!!!value"), 4);
    assert_eq!(max_expression_nesting_estimate("- - -value"), 3);
    assert_eq!(
        max_expression_nesting_estimate("await await await value"),
        3
    );
    // Combined contributors sum while they nest together.
    assert_eq!(max_expression_nesting_estimate("!!(answer ? yes : no)"), 3);
}

#[test]
fn nesting_estimate_ignores_lexical_shells() {
    // String, comment, template, and regex contents do not nest.
    assert_eq!(
        max_expression_nesting_estimate("const s = ')))((( (( ';"),
        0
    );
    assert_eq!(
        max_expression_nesting_estimate("/* ((( (( */ const a = 1; // ((( "),
        0
    );
    assert_eq!(
        max_expression_nesting_estimate("const t = `a ${f((g))} b )(` ;"),
        3
    );
    assert_eq!(max_expression_nesting_estimate("const r = /a(b)c/ ;"), 0);
    assert_eq!(max_expression_nesting_estimate("return /(((/;"), 0);
    // Division chains are iterative in the parser and count for nothing.
    assert_eq!(max_expression_nesting_estimate("const q = a / b / c;"), 0);
    // Binary/member chains are iterative in the parser and count for nothing.
    assert_eq!(
        max_expression_nesting_estimate("a.b + c.d + e.f + g.h + i.j + k.l;"),
        0
    );
}

/// Hostile-input regression: nested template interpolations and JSX
/// elements recurse in the parser but were invisible to the estimate, so a
/// 50k-deep template hung (quadratic) and a 20k-deep JSX tree overflowed
/// the stack.
#[test]
fn nesting_estimate_counts_template_interpolations_and_jsx_elements() {
    assert_eq!(max_expression_nesting_estimate("`${`${`${x}`}`}`"), 3);
    let templates = format!("{}x{}", "`${".repeat(5000), "}`".repeat(5000));
    assert_eq!(max_expression_nesting_estimate(&templates), 5000);
    let elements = format!("return {}x{};", "<a>".repeat(5000), "</a>".repeat(5000));
    assert_eq!(max_expression_nesting_estimate(&elements), 5000);
    // Siblings, self-closing tags and fragments do not accumulate.
    let flat = "return <><a/><b></b><c x=\"1\" /></>;";
    assert_eq!(max_expression_nesting_estimate(flat), 2);
    // An open `<` counts while unclosed (#11769) and `>` closes it, so a
    // comparison adds one transient level and generics add their depth.
    assert_eq!(max_expression_nesting_estimate("if (a <b && c > d) {}"), 2);
    assert_eq!(
        max_expression_nesting_estimate("const x = f<Array<T>>(y);"),
        2
    );
    // Plain TypeScript: `<T>value` is an assertion, never an element (it
    // adds one transient angle level that `>` closes, never a JSX level).
    assert_eq!(
        max_expression_nesting_estimate_with("x = <T>y; z = <U>w;", false),
        1
    );
    for file in ["deep.ts", "deep.tsx", "deep.js"] {
        let reason = parse_on_worker(Path::new(file), &templates, |_, _, _| ());
        assert!(
            reason.is_err_and(|r| r.contains("expression_nesting_budget")),
            "{file}"
        );
    }
    let jsx_refused = parse_on_worker(
        Path::new("deep.tsx"),
        &format!(
            "export const v = {}x{};",
            "<a>".repeat(5000),
            "</a>".repeat(5000)
        ),
        |_, _, _| (),
    );
    assert!(jsx_refused.is_err_and(|r| r.contains("expression_nesting_budget")));
}

#[test]
fn nesting_budget_refuses_over_budget_source_with_typed_reason() {
    // Balanced at budget+1: the oxc worker would parse this cleanly, so
    // any non-`None` reason can only come from the pre-parse budget.
    let source = format!(
        "const over = {}v{};",
        "(".repeat(PARSE_NESTING_BUDGET + 1),
        ")".repeat(PARSE_NESTING_BUDGET + 1)
    );
    let reason = parse_error_reason(Path::new("src/over.ts"), &source);
    let reason = reason.unwrap_or_default();
    assert!(
        reason.contains("expression_nesting_budget"),
        "typed budget refusal expected, got: {reason}"
    );
    assert!(
        !reason.contains("parser error"),
        "budget refusal must not masquerade as a parser error: {reason}"
    );
}

#[test]
fn nesting_budget_admits_deep_legitimate_source_on_worker_stack() {
    // Exactly at budget: admitted, and the large-stack worker parses it
    // cleanly (None) — the parse previously ran on the caller's stack,
    // where far shallower nesting already aborted (issue #4101).
    let source = nested(PARSE_NESTING_BUDGET, "value");
    assert_eq!(
        max_expression_nesting_estimate(&source),
        PARSE_NESTING_BUDGET
    );
    let reason = parse_error_reason(Path::new("src/deep.ts"), &source);
    assert_eq!(reason, None);
}

#[test]
fn previously_aborting_depth_now_parses_and_classifies() {
    // Depth 400 aborted the unguarded Windows-debug main-thread parse
    // (issue #4101 red witness). It must now parse cleanly.
    let source = format!(
        "export function deep(v: number): number {{\n  const r = {};\n  return r;\n}}\n",
        nested(400, "v")
    );
    let reason = parse_error_reason(Path::new("src/deep.ts"), &source);
    assert_eq!(reason, None);
    let owners = extract_owners(Path::new("src/deep.ts"), &source);
    assert_eq!(owners.len(), 1);
    assert_eq!(
        owners.first().map(|owner| owner.name.as_str()),
        Some("deep")
    );
}

#[test]
fn unsupported_syntax_finding_carries_budget_reason() {
    let reason = nesting_budget_refusal_reason(PARSE_NESTING_BUDGET + 1);
    let limit = TypeScriptParseLimit {
        file: PathBuf::from("src/over.ts"),
        reason: reason.clone(),
    };
    let finding =
        unsupported_syntax_finding(Path::new("src/over.ts"), 2, "  const over = ...;", &limit);
    assert!(matches!(finding.class, ExposureClass::StaticUnknown));
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnsupportedSyntax)
    );
    let joined = finding.evidence.join("\n");
    assert!(
        joined.contains("static_limit unsupported_syntax: static limit expression_nesting_budget"),
        "budget reason must ride the unsupported_syntax evidence line: {joined}"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains(reason.as_str()))
    );
}
