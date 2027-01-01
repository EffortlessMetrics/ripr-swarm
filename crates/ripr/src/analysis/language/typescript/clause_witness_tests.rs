//! Other-clause check for the boundary witness (#19510).

use super::clause_witness::{HeldValue, held_value, other_clauses_permit};

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

/// Whether the clauses of `line`'s condition permit a witness at `args`.
fn permits(line: &str, (left, right): (&str, &str), params: &[&str], args: &[&str]) -> bool {
    let owner = format!("function pick({}) {{\n{line}\n}}", params.join(", "));
    other_clauses_permit(
        line,
        left,
        right,
        &strings(args),
        &strings(params),
        Some(&owner),
    )
}

const X5: (&str, &str) = ("x", "5");

#[test]
fn a_single_clause_is_never_withheld() {
    assert!(permits("  if (x >= 5) return 1;", X5, &["x"], &["5"]));
    assert!(permits("  return x >= 5;", X5, &["x"], &["5"]));
    assert!(permits("  const f = (x) => x >= 5;", X5, &["x"], &["5"]));
    // No parameter facts and an unusual shape: still no logical operator.
    assert!(permits("  while (x >= 5) {", X5, &[], &["5"]));
}

#[test]
fn a_held_conjunct_permits_and_a_failing_one_withholds() {
    let line = "  if (x >= 5 && enabled) return 1;";
    let params = ["x", "enabled"];
    assert!(permits(line, X5, &params, &["5", "true"]));
    assert!(!permits(line, X5, &params, &["5", "false"]));
    assert!(permits(
        "  if (enabled && x >= 5) return 1;",
        X5,
        &params,
        &["5", "true"]
    ));
    assert!(permits(
        "  if (x >= 5 && !enabled) return 1;",
        X5,
        &params,
        &["5", "false"]
    ));
    assert!(!permits(
        "  if (x >= 5 && !enabled) return 1;",
        X5,
        &params,
        &["5", "true"]
    ));
}

#[test]
fn a_failing_disjunct_permits_and_a_holding_one_withholds() {
    let line = "  if (x >= 5 || force) return 1;";
    let params = ["x", "force"];
    assert!(permits(line, X5, &params, &["5", "false"]));
    assert!(!permits(line, X5, &params, &["5", "true"]));
}

#[test]
fn comparison_clauses_evaluate_literal_arguments() {
    let line = "  return x >= 5 && y > 0;";
    let params = ["x", "y"];
    assert!(permits(line, X5, &params, &["5", "1"]));
    assert!(!permits(line, X5, &params, &["5", "0"]));
    assert!(!permits(line, X5, &params, &["5", "-1"]));
    let text = "  if (x >= 5 && mode === 'a') return 1;";
    let params = ["x", "mode"];
    assert!(permits(text, X5, &params, &["5", "'a'"]));
    assert!(permits(text, X5, &params, &["5", "\"a\""]));
    assert!(!permits(text, X5, &params, &["5", "'b'"]));
    // A number against a string is a loose-equality coercion: unknown.
    assert!(!permits(text, X5, &params, &["5", "1"]));
    assert!(permits(
        "  if (x >= 5 && mode !== 'a') return 1;",
        X5,
        &params,
        &["5", "'b'"]
    ));
}

#[test]
fn an_unknown_other_clause_withholds() {
    let params = ["x", "enabled"];
    let line = "  if (x >= 5 && enabled) return 1;";
    // A non-literal, object, spread or missing argument is unknown.
    for args in [
        &["5", "flag"][..],
        &["5", "{ on: true }"],
        &["5", "!0"],
        &["5", "1"],
        &["5"],
        &["...rest", "true"],
    ] {
        assert!(!permits(line, X5, &params, args), "{args:?}");
    }
    // A call, a property read, a derived local or an unlisted name is unknown.
    for clause in ["ready()", "state.on", "other", "enabled.length > 0"] {
        let line = format!("  if (x >= 5 && {clause}) return 1;");
        assert!(!permits(&line, X5, &params, &["5", "true"]), "{clause}");
    }
}

