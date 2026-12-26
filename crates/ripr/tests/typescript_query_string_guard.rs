//! RIPR-SPEC-0246 / #13726. Reading a native query builder on a real instance
//! does not by itself show the test can distinguish a removed type guard.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{fs, process::Command};

const SOURCE: &str = r#"export class Builder {
  entries: Record<string, any> = { q: 'term', n: ['1','2'] };
  get parameters(): URLSearchParams {
    const result = new URLSearchParams();
    for (const key in this.entries) {
      const entry = this.entries[key];
      if (Array.isArray(entry)) {
        for (const part of entry) { result.append(key, part); }
      } else {
        result.append(key,
          typeof entry === 'string' ? entry : JSON.stringify(entry),
        );
      }
    }
    return result;
  }
}
"#;
const STRING_CASE: &str = r#"test('strings', () => {
  const subject = new Builder();
  expect(subject.entries.q).toBe('term');
  expect(subject.parameters.toString()).toEqual('q=term&n=1&n=2');
  expect(subject.entries).toMatchObject({ q: 'term', n: ['1','2'] });
});"#;
const OBJECT_CASE: &str = r#"test('object', () => {
  const subject = new Builder();
  subject.entries = { o: { nested: true } };
  expect(subject.parameters.get('o')).toEqual('{"nested":true}');
});"#;

fn finding(
    source: &str,
    tests: &str,
    replacement: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path();
    fs::create_dir(path.join("src"))?;
    fs::create_dir(path.join("test"))?;
    fs::write(
        path.join("package.json"),
        r#"{"devDependencies":{"vitest":"*"}}"#,
    )?;
    fs::write(
        path.join("src/index.ts"),
        "export { Builder } from './builder';\n",
    )?;
    let old = source
        .lines()
        .find(|line| line.contains("typeof entry"))
        .ok_or("missing type guard")?;
    let new = old.replace("typeof entry === 'string'", replacement);
    fs::write(path.join("src/builder.ts"), source.replace(old, &new))?;
    fs::write(
        path.join("test/builder.test.ts"),
        format!(
            "import {{ test, expect }} from 'vitest';\nimport {{ Builder }} from '../src';\n{tests}\n"
        ),
    )?;
    let line = source
        .lines()
        .position(|line| line == old)
        .ok_or("missing old line")?
        + 1;
    fs::write(
        path.join("change.patch"),
        format!(
            "diff --git a/src/builder.ts b/src/builder.ts\n--- a/src/builder.ts\n+++ b/src/builder.ts\n@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"
        ),
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(path)
        .args([
            "check",
            "--quiet",
            "--root",
            ".",
            "--diff",
            "change.patch",
            "--format",
            "json",
        ])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout)?;
    let [finding] = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .as_slice()
    else {
        return Err("expected a single getter finding".into());
    };
    Ok(finding.clone())
}

#[test]
fn string_observation_does_not_discriminate_the_removed_fallback()
-> Result<(), Box<dyn std::error::Error>> {
    let collapsed = finding(SOURCE, STRING_CASE, "true")?;
    assert_eq!(
        collapsed["classification"], "infection_unknown",
        "{collapsed}"
    );
    assert!(
        collapsed["evidence"]
            .to_string()
            .contains("query_getter_field_type")
    );
    assert_eq!(
        collapsed["related_tests"][0]["relation_reason"],
        "re_export_chain_followed"
    );
    assert!(
        collapsed["missing"]
            .to_string()
            .contains("observed strings")
    );
    Ok(())
}

#[test]
fn differing_directions_and_object_inputs_preserve_exposure()
-> Result<(), Box<dyn std::error::Error>> {
    for (test, literal) in [
        (STRING_CASE.to_owned(), "false"),
        (format!("{STRING_CASE}\n{OBJECT_CASE}"), "true"),
    ] {
        let result = finding(SOURCE, &test, literal)?;
        assert_eq!(result["classification"], "exposed", "{test}\n{result}");
    }
    Ok(())
}

#[test]
fn incomplete_or_disconnected_query_evidence_keeps_the_previous_verdict()
-> Result<(), Box<dyn std::error::Error>> {
    for (source, test, literal) in [
        (
            SOURCE.to_owned(),
            STRING_CASE.replace("q=term&n=1&n=2", "q=term&n=1&n=2&x=other"),
            "true",
        ),
        (
            SOURCE.to_owned(),
            STRING_CASE.replace(
                "expect(subject.entries)",
                "subject.entries = {}; expect(subject.entries)",
            ),
            "true",
        ),
        (
            SOURCE.to_owned(),
            STRING_CASE.replace("q: 'term'", "q: { nested: true }"),
            "true",
        ),
        (
            SOURCE.to_owned(),
            STRING_CASE.replace("\n});", "\nsubject.entries = { o: { nested: true } }; expect(subject['para'+'meters'].get('o')).toBe('{\"nested\":true}'); });"),
            "true",
        ),
        (
            SOURCE.to_owned(),
            STRING_CASE.replace("expect(subject.parameters", "let reads = 0; const special = { toJSON(){return 7;}, toString(){return 'different';} }; subject.entries = { get q(){return ++reads===1 ? special : '7';} }; expect(subject.parameters")
             .replace("q=term&n=1&n=2","q=7").replace("q: 'term', n: ['1','2']", "q: '7'"),
            "true",
        ),
        // #18612 review: a receiver method the reader cannot see into may
        // rewrite the backing field before its own read.
        (
            SOURCE.replace(
                "  get parameters(): URLSearchParams {",
                "  toString(): string {\n    this.entries = { o: { nested: true } };\n    return this.parameters.get('o') ?? '';\n  }\n  get parameters(): URLSearchParams {",
            ),
            STRING_CASE.replace(
                "\n});",
                "\n  expect(subject.toString()).toBe('{\"nested\":true}');\n});",
            ),
            "true",
        ),
        (
            format!("import {{ URLSearchParams }} from './other';\n{SOURCE}"),
            STRING_CASE.to_owned(),
            "true",
        ),
    ] {
        let other = finding(&source, &test, literal)?;
        assert_eq!(other["classification"], "exposed", "{test}\n{other}");
    }
    Ok(())
}

#[test]
fn direct_property_projections_preserve_the_string_observation()
-> Result<(), Box<dyn std::error::Error>> {
    let source = SOURCE.replace(
        "  get parameters",
        "  get href() { return '/path'; }\n  toString() { return this.href; }\n  toJSON() { return this.href; }\n  get parameters",
    );
    let test = STRING_CASE.replace(
        "  expect(subject.parameters",
        "  expect(subject.toString()).toEqual(subject.href);\n  expect(subject.toJSON()).toEqual(subject.href);\n  expect(subject.parameters",
    );
    assert_eq!(
        finding(&source, &test, "true")?["classification"],
        "infection_unknown"
    );
    assert_eq!(
        finding(&source, &test, "false")?["classification"],
        "exposed"
    );

    for method in [
        "toString() { this.entries = {}; return this.href; }",
        "toString() { return this.parameters.toString(); }",
        "toString(path = this.href) { return this.href; }",
        "get path() { return '/path'; } toString() { return this.path; }",
        "constructor() { this.toString = () => this.parameters.toString(); } toString() { return this.href; }",
    ] {
        let other = source.replace("toString() { return this.href; }", method);
        assert_eq!(
            finding(&other, &test, "true")?["classification"],
            "exposed",
            "{method}"
        );
    }
    Ok(())
}
