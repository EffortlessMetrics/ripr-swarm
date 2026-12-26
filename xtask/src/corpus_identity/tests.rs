use super::*;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    controls: BTreeSet<String>,
    ordered: Vec<String>,
}

#[test]
fn object_keys_reject_before_projection_at_every_depth() -> Result<(), String> {
    for text in [
        r#"{"id":1, "id":2}"#,
        r#"{"cases":[{"id":1, "\u0069d":2}]}"#,
        r#"{"a":{"id":"first","id":null}}"#,
    ] {
        let error = parse_json_without_duplicate_keys(text)
            .err()
            .ok_or("duplicate owner was silently replaced")?
            .to_string();
        if !error.contains("duplicate object key `id`") {
            return Err(format!("wrong duplicate-key error: {error}"));
        }
    }
    if parse_json_without_duplicate_keys("[] {}").is_ok() {
        return Err("trailing document accepted".into());
    }
    let input = r#"{"a":[null,true,-5,8.5,{"id":"x"}],"b":{"id":"y"}}"#;
    let parsed = parse_json_without_duplicate_keys(input).map_err(|e| e.to_string())?;
    if parsed != json!({"a":[null,true,-5,8.5,{"id":"x"}],"b":{"id":"y"}}) {
        return Err("strict parsing changed an independent nested value".into());
    }
    Ok(())
}

#[test]
fn strict_toml_preserves_required_and_unknown_field_errors() -> Result<(), String> {
    let valid = "name='pair'\ncontrols=['a','b']\nordered=['first','second']\n";
    let path = Path::new("example.toml");
    let case: Case = parse_toml(valid, path)?;
    if case.name != "pair" || case.controls.len() != 2 {
        return Err("fixture was not parsed".into());
    }
    for (text, expected) in [
        (format!("{valid}total=2\n"), "unknown field"),
        (valid.replace("name='pair'\n", ""), "missing field"),
        (format!("{valid}name='different'\n"), "duplicate key"),
    ] {
        let error = parse_toml::<Case>(&text, path)
            .err()
            .ok_or("invalid TOML accepted")?;
        if !error.contains(expected) || !error.contains("example.toml") {
            return Err(format!("incorrect TOML diagnostic: {error}"));
        }
    }
    Ok(())
}

#[test]
fn semantic_and_concrete_identity_obey_different_equivalence_rules() -> Result<(), String> {
    let normalized = |root: &Path, case_ids: &[&str], order: &[&str]| -> Result<_, String> {
        let mut rows = BTreeMap::new();
        for id in case_ids {
            let location = root.join("cases").join(id);
            let path = location.strip_prefix(root).map_err(|e| e.to_string())?;
            rows.insert(
                normalize_path(path),
                Case {
                    name: (*id).into(),
                    controls: case_ids.iter().copied().map(String::from).collect(),
                    ordered: order.iter().copied().map(String::from).collect(),
                },
            );
        }
        Ok(rows)
    };
    let left = normalized(Path::new("build/one"), &["a", "b"], &["call", "observe"])?;
    let right = normalized(Path::new("other/two"), &["b", "a"], &["call", "observe"])?;
    let reversed = normalized(Path::new("build/one"), &["a", "b"], &["observe", "call"])?;
    let digest = |v: &BTreeMap<String, Case>| semantic_sha256(v).map_err(|e| e.to_string());
    if digest(&left)? != digest(&right)? || digest(&left)? == digest(&reversed)? {
        return Err("semantic identity lost stable IDs or ordered stages".into());
    }
    let pretty = serde_json::to_vec_pretty(&left).map_err(|e| e.to_string())?;
    let compact = serde_json::to_vec(&left).map_err(|e| e.to_string())?;
    let decoded: BTreeMap<String, Case> =
        serde_json::from_slice(&pretty).map_err(|e| e.to_string())?;
    if digest(&decoded)? != digest(&left)?
        || sha256_bytes(&pretty) == sha256_bytes(&compact)
        || sha256_bytes(b"a") == sha256_bytes(b"b")
        || sha256_hex(b"abc") != "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        || sha256_bytes(&compact) != digest(&left)?
    {
        return Err("misbound concrete bytes or semantic payload".into());
    }
    Ok(())
}

#[test]
fn diagnostics_are_unique_and_independent_of_input_order() -> Result<(), String> {
    let mut errors = vec!["b".to_owned(), "a".to_owned(), "b".to_owned()];
    order_diagnostics(&mut errors);
    if errors != ["a", "b"] {
        return Err("diagnostics lost their stable ordering".into());
    }
    Ok(())
}

#[test]
fn judged_panels_share_the_strict_reader() -> Result<(), String> {
    for reader in [
        crate::python_judged_panel::parse_json_without_duplicate_keys,
        crate::rust_judged_panel::parse_json_without_duplicate_keys,
    ] {
        let input = r#"{"rows":[{"case":1,"case":2}]}"#;
        let error = reader(input)
            .err()
            .ok_or("panel accepted a duplicate row key")?;
        if error.to_string() != "duplicate object key `case` at line 1 column 28" {
            return Err(format!("unexpected diagnostic location: {error}"));
        }
    }
    Ok(())
}

#[test]
fn panel_sources_keep_one_parser_and_digest_owner() -> Result<(), String> {
    let consumers = [
        include_str!("../rust_judged_panel.rs"),
        include_str!("../python_judged_panel.rs"),
        include_str!("../python_judged_panel_replay.rs"),
        include_str!("../rust_judged_panel/calibration.rs"),
        include_str!("../rust_judged_panel/packet.rs"),
        include_str!("../rust_judged_panel/host_run.rs"),
        include_str!("../rust_judged_panel/release_judgments.rs"),
        include_str!("../rust_judged_panel/rust_analysis_feedback.rs"),
    ];
    for consumer in consumers {
        for copy in [
            "struct StrictJson",
            "fn parse_json_without_duplicate_keys(",
            "fn sha256_hex(",
            "fn sha256_bytes(",
            "fn selection_digest(",
            "fn digest_pref(",
        ] {
            if consumer.contains(copy) {
                return Err(format!("a panel has its own {copy} implementation again"));
            }
        }
    }
    Ok(())
}