#[test]
fn missing_parameter_facts_withhold_a_compound_condition() {
    let line = "  if (x >= 5 && enabled) return 1;";
    assert!(!permits(line, X5, &[], &["5", "true"]));
}

#[test]
fn a_written_parameter_withholds() {
    let line = "  if (x >= 5 && enabled) return 1;";
    let owner =
        "function pick(x, enabled) {\n  enabled = false;\n  if (x >= 5 && enabled) return 1;\n}";
    let params = strings(&["x", "enabled"]);
    let args = strings(&["5", "true"]);
    assert!(!other_clauses_permit(
        line,
        "x",
        "5",
        &args,
        &params,
        Some(owner)
    ));
    // Without any owner text nothing shows the parameter is unwritten.
    assert!(!other_clauses_permit(line, "x", "5", &args, &params, None));
}

#[test]
fn mixed_grouped_ternary_and_unreadable_conditions_withhold() {
    let params = ["x", "a", "b"];
    let args = ["5", "true", "true"];
    for line in [
        "  if (x >= 5 && a || b) return 1;",
        "  if (x >= 5 && (a || b)) return 1;",
        "  if ((x >= 5 && a)) return 1;",
        "  if (!(x >= 5 && a)) return 1;",
        "  if (x >= 5 && a ? b : false) return 1;",
        "  if (x >= 5 && a ?? b) return 1;",
        "  if (x >= 5 && a /* why */) return 1;",
        "  if (x >= 5 && `${a}`) return 1;",
        "  if (x >= 5 && a && x >= 5) return 1;",
        "  const ok = x >= 5 && a;",
        "  function pick(x, a) { if (x >= 5 && a) return 1; }",
    ] {
        assert!(!permits(line, X5, &params, &args), "{line}");
    }
}

#[test]
fn return_arrow_and_else_if_shapes_are_read() {
    let params = ["x", "enabled"];
    assert!(permits(
        "  return x >= 5 && enabled;",
        X5,
        &params,
        &["5", "true"]
    ));
    assert!(!permits(
        "  return x >= 5 && enabled;",
        X5,
        &params,
        &["5", "false"]
    ));
    // An arrow owner's text is the arrow itself: its signature is the first
    // copy of each parameter name.
    let arrow = "export const pick = (x, enabled) => x >= 5 && enabled;";
    let at = |args: &[&str]| {
        other_clauses_permit(
            arrow,
            "x",
            "5",
            &strings(args),
            &strings(&["x", "enabled"]),
            Some(arrow),
        )
    };
    assert!(at(&["5", "true"]));
    assert!(!at(&["5", "false"]));
    assert!(permits(
        "  } else if (x >= 5 && enabled) {",
        X5,
        &params,
        &["5", "true"]
    ));
    assert!(!permits(
        "  } else if (x >= 5 && enabled) {",
        X5,
        &params,
        &["5", "false"]
    ));
}

#[test]
fn a_parenthesized_changed_clause_is_the_comparison() {
    let line = "  if ((total >= 100) || ready) {";
    let params = ["total", "ready"];
    let changed = ("total", "100");
    assert!(permits(line, changed, &params, &["100", "false"]));
    assert!(!permits(line, changed, &params, &["100", "true"]));
    // A group around several clauses is not one known clause.
    assert!(!permits(
        "  if (total >= 100 || (ready && total)) {",
        changed,
        &params,
        &["100", "false"]
    ));
}

#[test]
fn typeof_and_string_length_clauses_read_literal_arguments() {
    let line = "  if (typeof str !== 'string' || str.length === 0 || str.length >= 5) {";
    let params = ["str", "pad"];
    let changed = ("str.length", "5");
    assert!(permits(line, changed, &params, &["'abcde'", "''"]));
    // The empty string makes the second `||` clause hold.
    assert!(!permits(line, changed, &params, &["''", "''"]));
    // A number makes the `typeof` clause hold, and its length is unknown.
    assert!(!permits(line, changed, &params, &["5", "''"]));
    // UTF-16 length: one crab is two code units.
    assert!(permits(
        "  if (str.length === 2 || str.length >= 5) {",
        changed,
        &params,
        &["'abcde'", "''"]
    ));
    assert!(!permits(
        "  if (str.length < 9 || str.length >= 5) {",
        changed,
        &params,
        &["'abcde'", "''"]
    ));
}

