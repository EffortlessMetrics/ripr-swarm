//! Source answer keys for #6373. The named CLI fixtures independently check
//! today's partial Go outcome. Neither path executes the Go subjects.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{error::Error, fs, path::Path};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

struct Subject {
    source: String,
    tests: String,
    answers: Value,
}

fn bounds(value: &Value) -> Result<[usize; 2]> {
    Ok(serde_json::from_value(value.clone())?)
}

fn at<'a>(source: &'a str, span: &Value) -> Result<&'a str> {
    let [start, end] = bounds(span)?;
    source
        .get(start..end)
        .ok_or_else(|| "invalid UTF-8 byte span".into())
}

fn load(name: &str, old: &str, new: &str) -> Result<Subject> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name);
    let answers: Value = serde_json::from_slice(&fs::read(root.join("answers.json"))?)?;
    let source = fs::read_to_string(root.join("input/policy.go"))?;
    let tests = fs::read_to_string(root.join("input/policy_test.go"))?;
    let module = fs::read_to_string(root.join("input/go.mod"))?;
    let patch = fs::read_to_string(root.join("diff.patch"))?;
    assert_eq!(at(&source, &answers["head_probe"])?, new);
    let mut base = source.clone();
    let [start, end] = bounds(&answers["head_probe"])?;
    base.replace_range(start..end, old);
    assert_eq!(at(&base, &answers["base_probe"])?, old);
    for (key, text) in [
        ("base_sha256", &base),
        ("source_sha256", &source),
        ("tests_sha256", &tests),
        ("patch_sha256", &patch),
        ("module_sha256", &module),
    ] {
        assert_eq!(
            answers[key],
            format!("{:x}", Sha256::digest(text)),
            "{name}: {key}"
        );
    }
    Ok(Subject {
        source,
        tests,
        answers,
    })
}

