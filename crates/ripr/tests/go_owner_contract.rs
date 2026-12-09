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