#[test]
fn a_clause_on_its_own_line_of_a_wrapped_condition_withholds() {
    let owner = "function pick(x, enabled) {\n  if (\n    enabled &&\n    x >= 5\n  ) return 1;\n}";
    let args = strings(&["5", "false"]);
    let params = strings(&["x", "enabled"]);
    assert!(!other_clauses_permit(
        "    x >= 5",
        "x",
        "5",
        &args,
        &params,
        Some(owner)
    ));
    let leading = "function pick(x, enabled) {\n  return (\n    x >= 5\n    && enabled\n  );\n}";
    assert!(!other_clauses_permit(
        "    x >= 5",
        "x",
        "5",
        &args,
        &params,
        Some(leading)
    ));
    // The same line with no neighbouring join is a single clause.
    let alone = "function pick(x, enabled) {\n  if (\n    x >= 5\n  ) return 1;\n}";
    assert!(other_clauses_permit(
        "    x >= 5",
        "x",
        "5",
        &args,
        &params,
        Some(alone)
    ));
}

/// As [`permits`], with `before` as an extra owner line above the condition.
fn permits_after(before: &str, args: &[&str]) -> bool {
    let line = "  if (x >= 5 && enabled) return 1;";
    let owner = format!("function pick(x, enabled) {{\n{before}\n{line}\n}}");
    other_clauses_permit(
        line,
        "x",
        "5",
        &strings(args),
        &strings(&["x", "enabled"]),
        Some(&owner),
    )
}

#[test]
fn every_rebinding_spelling_withholds() {
    assert!(permits_after("  const y = enabled;", &["5", "true"]));
    assert!(permits_after("  this.enabled = enabled;", &["5", "true"]));
    assert!(permits_after(
        "  // enabled = flag from the caller",
        &["5", "true"]
    ));
    assert!(permits_after(
        "  log('enabled =', enabled);",
        &["5", "true"]
    ));
    assert!(permits_after(
        "  /* enabled = true by default */",
        &["5", "true"]
    ));
    assert!(permits_after("  const y = f(x, enabled);", &["5", "true"]));
    assert!(permits_after(
        "  rows.map((row) => row + (enabled ? 1 : 0));",
        &["5", "true"]
    ));
    assert!(permits_after(
        "  log({ enabled: enabled }, [enabled]);",
        &["5", "true"]
    ));
    for before in [
        "  enabled &&= false;",
        "  enabled ||= false;",
        "  enabled ??= false;",
        "  enabled >>>= 1;",
        "  [enabled] = [false];",
        "  [x, enabled] = [1, false];",
        "  ({ enabled } = { enabled: false });",
        "  ({ on: enabled } = opts);",
        "  for (enabled of [false]) {}",
        "  for (enabled in table) {}",
        "  for (const enabled of [false]) {}",
        "  for (const [k, enabled] of rows) {}",
        "  { const { enabled } = opts; }",
        "  var { enabled } = opts;",
        "  try {} catch (enabled) {}",
        "  rows.map(enabled => enabled);",
        "  rows.map((enabled) => enabled);",
        "  rows.map((enabled, index) => enabled);",
        "  function inner(enabled: boolean) {}",
        "  ++enabled;",
        "  (enabled) = false;",
        "  [enabled, k = 1] = [false, 2];",
        "  ({ enabled, k = 3 } = opts);",
        "  ({ enabled, z: { k = 3 } } = opts);",
        "  for ([enabled, k = 1] of rows) {}",
        "  [enabled, k = Math.max(1, 2)] = pair;",
    ] {
        assert!(!permits_after(before, &["5", "true"]), "{before}");
    }
}