#[test]
fn receiver_owner() -> Result {
    let Subject {
        source,
        tests,
        answers,
    } = load("go_receiver_owner", "return 9", "return 10")?;
    assert!(
        source
            .lines()
            .any(|line| line == "type scorer interface{ Score() int }")
    );
    assert!(tests.lines().any(|line| line == r#"import tt "testing""#));
    let owners = answers["owners"].as_object().ok_or("owners")?;
    assert_eq!(owners.len(), 2);
    let rows = answers["relations"].as_array().ok_or("relations")?;
    assert_eq!(rows.len(), 4);
    for (row, (name, call, owner, limit)) in rows.iter().zip([
        ("Test", "(Retail{}).Score()", Some("Retail.Score"), None),
        (
            "Test2",
            "(&Wholesale{}).Score()",
            Some("Wholesale.Score"),
            None,
        ),
        (
            "TestIndirect",
            "subject.Score()",
            None,
            Some("go_interface_dispatch"),
        ),
        ("TestBound", "read()", None, Some("go_function_value")),
    ]) {
        assert_eq!(row["test"], name);
        let header = at(&tests, &row["header"])?;
        assert_eq!(header, format!("func {name}(t *tt.T)"));
        let [_, body_start] = bounds(&row["header"])?;
        let body_end = body_start + tests[body_start..].find("\n}").ok_or("test body end")?;
        let [call_start, call_end] = bounds(&row["call"])?;
        assert!(body_start <= call_start && call_end <= body_end);
        assert_eq!(at(&tests, &row["call"])?, call);
        assert_eq!(
            row.get("owner"),
            Some(&serde_json::json!(owner)),
            "{name}: concrete owner"
        );
        assert_eq!(
            row.get("limitation"),
            Some(&serde_json::json!(limit)),
            "{name}: limitation"
        );
        assert_eq!(
            row.get("propagation"),
            Some(&serde_json::json!(limit.map(|_| "propagation_unknown")))
        );
        if limit == Some("go_function_value") {
            assert!(tests[body_start..call_start].contains("read := (Retail{}).Score"));
        }
        if limit == Some("go_interface_dispatch") {
            assert!(tests[body_start..call_start].contains("var subject scorer = Retail{}"));
        }
    }
    let excluded = &answers["excluded_test"];
    assert_eq!(excluded["name"], "Testlower");
    assert_eq!(excluded["reason"], "lowercase_suffix");
    assert_eq!(at(&tests, &excluded["header"])?, "func Testlower(t *tt.T)");
    for (name, kind, header, result) in [
        ("Retail.Score", "value", "func (Retail) Score() int", 10),
        (
            "Wholesale.Score",
            "pointer",
            "func (*Wholesale) Score() int",
            20,
        ),
    ] {
        let owner = owners.get(name).ok_or("missing owner")?;
        assert_eq!(owner["receiver_kind"], kind);
        let declaration = at(&source, &owner["span"])?;
        assert!(declaration.starts_with(header));
        assert!(declaration.ends_with(&format!("{{ return {result} }}")));
    }
    Ok(())
}

fn threshold(name: &str, owner: &str, old: &str, new: &str) -> Result {
    let Subject {
        source,
        tests,
        answers,
    } = load(name, old, new)?;
    assert_eq!(answers["owner"], owner);
    let discount = owner == "Discount";
    let (signature, yes, no) = if discount {
        ("Discount(total int)", "10", "0")
    } else {
        ("Clamp(x, max int)", "max", "x")
    };
    assert_eq!(
        source,
        format!(
            "package policy\n\nfunc {signature} int {{\n\tif {new} {{\n\t\treturn {yes}\n\t}}\n\treturn {no}\n}}\n"
        )
    );
    let rows = answers["rows"].as_array().ok_or("threshold rows")?;
    assert_eq!(rows.len(), 3);
    for (row, (label, x)) in rows
        .iter()
        .zip([("Below", 99), ("Equal", 100), ("Above", 101)])
    {
        let (before, after) = if discount {
            (if x > 100 { 10 } else { 0 }, if x >= 100 { 10 } else { 0 })
        } else {
            (
                if x > 100 { 100 } else { x },
                if x >= 100 { 100 } else { x },
            )
        };
        assert_eq!(row["input"], x);
        assert_eq!(row["want"], after);
        assert_eq!(row["distinguishes"], before != after, "{owner} at {x}");
        let test = format!("Test{label}");
        assert_eq!(row["test"], test);
        let arguments = if discount {
            x.to_string()
        } else {
            format!("{x}, 100")
        };
        let assertion = at(&tests, &row["assertion"])?;
        assert_eq!(
            assertion,
            format!("if got := {owner}({arguments}); got != {after}")
        );
        let [start, end] = bounds(&row["assertion"])?;
        assert!(tests[..start].ends_with(&format!("func {test}(t *tt.T) {{\n\t")));
        assert!(tests[end..].starts_with(" {\n\t\tt.Fatal(got)\n\t}\n}"));
    }
    Ok(())
}

#[test]
fn same_line_predicates() -> Result {
    let Subject {
        source,
        tests,
        answers,
    } = load("go_same_line_predicates", "âge > 18", "âge >= 18")?;
    assert_eq!(answers["owner"], "Eligible");
    assert!(source.contains("func Eligible(âge int) bool {"));
    let base = source.replace("âge >= 18", "âge > 18");
    assert_eq!(at(&base, &answers["base_upper"])?, "âge <= 65");
    assert_eq!(answers["head_probe"], answers["lower"]["bytes"]);
    let [left, right] = bounds(&answers["operator"])?;
    assert_eq!(at(&source, &answers["operator"])?, ">=");
    let mut same_line = 0;
    let mut matched = Vec::new();
    for (key, expression) in [("lower", "âge >= 18"), ("upper", "âge <= 65")] {
        let row = &answers[key];
        let [start, end] = bounds(&row["bytes"])?;
        assert_eq!(at(&source, &row["bytes"])?, expression);
        let prefix = &source[..start];
        let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
        let column = prefix
            .rsplit('\n')
            .next()
            .ok_or("missing line")?
            .chars()
            .count()
            + 1;
        assert_eq!(row["line"], line);
        assert_eq!(
            bounds(&row["columns"])?,
            [column, column + expression.chars().count()]
        );
        if line == 4 {
            same_line += 1;
        }
        if start <= left && right <= end {
            matched.push(key);
        }
    }
    assert_eq!(same_line, 2);
    assert_eq!(matched, ["lower"]);
    let cases = answers["tests"].as_array().ok_or("missing test cases")?;
    assert_eq!(cases.len(), 2);
    for (row, (name, condition, distinguishes)) in cases.iter().zip([
        ("TestMinimum", "!Eligible(18)", true),
        ("TestMaximum", "!Eligible(65) || Eligible(66)", false),
    ]) {
        assert_eq!(row["name"], name);
        assert_eq!(at(&tests, &row["condition"])?, condition);
        assert_eq!(row["distinguishes"], distinguishes);
    }
    Ok(())
}

#[test]
fn skip_activation() -> Result {
    let Subject { tests, answers, .. } = load("go_skip_activation", "n > 0", "n >= 0")?;
    assert_eq!(answers["owner"], "Allowed");
    assert_eq!(
        answers["short_modes"],
        serde_json::json!([false, true, null])
    );
    assert_eq!(answers["selected"], "TestModes/active");
    let cases = [
        (
            "TestModes/skipped",
            Some(r#"s.Skip("disabled")"#),
            ["skip"; 3],
        ),
        (
            "TestModes/length",
            Some("tt.Short()"),
            ["eligible", "skip", "unknown"],
        ),
        (
            "TestModes/conditional",
            Some(r#"os.Getenv("RIPR_SKIP_EDGE") == "1""#),
            ["unknown"; 3],
        ),
        ("TestModes/active", None, ["eligible"; 3]),
        (
            "TestParent/blocked",
            Some("t.SkipNow()"),
            ["parent_skip"; 3],
        ),
    ];
    let rows = answers["rows"]
        .as_array()
        .ok_or("missing activation cases")?;
    assert_eq!(rows.len(), cases.len());
    let calls: Vec<_> = tests.match_indices("Allowed(0)").map(|(i, _)| i).collect();
    assert_eq!(calls.len(), cases.len());
    for ((path, blocker, states), (row, offset)) in cases.into_iter().zip(rows.iter().zip(calls)) {
        assert_eq!(row["path"], path);
        assert_eq!(at(&tests, &row["call"])?, "Allowed(0)");
        assert_eq!(bounds(&row["call"])?[0], offset);
        let (parent, child) = path.split_once('/').ok_or("expected subtest")?;
        let prefix = &tests[..offset];
        let function = prefix.rsplit_once("func Test").ok_or("missing test")?.1;
        assert!(function.starts_with(&parent[4..]));
        let call = function.rsplit_once("t.Run(").ok_or("missing child")?.1;
        assert!(call.starts_with(&format!(r#""{child}","#)));
        if let Some(blocker) = blocker {
            assert_eq!(at(&tests, &row["blocker"])?, blocker);
            assert!(bounds(&row["blocker"])?[1] <= offset);
        } else {
            assert!(row["blocker"].is_null());
        }
        assert_eq!(row["when_matching"], serde_json::json!(states));
        let selected = if path == "TestModes/active" {
            "eligible"
        } else {
            "selector_mismatch"
        };
        assert_eq!(row["when_selected"], selected);
    }
    Ok(())
}

#[test]
fn threshold_discount() -> Result {
    threshold(
        "go_threshold_discount",
        "Discount",
        "total > 100",
        "total >= 100",
    )
}

#[test]
fn threshold_clamp() -> Result {
    threshold("go_threshold_clamp", "Clamp", "x > max", "x >= max")
}

#[test]
fn example_empty_output() -> Result {
    let Subject { tests, answers, .. } =
        load("go_example_empty_output", "return \"ready\"", "return \"\"")?;
    let examples = answers["examples"].as_array().ok_or("example rows")?;
    assert_eq!(examples.len(), 2);
    for (row, (name, expected)) in examples.iter().zip([
        ("ExampleMessage_empty", Some("")),
        ("ExampleMessage_documented", None),
    ]) {
        assert_eq!(row["name"], name);
        assert_eq!(
            row.get("expected_stdout"),
            Some(&serde_json::json!(expected))
        );
        let body = at(&tests, &row["declaration"])?;
        let call = format!("func {name}() {{\n\tfmt.Print(Message())\n");
        if expected.is_some() {
            assert_eq!(body, format!("{call}\t// Output:\n}}"));
            let [start, end] = bounds(&row["declaration"])?;
            let [directive_start, directive_end] = bounds(&row["output_directive"])?;
            assert!(start <= directive_start && directive_end <= end);
            assert_eq!(at(&tests, &row["output_directive"])?, "// Output:");
        } else {
            assert_eq!(body, format!("{call}}}"));
            assert_eq!(row.get("output_directive"), Some(&Value::Null));
        }
    }
    Ok(())
}

#[test]
fn subtest_registration() -> Result {
    let Subject { answers, tests, .. } = load(
        "go_subtest_registration",
        "return \"first\"",
        "return \"a b\"",
    )?;
    let rows = answers["registrations"].as_array().ok_or("registrations")?;
    // A component is literal selector data. An ambiguous name keeps only
    // its established parent, even if Go gives the child a name at runtime.
    let cases = [
        ("TestExact", r#""outer case""#, None, Ok("outer_case")),
        ("TestExact", "`x.[a]+`", Some(0), Ok("x.[a]+")),
        ("TestNames", r#""scope""#, None, Ok("scope")),
        ("TestNames", r#""a b""#, Some(0), Err("duplicate")),
        ("TestNames", r#""a_b""#, Some(0), Err("duplicate")),
        ("TestNames", r#""a\tb""#, Some(0), Err("duplicate")),
        ("TestNames", r#""a_b#01""#, Some(0), Err("numbered_suffix")),
        ("TestNames", r#""""#, Some(0), Err("empty")),
        ("TestNames", r#""slash/name""#, Some(0), Err("slash")),
        (
            "TestNames",
            r#""\x01""#,
            Some(0),
            Err("unsupported_literal"),
        ),
        ("TestNames", "Name()", Some(0), Err("computed")),
    ];
    assert_eq!(rows.len(), cases.len());
    for (row, (test, spelling, parent, selector)) in rows.iter().zip(cases) {
        assert_eq!(row["test"], test);
        assert_eq!(row.get("parent"), Some(&serde_json::json!(parent)));
        assert_eq!(row.get("retrieval_parent"), row.get("parent"));
        assert_eq!(
            row.get("component"),
            Some(&serde_json::json!(selector.ok()))
        );
        assert_eq!(row.get("limit"), Some(&serde_json::json!(selector.err())));
        assert_eq!(at(&tests, &row["name"])?, spelling);

        let [call_start, call_end] = bounds(&row["call"])?;
        let [name_start, name_end] = bounds(&row["name"])?;
        let [callback_start, callback_end] = bounds(&row["callback"])?;
        assert!(call_start < name_start && name_end < callback_start && callback_end < call_end);
        let receiver = at(&tests, &row["receiver"])?;
        if parent.is_some() {
            let enclosing = rows
                .iter()
                .find(|r| r["test"] == test && r["parent"].is_null())
                .ok_or("parent registration")?;
            let [parent_start, parent_end] = bounds(&enclosing["callback"])?;
            assert!(parent_start < call_start && call_end < parent_end);
            assert_eq!(receiver, "child");
            assert_eq!(bounds(&row["receiver"])?[0], parent_start + "func(".len());
        } else {
            assert_eq!(receiver, "t");
            let [receiver_start, _] = bounds(&row["receiver"])?;
            assert!(tests[..receiver_start].ends_with(&format!("func {test}(")));
        }
        let callback = at(&tests, &row["callback"])?;
        assert!(callback.starts_with("func(") && callback.ends_with('}'));
        assert_eq!(
            at(&tests, &row["call"])?,
            format!("{receiver}.Run({spelling}, {callback})")
        );
    }
    let excluded = answers["excluded"].as_array().ok_or("excluded calls")?;
    assert_eq!(excluded.len(), 1);
    let [start, _] = bounds(&excluded[0])?;
    assert!(tests[..start].trim_end().ends_with("child := fake{}"));
    assert_eq!(
        at(&tests, &excluded[0])?,
        r#"child.Run("shadow", func(*testing.T) {})"#
    );
    Ok(())
}

#[test]
fn result_slots() -> Result {
    let Subject {
        source,
        tests,
        answers,
    } = load("go_result_slots", "nil", "ErrLimit")?;
    assert_eq!(answers["owner"], "Resolve");
    let slots = answers["slots"].as_array().ok_or("missing slots")?;
    assert_eq!(slots.len(), 2);
    for (row, (ty, role)) in slots
        .iter()
        .zip([("value *int", "return_value"), ("err error", "error_path")])
    {
        assert_eq!(at(&source, &row["declaration"])?, ty);
        assert_eq!(row["role"], role);
    }
    let cases = [
        ("case 0:", "nil", "nil", "TestEmpty", "Resolve(0)"),
        ("case 1:", "nil", "ErrLimit", "TestLimit", "Resolve(1)"),
        ("default:", "&code", "nil", "TestOther", "Resolve(2)"),
    ];
    let arms = answers["arms"].as_array().ok_or("missing switch arms")?;
    assert_eq!(arms.len(), cases.len());
    for (arm, (clause, left, right, test, call)) in arms.iter().zip(cases) {
        assert_eq!(at(&source, &arm["clause"])?, clause);
        let [_, end] = bounds(&arm["clause"])?;
        let first = end + "\n\t\treturn ".len();
        let second = first + left.len() + ", ".len();
        let values = arm["values"]
            .as_array()
            .ok_or("missing returned expressions")?;
        assert_eq!(values.len(), 2);
        for (value, offset, text) in [(&values[0], first, left), (&values[1], second, right)] {
            assert_eq!(bounds(value)?[0], offset);
            assert_eq!(at(&source, value)?, text);
        }
        assert_eq!(arm["test"], test);
        assert_eq!(at(&tests, &arm["call"])?, call);
        assert_eq!(arm["distinguishes"], clause == "case 1:");
    }
    assert_eq!(arms[1]["values"][1], answers["head_probe"]);
    let [start, _] = bounds(&answers["head_probe"])?;
    assert_eq!(
        bounds(&answers["base_probe"])?,
        [start, start + "nil".len()]
    );
    assert!(tests.contains("!errors.Is(err, ErrLimit)"));
    Ok(())
}
