//! #14533. Exercise the policy executable and its rendered source inventory.
use super::Fixture;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn inventory(fixture: &Fixture) -> Result<Vec<Value>, String> {
    let report = std::fs::read_to_string(fixture.0.join("target/ripr/reports/workflows.md"))
        .map_err(|e| e.to_string())?;
    report
        .lines()
        .filter_map(|line| line.strip_prefix("- ").filter(|item| item.starts_with('{')))
        .map(serde_json::from_str)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn source<'a>(sources: &'a [Value], path: &str) -> Result<&'a Value, String> {
    let mut found = sources.iter().filter(|item| item["path"] == path);
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        _ => Err(format!("expected exactly one inventory record for {path}")),
    }
}

#[test]
fn upload_inventory_decodes_unused_composite_and_reusable_workflow_steps() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let action = ".github/actions/inventory-probe/dist/action.yaml";
    let action_path = fixture.0.join(action);
    std::fs::create_dir_all(fixture.0.join(".github/actions/inventory-probe/dist"))
        .map_err(|e| e.to_string())?;
    let text = r#"name: local sample
description: inventory probe
runs:
  using: composite
  steps:
    - {shell: bash, run: "echo uses: actions/upload-artifact@decoy"}
    - {"us\u0065s": "actions\u002fupload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9", with: {name: probe, path: sample.txt}}
"#;
    std::fs::write(&action_path, text).map_err(|e| e.to_string())?;
    let workflow = ".github/workflows/package-family-qualification.yml";
    let path = fixture.0.join(workflow);
    let original = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let job = r#"  inventory-probe:
    runs-on: ubuntu-latest
    strategy:
      matrix: {include: [{target: debug}, {target: release}]}
    steps:
      # uses: actions/upload-artifact@comment
      - name: 'uses: actions/upload-artifact@label'
        env: {'<<': 'literal', TEXT: 'uses: actions/upload-artifact@config'}
        run: |
          cat <<'EOF'
          uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9
          EOF
      - 'uses' : >-
          actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9
        with: {name: 'probe-${{ github.sha }}', path: sample.txt}
  inventory-probe-copy:
    runs-on: ubuntu-latest
    steps:
      - {uses: 'actions/upload-artifact-extra@decoy', with: {name: probe, path: sample.txt}}
      - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9
        with:
          "na\u006de": 'probe-${{ github.sha }}-copy'
          path: |
            reports/
            ${{ runner.temp }}\build\result.exe
  inventory-caller:
    uses: ./.github/workflows/rust-gates.yml
"#;
    let updated = format!("{original}\n{job}");
    std::fs::write(&path, &updated).map_err(|e| e.to_string())?;
    let out = fixture.run("check-workflows")?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let sources = inventory(&fixture)?;
    let composite = source(&sources, action)?;
    assert_eq!(
        composite["sha256"],
        "a963c23bad48ee9787ca97fb618faa1e3d90fe6a4e676cd2c781bdcd602120cd"
    );
    assert_eq!(
        composite["uploads"],
        json!([{
            "owner":"runs","step":1,"line":7,"column":21,
            "uses":"actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9",
            "with":{"name":"probe","path":"sample.txt"}
        }])
    );
    let reusable = source(&sources, workflow)?;
    assert_eq!(
        reusable["sha256"],
        format!("{:x}", Sha256::digest(&updated))
    );
    let references = reusable["references"]
        .as_array()
        .ok_or("missing references")?;
    assert!(references.contains(&json!("./.github/workflows/rust-gates.yml")));
    assert!(references.contains(&json!("actions/upload-artifact-extra@decoy")));
    let steps = reusable["uploads"]
        .as_array()
        .ok_or("missing workflow steps")?
        .iter()
        .filter(|row| {
            row["owner"]
                .as_str()
                .is_some_and(|s| s.starts_with("inventory-"))
        })
        .collect::<Vec<_>>();
    let [row, copy] = steps.as_slice() else {
        return Err(format!("expected two direct steps, got {steps:?}"));
    };
    assert_eq!(row["owner"], "inventory-probe");
    assert_eq!(copy["owner"], "inventory-probe-copy");
    let original_lines = original.lines().count();
    assert_eq!(row["line"], original_lines + 15);
    assert_eq!(row["column"], 11);
    assert_eq!(copy["line"], original_lines + 21);
    assert_eq!(copy["column"], 15);
    for step in [row, copy] {
        assert_eq!(step["step"], 1);
        assert_eq!(
            step["uses"],
            "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9"
        );
    }
    assert_eq!(
        row["with"],
        json!({"name":"probe-${{ github.sha }}","path":"sample.txt"})
    );
    assert_eq!(
        copy["with"],
        json!({"name":"probe-${{ github.sha }}-copy","path":"reports/\n${{ runner.temp }}\\build\\result.exe\n"})
    );
    Ok(())
}

