//! RIPR-SPEC-0219 inputs reach the semantic evidence inventory through this
//! loader. Keep physical records unambiguous before projecting any role (#6493).
use super::*;
use crate::tests::{copy_dir_recursive, temp_dir, write};

const LIMIT: &str = "checkout-daily-limit-imported-const";
const TAX: &str = "checkout-tax-self-computed-expected";

/// Opposite runtime labels and historical product verdicts on one subject.
/// Copy the physical records directly, without going through the loader.
fn two_cases() -> Result<PathBuf, String> {
    let source = crate::dogfood::repo_rooted_fixture_path(CORPUS_DIR);
    let dir = temp_dir("verdict-records").join("rust-verdict-corpus");
    copy_dir_recursive(
        &source.join("subjects/authored-checkout"),
        &dir.join("subjects/authored-checkout"),
    )?;
    let copy = |file: &str| -> Result<(), String> {
        write(&dir.join(file), &read(&source.join(file))?);
        Ok(())
    };
    copy("corpus.json")?;
    copy("subjects/authored-checkout.json")?;
    for id in [TAX, LIMIT] {
        copy(&format!("cases/{id}.json"))?;
        copy(&format!("cases/{id}.diff"))?;
        copy(&format!("expected/rows/{id}.json"))?;
    }
    Ok(dir)
}

#[test]
fn typed_records_bind_the_diff_and_keep_observations_out_of_truth() -> Result<(), String> {
    let dir = two_cases()?;
    let corpus = validated_corpus_without_coverage(&dir)?;
    let [limit, tax] = corpus.cases.as_slice() else {
        return Err("expected both independent cases".into());
    };
    assert_eq!(limit.case_id, LIMIT);
    assert_eq!(tax.case_id, TAX);
    assert_eq!(limit.truth.state, TruthState::Discriminated);
    assert_eq!(tax.truth.state, TruthState::NotDiscriminated);
    assert_eq!(
        limit.labeling_observation.full_checkout_verdict,
        Verdict::Gap
    );
    assert_eq!(
        tax.labeling_observation.full_checkout_verdict,
        Verdict::Credited
    );
    let mut diff = fs::read(dir.join(&limit.diff)).map_err(|e| e.to_string())?;
    let subject = case_subject(limit, &diff)?;
    assert_eq!(subject.language, "rust");
    // SHA-256 of the committed diff and of the same bytes plus one LF.
    assert_eq!(
        subject.diff_sha256,
        "65063cca47e467cc7a888990c21ce70136c64db994b632bf08623fc82bb94608"
    );
    diff.push(b'\n');
    assert_eq!(
        case_subject(limit, &diff)?.diff_sha256,
        "3cf1816f398ecc4350d0af551c11ed375c87399b89938522a6a6b62ffb88c8d6"
    );

    let path = dir.join(format!("cases/{LIMIT}.json"));
    let mut case: Value = serde_json::from_str(&read(&path)?).map_err(|e| e.to_string())?;
    case["labeling_observation"]["full_checkout_verdict"] = Value::from("silent");
    write(&path, &case.to_string());
    let reloaded = validated_corpus_without_coverage(&dir)?;
    let changed = reloaded.cases.first().ok_or("lost the edited case")?;
    assert_eq!(changed.case_id, LIMIT);
    assert_eq!(
        changed.labeling_observation.full_checkout_verdict,
        Verdict::Silent
    );
    assert_eq!(changed.truth.state, TruthState::Discriminated);
    let same_diff = fs::read(dir.join(&changed.diff)).map_err(|e| e.to_string())?;
    assert_eq!(case_subject(changed, &same_diff)?, subject);
    case["truth"] = case["labeling_observation"].clone();
    write(&path, &case.to_string());
    let error = load_corpus(&dir)
        .err()
        .ok_or("product output became truth")?;
    assert!(
        error.contains(&normalize_path(&path)) && error.contains("unknown field"),
        "{error}"
    );
    Ok(())
}

