use super::*;

#[test]
fn review_root_spelling_preserves_platform_identity() -> Result<(), String> {
    for (input, windows, expected) in [
        (r"\\?\C:\path\to\repo", true, "C:/path/to/repo"),
        (r"C:\path\to\repo", true, "C:/path/to/repo"),
        (r"\\?\UNC\server\share\repo", true, "//server/share/repo"),
        (r"\\server\share\repo", true, "//server/share/repo"),
        (r"/tmp/a\b", false, r"/tmp/a\b"),
        ("/tmp/a/b", false, "/tmp/a/b"),
    ] {
        let actual = review_root_spelling(input, windows);
        if actual != expected {
            return Err(format!(
                "root spelling {input:?}: expected {expected:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn canonical_root_identity_preserves_existing_root_equivalence() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let canonical = root.canonicalize().map_err(|error| error.to_string())?;
    let expected = canonical_root_identity(&root);
    for alias in [&canonical, &root.join(".")] {
        if canonical_root_identity(alias) != expected {
            return Err(format!(
                "existing alias {} changed root identity",
                alias.display()
            ));
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn canonical_root_identity_keeps_distinct_posix_backslash_roots() -> Result<(), String> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let parent = std::env::temp_dir().join(format!("review-root-{}-{unique}", std::process::id()));
    let literal = parent.join(r"a\b");
    let nested = parent.join("a").join("b");
    let result = (|| {
        std::fs::create_dir_all(&literal).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
        if canonical_root_identity(&literal) == canonical_root_identity(&nested) {
            return Err("distinct POSIX roots collapsed into one review identity".to_string());
        }
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&parent).map_err(|error| error.to_string());
    result.and(cleanup)
}

fn finding() -> Value {
    serde_json::json!({
        "id": "finding-1",
        "probe": {"file": "Cargo.toml", "line": 1},
        "severity": "warning",
        "classification": "exposed",
        "suggested_next_action": "Inspect the finding.",
        "related_tests": []
    })
}

#[test]
fn canonical_projection_rejects_unprojectable_findings() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    for (name, mutation) in [
        ("probe", serde_json::json!(null)),
        ("id", serde_json::json!(null)),
        ("severity", serde_json::json!(null)),
        ("classification", serde_json::json!(null)),
        ("related_tests", serde_json::json!("not-an-array")),
    ] {
        let mut value = finding();
        value[name] = mutation;
        if canonical_projection(&[value], &root).is_ok() {
            return Err(format!("{name} mutation was accepted"));
        }
    }
    Ok(())
}

#[test]
fn canonical_index_rejects_duplicate_ids_and_projects_deterministically() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let entries = canonical_projection_all(&[finding()], &root)?;
    let encoded = serde_json::to_vec(&entries).map_err(|error| error.to_string())?;
    let index = CanonicalFindingIndexV1 {
        schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
        total_finding_count: 1,
        index_sha256: format!("sha256:{:x}", Sha256::digest(&encoded)),
        entries: entries.clone(),
    };
    if canonical_projection_from_index(&index)? != entries {
        return Err("canonical index projection changed its ordering".to_string());
    }
    let mut duplicate = index;
    duplicate.total_finding_count = 2;
    duplicate.entries.push(entries[0].clone());
    let encoded = serde_json::to_vec(&duplicate.entries).map_err(|error| error.to_string())?;
    duplicate.index_sha256 = format!("sha256:{:x}", Sha256::digest(&encoded));
    if canonical_projection_from_index(&duplicate).is_ok() {
        return Err("duplicate canonical finding ID was accepted".to_string());
    }
    Ok(())
}

#[test]
fn canonical_index_rejects_bad_schema_count_digest_and_size() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let entries = canonical_projection_all(&[finding()], &root)?;
    let encoded = serde_json::to_vec(&entries).map_err(|error| error.to_string())?;
    let valid = CanonicalFindingIndexV1 {
        schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
        total_finding_count: 1,
        index_sha256: format!("sha256:{:x}", Sha256::digest(&encoded)),
        entries: entries.clone(),
    };
    let mut bad_schema = valid.clone();
    bad_schema.schema_version = "unknown".to_string();
    if canonical_projection_from_index(&bad_schema).is_ok() {
        return Err("unsupported index schema was accepted".to_string());
    }
    let mut bad_count = valid.clone();
    bad_count.total_finding_count = 2;
    if canonical_projection_from_index(&bad_count).is_ok() {
        return Err("contradictory index count was accepted".to_string());
    }
    let mut bad_digest = valid.clone();
    bad_digest.index_sha256 = "sha256:wrong".to_string();
    if canonical_projection_from_index(&bad_digest).is_ok() {
        return Err("wrong index digest was accepted".to_string());
    }
    let too_many = vec![entries[0].clone(); REVIEW_INDEX_MAX_ENTRIES + 1];
    let too_many_index = CanonicalFindingIndexV1 {
        schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
        total_finding_count: too_many.len() as u64,
        index_sha256: String::new(),
        entries: too_many,
    };
    if canonical_projection_from_index(&too_many_index).is_ok() {
        return Err("oversized index entry count was accepted".to_string());
    }
    let oversized = ReviewFindingProjectionV1 {
        summary: "x".repeat(REVIEW_INDEX_MAX_BYTES),
        ..entries[0].clone()
    };
    let oversized_bytes =
        serde_json::to_vec(std::slice::from_ref(&oversized)).map_err(|error| error.to_string())?;
    let oversized_index = CanonicalFindingIndexV1 {
        schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
        total_finding_count: 1,
        index_sha256: format!("sha256:{:x}", Sha256::digest(&oversized_bytes)),
        entries: vec![oversized],
    };
    if canonical_projection_from_index(&oversized_index).is_ok() {
        return Err("oversized index was accepted".to_string());
    }
    Ok(())
}

#[test]
fn canonical_projection_rejects_malformed_related_tests_and_paths() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut related = finding();
    related["related_tests"] = serde_json::json!([{"name": "test", "file": "Cargo.toml"}]);
    if canonical_projection(&[related], &root).is_ok() {
        return Err("related test missing line was accepted".to_string());
    }
    let mut escaping = finding();
    escaping["probe"]["file"] = serde_json::json!("../outside");
    if canonical_projection(&[escaping], &root).is_ok() {
        return Err("path escaping the root was accepted".to_string());
    }
    Ok(())
}

#[test]
fn projection_preserves_related_tests_and_summary_fallbacks() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut related = finding();
    related["suggested_next_action"] = Value::Null;
    related["recommended_next_step"] = serde_json::json!("Use the recommended step.");
    related["related_tests"] = serde_json::json!([{
        "name": "covers_finding",
        "file": "Cargo.toml",
        "line": 7
    }]);
    let projected = canonical_projection(&[related], &root)?;
    let first = projected
        .first()
        .ok_or_else(|| "expected one projected finding".to_string())?;
    if first.summary != "Use the recommended step." {
        return Err("recommended summary fallback was not preserved".to_string());
    }
    let test = first
        .related_test
        .as_ref()
        .ok_or_else(|| "related test projection was dropped".to_string())?;
    if test.name != "covers_finding" || test.file != "Cargo.toml" || test.line != 7 {
        return Err("related test projection changed".to_string());
    }

    let mut blank = finding();
    blank["suggested_next_action"] = serde_json::json!("  ");
    blank["recommended_next_step"] = serde_json::json!("\n");
    let blank_projection = canonical_projection(&[blank], &root)?;
    let blank_first = blank_projection
        .first()
        .ok_or_else(|| "expected blank-summary projection".to_string())?;
    if blank_first.summary != "Inspect the producer-owned review finding." {
        return Err("blank summary fallback was not used".to_string());
    }
    Ok(())
}

#[test]
fn projection_order_covers_priority_buckets_and_cached_paths() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let severities = ["critical", "error", "warning", "note", "unknown"];
    let classes = ["exposed", "weakly_exposed", "weakly_gripped", "other"];
    let findings = severities
        .iter()
        .enumerate()
        .map(|(index, severity)| {
            let mut value = finding();
            value["id"] = serde_json::json!(format!("finding-{index}"));
            value["severity"] = serde_json::json!(severity);
            value["classification"] = serde_json::json!(classes[index % classes.len()]);
            value["probe"]["line"] = serde_json::json!(index + 1);
            value
        })
        .collect::<Vec<_>>();
    let projected = canonical_projection_all(&findings, &root)?;
    let first = projected
        .first()
        .ok_or_else(|| "expected priority projections".to_string())?;
    if projected.len() != findings.len() || first.severity != "critical" {
        return Err("priority ordering was not applied".to_string());
    }
    Ok(())
}

#[test]
fn canonical_projection_rejects_each_malformed_finding_field() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let base = finding();
    let cases = [
        ("probe", serde_json::json!(null)),
        ("probe", serde_json::json!({"file": "Cargo.toml"})),
        (
            "probe",
            serde_json::json!({"file": "Cargo.toml", "line": "one"}),
        ),
        ("id", serde_json::json!(7)),
        ("severity", serde_json::json!(7)),
        ("classification", serde_json::json!(7)),
        ("related_tests", serde_json::json!("not-an-array")),
    ];
    for (field, value) in cases {
        let mut mutation = base.clone();
        mutation[field] = value;
        if canonical_projection_all(&[mutation], &root).is_ok() {
            return Err(format!("malformed {field} was accepted"));
        }
    }

    let mut malformed_related = base.clone();
    malformed_related["related_tests"] = serde_json::json!([{"name": "test"}]);
    if canonical_projection_all(&[malformed_related], &root).is_ok() {
        return Err("malformed related test was accepted".to_string());
    }

    let mut escaping = base;
    escaping["probe"]["file"] = serde_json::json!("../outside");
    if canonical_projection_all(&[escaping], &root).is_ok() {
        return Err("finding outside the repository was accepted".to_string());
    }
    Ok(())
}