#[test]
fn upload_inventory_preserves_bom_identity_and_block_scalar_endings() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let action = "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9";
    // An explicit key can span lines. Its value, on the next line, has a
    // different source location from the key and from the first byte.
    let prefix = format!(
        "\u{feff}runs:\n  using: composite\n  steps:\n    - ? \"u\\\n        ses\"\n      :\n        {action}\n      with:\n        path: "
    );
    let mut expected = Vec::new();
    for (index, (block, decoded)) in [
        ("|\n          report", "report"),
        (">+\n          first\n          second", "first second"),
        ("|\n          report\n", "report\n"),
        ("|-\n          report\n", "report"),
        ("|\n          report\n        # comment", "report\n"),
        ("|\n", ""),
        (">+\r\n", ""),
        ("|\n\n", ""),
        ("|+\n\n", "\n"),
        ("|2+\n          report\n          ", "report\n"),
        ("|+\n          report\n           ", "report\n "),
        ("|\n          %YAML 4.0\n", "%YAML 4.0\n"),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = format!(".github/actions/inventory-probe/final-{index}");
        std::fs::create_dir_all(fixture.0.join(&dir)).map_err(|e| e.to_string())?;
        let path = format!("{dir}/action.yml");
        let text = format!("{prefix}{block}");
        std::fs::write(fixture.0.join(&path), &text).map_err(|e| e.to_string())?;
        expected.push((path, text, decoded));
    }
    let out = fixture.run("check-workflows")?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let sources = inventory(&fixture)?;
    for (path, text, decoded) in expected {
        let item = source(&sources, &path)?;
        assert_eq!(item["sha256"], format!("{:x}", Sha256::digest(&text)));
        assert_eq!(
            item["uploads"],
            json!([{
                "owner":"runs", "step":0, "line":7, "column":9,
                "uses":action, "with":{"path":decoded}
            }]),
            "{path}"
        );
    }
    Ok(())
}

#[test]
fn upload_inventory_preflight_binds_nested_composite_definition() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let dir = fixture.0.join(".github/actions/inventory-probe/dist");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let action = dir.join("action.yml");
    let text = "name: probe\nruns:\n  using: composite\n  steps:\n    - {uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9}\n";
    std::fs::write(&action, text).map_err(|e| e.to_string())?;
    let preflight = fixture.run("preflight")?;
    assert!(
        preflight.status.success(),
        "{}",
        String::from_utf8_lossy(&preflight.stderr)
    );
    assert!(fixture.run("verify-preflight")?.status.success());
    std::fs::write(&action, format!("{text}# edited nested action\n"))
        .map_err(|e| e.to_string())?;
    let stale = fixture.run("verify-preflight")?;
    assert!(
        !stale.status.success(),
        "a nested source edit must stale the receipt"
    );
    assert!(String::from_utf8_lossy(&stale.stderr).contains("preflight receipt is stale"));
    Ok(())
}