#[test]
fn a_join_spelled_only_in_a_string_or_comment_is_a_single_clause() {
    let op = ("op", "'a&&c'");
    assert!(permits(
        "  if (op === 'a&&c') return 1;",
        op,
        &["op"],
        &["'a&&c'"]
    ));
    assert!(permits(
        "  if (x >= 5 /* && */) return 1;",
        X5,
        &["x"],
        &["5"]
    ));
    assert!(permits(
        "  if (x >= 5) return 1; // a || b",
        X5,
        &["x"],
        &["5"]
    ));
    assert!(permits(
        "  if (x >= 5) return `a || b`;",
        X5,
        &["x"],
        &["5"]
    ));
    // A real join next to a quoted one is still read.
    assert!(!permits(
        "  if (x >= 5 && s === '||') return 1;",
        X5,
        &["x", "s"],
        &["5", "'a'"]
    ));
}

#[test]
fn a_default_in_the_owner_signature_keeps_a_passed_argument() {
    let line = "  if (x >= 5 && enabled) return 1;";
    let owner = format!("function pick(x: number, enabled: boolean = true) {{\n{line}\n}}");
    let at = |args: &[&str]| {
        other_clauses_permit(
            line,
            "x",
            "5",
            &strings(args),
            &strings(&["x", "enabled"]),
            Some(&owner),
        )
    };
    assert!(at(&["5", "true"]));
    assert!(!at(&["5", "false"]));
    // The default itself is never read: a missing or `undefined` argument is unknown.
    assert!(!at(&["5"]));
    assert!(!at(&["5", "undefined"]));
}

#[test]
fn a_ternary_branch_is_not_part_of_the_condition() {
    let params = ["x", "a", "b"];
    let args = ["5", "true", "true"];
    assert!(permits(
        "  return x >= 5 ? a && b : false;",
        X5,
        &params,
        &args
    ));
    assert!(permits(
        "  return x >= 5 ? \"y\" : (a || \"n\");",
        X5,
        &params,
        &args
    ));
    // A join in the test itself withholds: the branches decide too.
    assert!(!permits(
        "  return x >= 5 && a ? 1 : 2;",
        X5,
        &params,
        &args
    ));
}

#[test]
fn a_regex_literal_does_not_hide_a_join() {
    let params = ["x", "label"];
    let args = ["5", "\"zzz\""];
    assert!(!permits(
        "  if (/a\"b/.test(label) && x >= 5) return 1;",
        X5,
        &params,
        &args
    ));
    assert!(!permits(
        "  if (/\\/\\//.test(label) && x >= 5) return 1;",
        X5,
        &params,
        &args
    ));
    // A division is not a regex.
    assert!(permits(
        "  if (x >= 5) return label / 2 / 3;",
        X5,
        &params,
        &args
    ));
}

#[test]
fn wrapped_conditions_with_groups_comments_and_blank_lines_withhold() {
    let args = strings(&["5", "false"]);
    let params = strings(&["x", "enabled"]);
    for owner in [
        "function pick(x, enabled) {\n  if (\n    enabled && (\n      x >= 5\n    )\n  ) return 1;\n}",
        "function pick(x, enabled) {\n  if (\n    enabled && // gate\n    x >= 5\n  ) return 1;\n}",
        "function pick(x, enabled) {\n  if (\n    enabled &&\n\n    x >= 5\n  ) return 1;\n}",
        "function pick(x, enabled) {\n  if ((\n    x >= 5\n  ) && enabled) return 1;\n}",
    ] {
        assert!(
            !other_clauses_permit("    x >= 5", "x", "5", &args, &params, Some(owner)),
            "{owner}"
        );
    }
}