#[test]
fn typed_records_reject_shadowed_keys_before_a_map_can_erase_them() -> Result<(), String> {
    let dir = two_cases()?;
    validated_corpus_without_coverage(&dir)?;
    // An ordinary JSON map would silently recover the original valid record.
    let path = format!("cases/{LIMIT}.json");
    for (file, key, alias) in [
        ("corpus.json", "kind", "kind"),
        ("subjects/authored-checkout.json", "sha256", "sha256"),
        (path.as_str(), "case_id", "case_id"),
        (path.as_str(), "state", r"\u0073tate"),
        (path.as_str(), "outcome", "outcome"),
    ] {
        let path = dir.join(file);
        let original = read(&path)?;
        let needle = format!(r#""{key}":"#);
        let first = if key == "state" {
            "not_discriminated"
        } else {
            "shadowed"
        };
        let hidden = format!(r#""{alias}": "{first}", {needle}"#);
        let changed = original.replacen(&needle, &hidden, 1);
        assert_ne!(original, changed, "fixture lacks {file} {key}");
        write(&path, &changed);
        let error = load_corpus(&dir)
            .err()
            .ok_or_else(|| format!("accepted duplicate {file} {key}"))?;
        assert!(error.contains(&normalize_path(&path)), "{error}");
        assert!(
            error.contains(&format!("duplicate object key `{key}` at line ")),
            "{error}"
        );
        assert!(
            error.contains("column ") && error.contains("cargo xtask verdict-corpus validate"),
            "{error}"
        );
        write(&path, &original);
    }
    Ok(())
}

#[test]
fn typed_records_name_the_file_for_invalid_kinds_and_truth() -> Result<(), String> {
    let dir = two_cases()?;
    load_corpus(&dir)?;
    let case = format!("cases/{LIMIT}.json");
    for (file, key, replacement, reason) in [
        (
            "corpus.json",
            "kind",
            Some(Value::from("ripr_verdict_corpus_report")),
            "kind",
        ),
        (
            "corpus.json",
            "schema_version",
            Some(Value::from("ripr_verdict_corpus.v2")),
            "schema_version",
        ),
        (case.as_str(), "truth", None, "missing field `truth`"),
        (
            case.as_str(),
            "cases_total",
            Some(Value::from(2)),
            "unknown field `cases_total`",
        ),
    ] {
        let path = dir.join(file);
        let original = read(&path)?;
        let mut row: Value = serde_json::from_str(&original).map_err(|e| e.to_string())?;
        if let Some(value) = replacement {
            row[key] = value;
        } else {
            row.as_object_mut()
                .ok_or("expected a record")?
                .remove(key)
                .ok_or("missing control")?;
        }
        write(&path, &row.to_string());
        let error = load_corpus(&dir)
            .err()
            .ok_or_else(|| format!("accepted invalid {file} {key}"))?;
        assert!(
            error.contains(&normalize_path(&path)) && error.contains(reason),
            "{error}"
        );
        write(&path, &original);
    }
    Ok(())
}

#[test]
fn typed_records_keep_expected_rows_out_of_authored_inputs() -> Result<(), String> {
    let dir = two_cases()?;
    assert_eq!(expected_report(&dir)?.rows.len(), 2);
    let path = dir.join(format!("expected/rows/{LIMIT}.json"));
    let raw = read(&path)?;
    let duplicate = raw.replacen(
        r#""truth":"#,
        r#""truth": "not_discriminated", "truth":"#,
        1,
    );
    assert_ne!(raw, duplicate);
    write(&path, &duplicate);
    // Independent labels load even when a comparison row is invalid.
    validated_corpus_without_coverage(&dir)?;
    let error = expected_report(&dir)
        .err()
        .ok_or("ambiguous expected row accepted")?;
    assert!(
        error.contains(&normalize_path(&path)) && error.contains("duplicate object key `truth`"),
        "{error}"
    );
    Ok(())
}

#[test]
fn typed_records_keep_the_retained_source_pin_byte_exact() -> Result<(), String> {
    let dir = two_cases()?;
    validated_corpus_without_coverage(&dir)?;
    let path = dir.join("subjects/authored-checkout/src/limits.rs.txt");
    let mut bytes = fs::read(&path).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    fs::write(&path, bytes).map_err(|e| e.to_string())?;
    let error = validated_corpus_without_coverage(&dir)
        .err()
        .ok_or("a retained source byte escaped its pin")?;
    assert!(
        error.contains("authored subject `authored-checkout` file `src/limits.rs` does not match its pinned sha256"),
        "{error}"
    );
    Ok(())
}