#[test]
#[cfg(unix)]
fn upload_inventory_preserves_literal_backslashes_in_source_names() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let actions = fixture.0.join(".github/actions");
    let literal = actions.join(r"sample\leaf");
    let nested = actions.join("sample/leaf");
    std::fs::create_dir(&literal).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&nested).map_err(|e| e.to_string())?;
    let definition = "runs: {using: composite, steps: [{uses: './example'}]}\n";
    std::fs::write(literal.join("action.yaml"), definition).map_err(|e| e.to_string())?;

    let preflight = fixture.run("preflight")?;
    assert!(
        preflight.status.success(),
        "{}",
        String::from_utf8_lossy(&preflight.stderr)
    );
    assert!(fixture.run("verify-preflight")?.status.success());
    std::fs::rename(literal.join("action.yaml"), nested.join("action.yaml"))
        .map_err(|e| e.to_string())?;
    let stale = fixture.run("verify-preflight")?;
    assert!(
        !stale.status.success(),
        "moving a source to a different path must stale the receipt"
    );
    assert!(String::from_utf8_lossy(&stale.stderr).contains("preflight receipt is stale"));

    std::fs::write(literal.join("action.yaml"), definition).map_err(|e| e.to_string())?;
    let check = fixture.run("check-workflows")?;
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let sources = inventory(&fixture)?;
    let literal_name = r".github/actions/sample\leaf/action.yaml";
    source(&sources, ".github/actions/sample/leaf/action.yaml")?;
    source(&sources, literal_name)?;

    // The existing automation check must also use the right cached bytes.
    let token = repo_policy::review_thread_mutation_token();
    std::fs::write(
        literal.join("action.yaml"),
        format!("{definition}# {token}\n"),
    )
    .map_err(|e| e.to_string())?;
    let check = fixture.run("check-workflows")?;
    let error = String::from_utf8_lossy(&check.stderr);
    assert!(!check.status.success());
    assert!(
        error.contains(&format!("{literal_name}: repository-owned automation")),
        "{error}"
    );
    assert!(!error.contains("sample/leaf/action.yaml: repository-owned automation"));
    Ok(())
}