#[test]
fn a_question_mark_in_a_regex_or_comment_is_not_a_ternary() {
    let params = ["u", "x"];
    for (line, args) in [
        (
            "  if (/^https?:/.test(u) && x >= 5) return 1;",
            ["'ftp:'", "5"],
        ),
        (
            "  if (/^https?:/.test(u) || x >= 5) return 1;",
            ["'http:'", "5"],
        ),
        (
            "  return /^https?:/.test(u) && x >= 5 ? 1 : 2;",
            ["'ftp:'", "5"],
        ),
        (
            "  if (/^(ab)?$/.test(u) && x >= 5) return 1;",
            ["'zz'", "5"],
        ),
        ("  if (/\\)/.test(u) && x >= 5) return 1;", ["'ftp'", "5"]),
        ("  if (u /* why? */ && x >= 5) return 1;", ["'a'", "5"]),
    ] {
        assert!(!permits(line, X5, &params, &args), "{line}");
    }
    // The same literals on a single-clause line change nothing.
    assert!(permits(
        "  if (x >= 5) return /^a?$/.test(u);",
        X5,
        &params,
        &["'a'", "5"]
    ));
    assert!(permits(
        "  if (x >= 5 /* ok? */) return 1;",
        X5,
        &params,
        &["'a'", "5"]
    ));
}

#[test]
fn a_url_or_comment_beside_a_wrapped_join_still_withholds() {
    let args = strings(&["5", "'zzz'"]);
    let params = strings(&["x", "host"]);
    for owner in [
        "function pick(x, host) {\n  if (host === \"http://a\" &&\n      x >= 5\n  ) return 1;\n}",
        "function pick(x, host) {\n  if (host === 'a//b' &&\n      x >= 5\n  ) return 1;\n}",
        "function pick(x, host) {\n  if (host === `//` &&\n      x >= 5\n  ) return 1;\n}",
        "function pick(x, host) {\n  if (host && /* gate */\n      x >= 5\n  ) return 1;\n}",
        "function pick(x, host) {\n  if (host &&\n      /* why */\n      x >= 5\n  ) return 1;\n}",
        "function pick(x, host) {\n  if (host &&\n      /* why\n         more */\n      x >= 5\n  ) return 1;\n}",
        "function pick(x, host) {\n  if (\n      x >= 5\n      /* g */ && host) return 1;\n}",
    ] {
        assert!(
            !other_clauses_permit("      x >= 5", "x", "5", &args, &params, Some(owner)),
            "{owner}"
        );
    }
    // A `//` in a string on a neighbouring line with no join is still alone.
    let alone = "function pick(x, host) {\n  const u = \"http://a\";\n  if (\n      x >= 5\n  ) return 1;\n}";
    assert!(other_clauses_permit(
        "      x >= 5",
        "x",
        "5",
        &args,
        &params,
        Some(alone)
    ));
}

#[test]
fn a_rebinding_after_a_division_string_template_or_regex_class_withholds() {
    for before in [
        "  let i = 0; let k = i++ / 2; enabled = false;",
        "  let i = 9; let k = i-- / 2; enabled = false;",
        "  const t = \"a\" / 2; enabled = false;",
        "  const t = `a` / 2; enabled = false;",
        "  const t = `${\"`\"}`;\n  enabled = false;",
        "  const t = `${ { a: 1 }.a }`;\n  enabled = false;",
        "  const r = /[/]'/; enabled = false;",
        "  const t = `${`${1}`}`; enabled = false;",
    ] {
        assert!(!permits_after(before, &["5", "true"]), "{before}");
    }
    // Twins with no rebinding keep the credit.
    for before in [
        "  let i = 0; let k = i++ / 2;",
        "  const t = \"a\" / 2;",
        "  const t = `${\"`\"}`;",
        "  const r = /[/]'/;",
    ] {
        assert!(permits_after(before, &["5", "true"]), "{before}");
    }
    // A name mentioned only inside a template substitution's string stays a read.
    assert!(permits_after(
        "  log(`${'enabled = 1'}`, enabled);",
        &["5", "true"]
    ));
    // An unterminated template or comment means the scan lost track: withhold.
    assert!(!permits_after("  const t = `open;", &["5", "true"]));
    assert!(!permits_after("  /* open", &["5", "true"]));
}

