//! Cargo, rather than manifest spelling, owns dependency feature resolution.

use std::collections::{BTreeMap, BTreeSet};

/// Hang guard for one offline inventory, not a speed claim. It sits below the
/// ten-minute nextest limit of the local profile, so a stalled Cargo call is
/// reported here with its case instead of as a bare test timeout.
#[cfg(target_os = "linux")]
const INVENTORY_HANG_GUARD: std::time::Duration = std::time::Duration::from_secs(300);

type FeatureVariants = BTreeMap<String, BTreeSet<String>>;

fn feature_variants(rows: &str) -> Result<FeatureVariants, String> {
    let mut variants = FeatureVariants::new();
    for row in rows.lines() {
        let row = row.strip_suffix(" (*)").unwrap_or(row);
        // A repository path in Cargo's package display can itself contain '|'.
        let (package, features) = row
            .rsplit_once('|')
            .ok_or_else(|| format!("Cargo feature row has no separator: {row}"))?;
        if package.is_empty() {
            return Err("Cargo feature row has no package identity".to_owned());
        }
        variants
            .entry(package.to_owned())
            .or_default()
            .insert(features.to_owned());
    }
    Ok(variants)
}

#[cfg(target_os = "linux")]
fn cargo_features(root: &std::path::Path, package: &str) -> Result<FeatureVariants, String> {
    cargo_features_with(root, package, "normal,build", &[])
}

#[cfg(target_os = "linux")]
fn cargo_features_with(
    root: &std::path::Path,
    package: &str,
    edges: &str,
    selection: &[&str],
) -> Result<FeatureVariants, String> {
    let mut args = [
        "--color",
        "never",
        "tree",
        "--locked",
        "--offline",
        "--package",
        package,
        "--edges",
        edges,
        "--prefix",
        "none",
        "--format",
        "{p}|{f}",
    ]
    .map(str::to_owned)
    .to_vec();
    args.extend(selection.iter().copied().map(str::to_owned));
    let measured = crate::run::capture_output_measured(
        env!("CARGO"),
        &args,
        Some(root),
        // CI forces color; the explicit machine-output option must override it.
        &[("CARGO_TERM_COLOR", "always")],
        INVENTORY_HANG_GUARD,
        "offline dependency feature inventory",
    )?;
    let output = measured.output;
    if output.timed_out || !output.status.is_some_and(|status| status.success()) {
        return Err(format!(
            "Cargo feature inventory for {package} (edges {edges}, selection {selection:?}) failed after {:.1?}: timed_out={} (hang guard {INVENTORY_HANG_GUARD:?}), status={:?}, stdout_bytes={}, stderr={}",
            output.duration,
            output.timed_out,
            output.status,
            output.stdout.len(),
            output.stderr
        ));
    }
    let variants = feature_variants(&output.stdout)?;
    if !variants.keys().any(|name| name.starts_with("ripr v")) || variants.len() < 2 {
        return Err(format!(
            "Cargo feature inventory for {package} did not contain the product dependency graph"
        ));
    }
    Ok(variants)
}

#[test]
#[cfg(target_os = "linux")]
fn linux_cli_and_xtask_share_product_dependency_features() -> Result<(), String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask manifest has no workspace parent")?;
    let product = cargo_features(root, "ripr")?;
    let tool = cargo_features(root, "xtask")?;
    let differences: Vec<_> = product
        .iter()
        .filter(|(package, features)| tool.get(*package) != Some(*features))
        .map(|(package, features)| (package, features, tool.get(package)))
        .collect();
    assert!(
        differences.is_empty(),
        "ordinary CLI -> xtask changes product dependency feature variants and can rebuild ripr: {differences:#?}"
    );
    Ok(())
}

#[test]
fn inventory_preserves_versions_and_multiple_feature_variants() -> Result<(), String> {
    let variants = feature_variants(
        "flags v1|\nflags v1|std\nflags v1|std (*)\nflags v2|serde,std\nripr v1 (path|with-pipe)|default\n",
    )?;
    assert_eq!(variants.len(), 3);
    assert_eq!(
        variants.get("flags v1"),
        Some(&BTreeSet::from([String::new(), "std".to_owned()]))
    );
    assert_eq!(
        variants.get("flags v2"),
        Some(&BTreeSet::from(["serde,std".to_owned()]))
    );
    assert!(variants.contains_key("ripr v1 (path|with-pipe)"));
    assert_eq!(
        feature_variants("malformed").unwrap_err(),
        "Cargo feature row has no separator: malformed"
    );
    assert_eq!(
        feature_variants("|std").unwrap_err(),
        "Cargo feature row has no package identity"
    );
    Ok(())
}