#[test]
fn upload_inventory_rejects_malformed_unbudgeted_source_before_filtering() -> Result<(), String> {
    let fixture = Fixture::new()?;
    // Exercise all documents together. A different path's failure (including
    // the expected missing budgets) must never satisfy a refusal assertion.
    let workflows = [
        ("", "empty YAML stream"),
        ("jobs: {}", "empty jobs mapping"),
        ("jobs: {'': {steps: [{run: x}]}}", "empty job key"),
        ("jobs: {j: {steps: []}}", "empty steps sequence"),
        ("jobs: {j: {uses: []}}", "expected a scalar"),
        (
            "jobs: {caller: {uses: ./.github/workflows/rust-gates.yml, with: []}}",
            "expected a mapping (job \"caller\")",
        ),
        (
            "jobs: {caller: {uses: other, with: {target: {}}}}",
            "expected a scalar (job \"caller\")",
        ),
        ("%YAML 4.0\n---\njobs: {}", "unsupported YAML directive"),
        (
            "%TAG !w! tag:example.com,2026:\n%TAG !w! tag:example.com,2026:\n---\njobs: {}",
            "unsupported YAML directive",
        ),
        (
            "jobs: {j: {steps: [], uses: x}}",
            "job requires exactly one",
        ),
        (
            "jobs: {j: {steps: [{name: x}]}}",
            "step requires exactly one",
        ),
        (
            "jobs: {j: {steps: [{uses: x, run: y}]}}",
            "step requires exactly one",
        ),
        (
            "jobs: {j: {steps: [{uses: x, Uses: y}]}}",
            "ambiguous field \"uses\"",
        ),
        (
            "jobs: {sample: {steps: wrong}}",
            "expected a steps sequence",
        ),
        ("jobs: {}\njobs: {}", "duplicate mapping key \"jobs\""),
        (
            "jobs: {}\n\"jo\\u0062s\": {}",
            "duplicate mapping key \"jobs\"",
        ),
        ("jobs: {j: {}, j: {}}", "duplicate mapping key \"j\""),
        (
            "jobs: {j: {steps: [{run: a, \"r\\u0075n\": b}]}}",
            "duplicate mapping key \"run\"",
        ),
        (
            "jobs: {j: {steps: [{with: {name: a, name: b}}]}}",
            r#"duplicate mapping key "name" in "with" at index 0 in "steps" in "j" in "jobs""#,
        ),
        ("env: {nested: &x value}", "unsupported YAML anchor"),
        ("env: {nested: *missing}", "anchor"),
        ("env: {nested: !custom value}", "unsupported YAML tag"),
        ("env: {nested: {<<: {a: b}}}", "unsupported merge key"),
        (
            r#"env: {'<<': a, "\u003c\u003c": b}"#,
            "duplicate mapping key \"<<\"",
        ),
        (
            r#"jobs: {j: {steps: [{uses: x, "us\u0065s": y}]}}"#,
            "duplicate mapping key \"uses\"",
        ),
        (
            r#"jobs: {j: {steps: [{uses: x, with: {retention-days: 1, "retention-\u0064ays": 2}}]}}"#,
            "duplicate mapping key \"retention-days\"",
        ),
        (
            "jobs: {j: {steps: [{uses: actions/upload-artifact@}]}}",
            "missing upload action revision",
        ),
        (
            "jobs: {j: {steps: [{uses: actions/upload-artifact}]}}",
            "missing upload action revision",
        ),
        ("env: {[a,b]: value}", "unsupported complex"),
        ("jobs: {}\n---\njobs: {}", "multiple YAML documents"),
        ("jobs: {}\0tail", "invalid YAML source character"),
        ("jobs: [unterminated", "while parsing a flow sequence"),
    ];
    let actions = [
        (
            "\u{feff}runs: {using: composite, steps: [{uses: actions/upload-artifact@v4}]}\n\"r\\u0075ns\": {using: composite, steps: [{uses: ./other}]}",
            "2:1: duplicate mapping key \"runs\"",
        ),
        (
            "\u{feff}\u{feff}runs: {}\nruns: {using: composite, steps: [{uses: ./other}]}",
            "unexpected byte order mark",
        ),
        (
            "runs: {using: composite, steps: [{uses\n   : actions/upload-artifact@v4}]}",
            "multiline implicit YAML key",
        ),
        (
            "runs: {using: composite, steps: [{\"u\\\n  ses\": actions/upload-artifact@v4}]}",
            "multiline implicit YAML key",
        ),
        ("{}", "missing \"runs\""),
        ("runs: {using: node24}", "unsupported non-composite action"),
        (
            "runs: {using: composite, steps: {}}",
            "expected a steps sequence",
        ),
        (
            "runs: {using: composite, steps: [{run: x, run: y}]}",
            r#"duplicate mapping key "run" at index 0 in "steps" in "runs""#,
        ),
        (
            "runs: {using: composite, steps: [{run: '', shell: bash}]}",
            "empty run command (owner \"runs\", step 0)",
        ),
        (
            "runs: {using: composite, steps: [{uses: './example', with: []}]}",
            "expected a mapping (owner \"runs\", step 0)",
        ),
        (
            "runs: {using: composite, steps: [{uses: './example', with: {name: []}}]}",
            "expected a scalar (owner \"runs\", step 0)",
        ),
        (
            "runs: {using: composite, steps: [{uses: actions/upload-artifact@v4, with: []}]}",
            "expected a mapping (owner \"runs\", step 0)",
        ),
        (
            "runs: {using: composite, steps: [{uses: actions/upload-artifact@v4, with: {name: []}}]}",
            "expected a scalar (owner \"runs\", step 0)",
        ),
    ];
    let mut expected = Vec::new();
    for (index, (text, diagnostic)) in workflows.into_iter().enumerate() {
        // The existing owner includes every name ending in .yaml, even a dotfile.
        let dir = format!(".github/workflows/nested/target/{index}");
        std::fs::create_dir_all(fixture.0.join(&dir)).map_err(|e| e.to_string())?;
        let path = format!("{dir}/.yaml");
        std::fs::write(fixture.0.join(&path), text).map_err(|e| e.to_string())?;
        expected.push((path, text, diagnostic));
    }
    for (index, (text, diagnostic)) in actions.into_iter().enumerate() {
        let dir = format!(".github/actions/unreferenced/dist/{index}");
        std::fs::create_dir_all(fixture.0.join(&dir)).map_err(|e| e.to_string())?;
        let path = format!("{dir}/action.yml");
        std::fs::write(fixture.0.join(&path), text).map_err(|e| e.to_string())?;
        expected.push((path, text, diagnostic));
    }
    let out = fixture.run("check-workflows")?;
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    let sources = inventory(&fixture)?;
    for (path, text, diagnostic) in &expected {
        assert!(
            error
                .lines()
                .any(|line| line.starts_with(&format!("{path}:")) && line.contains(diagnostic)),
            "{path} {text:?}: expected {diagnostic} in {error}"
        );
        assert!(!sources.iter().any(|row| row["path"] == *path));
    }
    let report = std::fs::read_to_string(fixture.0.join("target/ripr/reports/workflows.md"))
        .map_err(|e| e.to_string())?;
    assert!(report.contains("Status: fail"));
    assert!(report.contains(&format!("refused {},", expected.len())));
    let path = ".github/workflows/nested/target/.yaml";
    std::fs::write(fixture.0.join(path), [0xff]).map_err(|e| e.to_string())?;
    let out = fixture.run("check-workflows")?;
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("failed to read .github/workflows/nested/target/.yaml as UTF-8")
    );
    Ok(())
}