#[test]
fn a_long_one_line_table_of_the_name_withholds_quickly() {
    let short = "  const v = [enabled, enabled];";
    assert!(permits_after(short, &["5", "true"]));
    let table = vec!["enabled"; 20_000].join(", ");
    let long = format!("  const v = [{table}];");
    assert!(!permits_after(&long, &["5", "true"]));
    let arrow = format!("  const f = (enabled{}) => 1;", ", a".repeat(2_000));
    assert!(!permits_after(&arrow, &["5", "true"]));
}

#[test]
fn a_non_null_assertion_or_keyword_property_before_a_division_is_not_a_regex() {
    let params = ["x", "y"];
    assert!(!permits(
        "  if (y! / 2 > 1 && x >= 5) return 1;",
        X5,
        &params,
        &["5", "0"]
    ));
    assert!(!permits(
        "  if (y! / 2 > 1 || x >= 5) return 1;",
        X5,
        &params,
        &["5", "4"]
    ));
    for before in [
        "  const r = x! / 2, g = (enabled = false);",
        "  const r = rows[0]! / 2; enabled = false;",
        "  const r = o.of / 2; enabled = false;",
        "  const r = o.return / 2; enabled = false;",
    ] {
        assert!(!permits_after(before, &["5", "true"]), "{before}");
    }
    // A prefix `!` before a regex literal is still a regex: no rebinding here.
    assert!(permits_after(
        "  const ok = !/'/.test('a');",
        &["5", "true"]
    ));
    assert!(permits_after("  if (!/'/.test('a')) {}", &["5", "true"]));
}

#[test]
fn jsx_text_apostrophes_withhold_a_joined_clause_and_keep_a_single_one() {
    // `don't` opens a quote the scan cannot close on its line: withhold.
    assert!(!permits_after(
        "  const a = <p>don't</p>;\n  enabled = false;\n  const b = <p>it's</p>;",
        &["5", "true"]
    ));
    assert!(!permits_after("  const a = <p>don't</p>;", &["5", "true"]));
    // A single-clause condition keeps its reading beside the same text.
    let line = "  if (x >= 5) return 1;";
    let owner = format!("function pick(x) {{\n  const a = <p>don't</p>;\n{line}\n}}");
    assert!(other_clauses_permit(
        line,
        "x",
        "5",
        &strings(&["5"]),
        &strings(&["x"]),
        Some(&owner)
    ));
    // A string or regex that reaches the end of its line withholds.
    assert!(!permits_after("  const r = /abc", &["5", "true"]));
    assert!(!permits_after("  const t = 'abc", &["5", "true"]));
    // An unterminated template substitution withholds.
    assert!(!permits_after("  const t = `${", &["5", "true"]));
}

#[test]
fn a_long_owner_without_semicolons_keeps_a_closed_call_argument() {
    let filler = "  const k = 1\n".repeat(300);
    assert!(permits_after(
        &format!("  log(x, enabled)\n{filler}"),
        &["5", "true"]
    ));
    assert!(permits_after(
        &format!("  log([x, enabled])\n{filler}"),
        &["5", "true"]
    ));
    // A pattern still open past the window withholds.
    let names = vec!["a"; 2_000].join(", ");
    assert!(!permits_after(
        &format!("  [enabled, {names}] = rows"),
        &["5", "true"]
    ));
}

#[test]
fn each_line_read_alone_still_sees_a_join_the_whole_text_scan_misses() {
    // A lone backtick in JSX text opens a template that swallows the lines
    // below it in the whole-text reading; the line read alone keeps its join.
    let owner = "function pick(x, enabled) {\n  const a = <p>a ` b</p>;\n  if (enabled &&\n      x >= 5\n  ) return 1;\n}";
    assert!(!other_clauses_permit(
        "      x >= 5",
        "x",
        "5",
        &strings(&["5", "false"]),
        &strings(&["x", "enabled"]),
        Some(owner)
    ));
}