fn check_contract_features(inventory: &FeatureVariants, expected: &[&str]) -> Result<(), String> {
    let packages: Vec<_> = inventory
        .iter()
        .filter(|(package, _)| package.split_whitespace().next() == Some("ripr-contract"))
        .collect();
    let [(package, variants)] = packages.as_slice() else {
        return Err(format!(
            "expected one ripr-contract package identity, got {packages:?}"
        ));
    };
    if variants.len() != 1 {
        return Err(format!(
            "expected one ripr-contract feature variant, got {variants:?}"
        ));
    }
    let expected: BTreeSet<_> = expected.iter().copied().collect();
    for features in *variants {
        let fields: Vec<_> = if features.is_empty() {
            Vec::new()
        } else {
            features.split(',').collect()
        };
        let actual: BTreeSet<_> = fields.iter().copied().collect();
        if actual.len() != fields.len() || actual.contains("") {
            return Err(format!("malformed ripr-contract features: {features:?}"));
        }
        if actual != expected {
            return Err(format!(
                "{package}: contract features {actual:?}, expected {expected:?}"
            ));
        }
    }
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn linux_facade_features_keep_language_boundaries() -> Result<(), String> {
    // #13705: Cargo resolves the real normal and dev feature boundaries. This
    // graph observation does not establish test-unit or executable equivalence.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask manifest has no workspace parent")?;
    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            "default",
            &[],
            &["default", "lang-python", "lang-rust", "lang-typescript"],
        ),
        ("no-default", &["--no-default-features"], &[]),
        (
            "rust-only",
            &["--no-default-features", "--features", "lang-rust"],
            &["lang-rust"],
        ),
        (
            "python-only",
            &["--no-default-features", "--features", "lang-python"],
            &["lang-python"],
        ),
        (
            "typescript-only",
            &["--no-default-features", "--features", "lang-typescript"],
            &["lang-typescript"],
        ),
        (
            "perl-only",
            &["--no-default-features", "--features", "lang-perl"],
            &["lang-perl"],
        ),
        (
            "go-identity-only",
            &[
                "--no-default-features",
                "--features",
                "lang-rust,go-identity-preview",
            ],
            &["lang-rust", "go-identity-preview"],
        ),
        (
            "go-parser",
            &["--no-default-features", "--features", "lang-rust,lang-go"],
            &["lang-rust", "go-identity-preview"],
        ),
        (
            "all-features",
            &["--all-features"],
            &[
                "default",
                "go-identity-preview",
                "lang-perl",
                "lang-python",
                "lang-rust",
                "lang-typescript",
            ],
        ),
    ];
    for &(label, selection, features) in cases {
        for edges in ["normal,build", "normal,build,dev"] {
            let inventory = cargo_features_with(root, "ripr", edges, selection)
                .map_err(|error| format!("{label} ({edges}): {error}"))?;
            let expect_parser = matches!(label, "go-parser" | "all-features");
            for package in ["tree-sitter", "tree-sitter-go"] {
                let present = inventory
                    .keys()
                    .any(|key| key.split_whitespace().next() == Some(package));
                assert_eq!(present, expect_parser, "{label} ({edges}): {package}");
            }
            let mut expected = features.to_vec();
            if edges == "normal,build,dev" {
                expected.push("test-fixtures");
            }
            check_contract_features(&inventory, &expected)
                .map_err(|error| format!("{label} ({edges}): {error}"))?;
        }
    }
    Ok(())
}

#[test]
fn contract_feature_oracle_refuses_leakage_and_ambiguous_variants() -> Result<(), String> {
    let valid = feature_variants(
        "ripr-contract v1|lang-rust,test-fixtures\nripr-contract v1|lang-rust,test-fixtures (*)\n",
    )?;
    let expected = ["lang-rust", "test-fixtures"];
    check_contract_features(&valid, &expected)?;
    check_contract_features(&feature_variants("ripr-contract v1|\n")?, &[])?;
    for (label, rows) in [
        ("missing package", "other v1|lang-rust,test-fixtures\n"),
        (
            "wrong name",
            "ripr-contract-other v1|lang-rust,test-fixtures\n",
        ),
        ("missing language", "ripr-contract v1|test-fixtures\n"),
        ("missing fixtures", "ripr-contract v1|lang-rust\n"),
        (
            "default leakage",
            "ripr-contract v1|default,lang-python,lang-rust,lang-typescript,test-fixtures\n",
        ),
        (
            "extra language",
            "ripr-contract v1|lang-python,lang-rust,test-fixtures\n",
        ),
        (
            "duplicate feature",
            "ripr-contract v1|lang-rust,lang-rust,test-fixtures\n",
        ),
        (
            "empty feature",
            "ripr-contract v1|lang-rust,,test-fixtures\n",
        ),
        (
            "split variants",
            "ripr-contract v1|lang-rust\nripr-contract v1|test-fixtures\n",
        ),
        (
            "second package",
            "ripr-contract v1|lang-rust,test-fixtures\nripr-contract v2|lang-rust,test-fixtures\n",
        ),
    ] {
        let inventory = feature_variants(rows)?;
        let Err(error) = check_contract_features(&inventory, &expected) else {
            return Err(format!("contract feature oracle accepted {label}"));
        };
        assert!(!error.is_empty(), "{label}");
    }
    Ok(())
}

#[test]
fn default_contract_oracle_requires_the_named_marker() -> Result<(), String> {
    let expected = ["default", "lang-python", "lang-rust", "lang-typescript"];
    let row = "ripr-contract v1|default,lang-python,lang-rust,lang-typescript\n";
    let current = feature_variants(row)?;
    check_contract_features(&current, &expected)?;
    let missing = feature_variants("ripr-contract v1|lang-python,lang-rust,lang-typescript\n")?;
    let Err(error) = check_contract_features(&missing, &expected) else {
        return Err("contract feature oracle accepted the missing default marker".to_owned());
    };
    assert!(error.contains("default"), "{error}");
    Ok(())
}