#[test]
fn keyword_named_properties_divide_and_long_open_patterns_withhold() {
    // `o.of` is a property: the `/` after it divides, so nothing is lost.
    assert!(permits_after("  const r = o.of / 2;", &["5", "true"]));
    assert!(permits_after("  const r = o.return / 2;", &["5", "true"]));
    // A destructuring pattern still open past the scan window withholds even
    // when its names are not plain parameter text.
    let targets = vec!["o.a"; 1_000].join(", ");
    assert!(!permits_after(
        &format!("  [enabled, {targets}] = rows"),
        &["5", "true"]
    ));
}

#[test]
fn number_predicates_read_a_literal_argument() {
    let line = "  if (!Number.isInteger(size) || size <= 0) throw new Error('bad');";
    let params = ["arr", "size"];
    let s0 = ("size", "0");
    assert!(permits(line, s0, &params, &["[1, 2, 3]", "0"]));
    assert!(!permits(line, s0, &params, &["[1, 2, 3]", "0.5"]));
    assert!(!permits(line, s0, &params, &["[1, 2, 3]", "'0'"]));
    assert!(!permits(line, s0, &params, &["[1, 2, 3]", "n"]));
    // Without the `!` the predicate holds at 0, so under `||` it decides.
    assert!(!permits(
        "  if (Number.isInteger(size) || size <= 0) throw new Error('bad');",
        s0,
        &params,
        &["[1, 2, 3]", "0"]
    ));
    assert!(permits(
        "  if (Number.isFinite(size) && size <= 0) throw new Error('bad');",
        s0,
        &params,
        &["[1, 2, 3]", "0"]
    ));
    assert!(!permits(
        "  if (Number.isNaN(size) && size <= 0) throw new Error('bad');",
        s0,
        &params,
        &["[1, 2, 3]", "0"]
    ));
    // An unknown predicate or a rebound `Number` is unknown.
    assert!(!permits(
        "  if (!Number.isWhole(size) || size <= 0) throw new Error('bad');",
        s0,
        &params,
        &["[1, 2, 3]", "0"]
    ));
    let owner = format!("function pick(arr, size) {{\n  const Number = fake;\n{line}\n}}");
    assert!(!other_clauses_permit(
        line,
        "size",
        "0",
        &strings(&["[1, 2, 3]", "0"]),
        &strings(&params),
        Some(&owner)
    ));
}

#[test]
fn jsx_closing_tags_and_multi_line_text_keep_the_reading() {
    // `</p>` is a closing tag, not a regex that runs to the line break.
    for before in [
        "  const a = <p>hi</p>;",
        "  const a = <Foo a={1} />;",
        "  const a = (\n    <div>\n      <b>t</b>\n    </div>\n  );",
    ] {
        assert!(permits_after(before, &["5", "true"]), "{before}");
    }
    // A join inside a multi-line template or block comment is not code.
    let single = "  if (x >= 5) return 1;";
    for owner in [
        format!("function pick(x) {{\n  const s = `a &&\n  b ||`;\n{single}\n}}"),
        format!("function pick(x) {{\n  const s = `\n  a &&\n`;\n{single}\n}}"),
        format!("function pick(x) {{\n{single}\n  /*\n  && y\n  */\n}}"),
    ] {
        assert!(
            other_clauses_permit(
                single,
                "x",
                "5",
                &strings(&["5"]),
                &strings(&["x"]),
                Some(&owner)
            ),
            "{owner}"
        );
    }
    // A template spanning lines is not a lost scan.
    assert!(permits_after("  const t = `a\nb`;", &["5", "true"]));
}

#[test]
fn every_non_null_value_and_loop_word_is_read_before_a_slash() {
    for before in [
        "  const r = rows[0]! / 2;",
        "  const r = f()! / 2;",
        "  const r = ab_! / 2;",
        "  const r = $! / 2;",
        "  for (const k of /'/.exec('a') ?? []) {}",
    ] {
        assert!(permits_after(before, &["5", "true"]), "{before}");
    }
}

#[test]
fn a_long_balanced_group_after_the_name_still_withholds_past_the_window() {
    // The name's own bracket never closes inside the window, even though the
    // window holds closed inner groups.
    let groups = vec!["(o.a)"; 600].join(", ");
    assert!(!permits_after(
        &format!("  [enabled, {groups}] = rows"),
        &["5", "true"]
    ));
}

#[test]
fn number_predicate_edges() {
    let params = ["x", "m"];
    let safe = "  if (Number.isSafeInteger(m) && x >= 5) return 1;";
    assert!(permits(safe, X5, &params, &["5", "9007199254740991"]));
    assert!(permits(safe, X5, &params, &["5", "-9007199254740991"]));
    assert!(!permits(safe, X5, &params, &["5", "9007199254740992"]));
    assert!(!permits(safe, X5, &params, &["5", "-9007199254740992"]));
    assert!(!permits(safe, X5, &params, &["5", "0.5"]));
    // `Number.isNaN` never coerces: a string is not NaN.
    assert!(permits(
        "  if (!Number.isNaN(m) && x >= 5) return 1;",
        X5,
        &params,
        &["5", "'a'"]
    ));
    // An unknown argument stays unknown under `||` and negation.
    for line in [
        "  if (Number.isInteger(m) || x >= 5) return 1;",
        "  if (!Number.isInteger(m) && x >= 5) return 1;",
        "  if (!Number.isNaN(m) && x >= 5) return 1;",
    ] {
        assert!(!permits(line, X5, &params, &["5", "foo"]), "{line}");
    }
}

#[test]
fn a_regex_of_a_closing_angle_is_still_a_regex() {
    assert!(permits_after(
        "  const s = 'a'.replace(/>/g, '');",
        &["5", "true"]
    ));
    assert!(!permits_after(
        "  const s = 'a'.replace(/>/g, ''); enabled = false;",
        &["5", "true"]
    ));
}

#[test]
fn a_misread_template_around_the_changed_line_falls_back_to_each_line() {
    // JSX text with a lone backtick on two lines: the whole-text scan reads
    // the wrapped condition between them as template text.
    let owner = "function pick(x, enabled) {\n  const a = <p>run `npm</p>;\n  if (\n    x >= 5\n    && enabled) return 1;\n  const b = <p>test`</p>;\n}";
    assert!(!other_clauses_permit(
        "    x >= 5",
        "x",
        "5",
        &strings(&["5", "false"]),
        &strings(&["x", "enabled"]),
        Some(owner)
    ));
}

#[test]
fn only_an_adjacent_angle_or_an_attribute_brace_makes_a_tag_slash() {
    // `< /re/` with a space is a comparison with a regex literal.
    assert!(!permits_after(
        "  const q = 1 < /a'/.source.length; enabled = false;",
        &["5", "true"]
    ));
    assert!(permits_after(
        "  const q = 1 < /a'/.source.length;",
        &["5", "true"]
    ));
    assert!(permits_after("  const a = <br/>;", &["5", "true"]));
}

#[test]
fn a_keyword_before_a_tag_slash_withholds() {
    for before in [
        "  const e = <Foo of/>; enabled = false; const r = 1/2;",
        "  const e = <Foo of/>;",
        "  const ok = (() => { return />'/.test('a'); })(); enabled = false; // it's",
    ] {
        assert!(!permits_after(before, &["5", "true"]), "{before}");
    }
}

#[test]
fn a_spread_reads_the_name_and_a_rest_element_binds_it() {
    let held = |line: &str| held_value(&format!("function f(s) {{\n  {line}\n"), "s", None);
    for read in [
        "const l = [...s];",
        "const l = [1, ...s];",
        "const o = { ...s, a: 1 };",
        "log(...s);",
        "if (every(...s)) {",
        "for (const c of [...s]) {",
    ] {
        assert_eq!(held(read), HeldValue::Kept, "{read}");
    }
    for bound in [
        "[...s] = xs;",
        "const [a, ...s] = xs;",
        "({ a, ...s } = o);",
        "for (const [a, ...s] of rows) {",
        "const g = (...s) => s.length;",
        "function g(...s) {",
        "function g(a, ...s: string[]) {",
        "function g({ a, ...s }) {",
    ] {
        assert_eq!(held(bound), HeldValue::Written, "{bound}");
    }
}
