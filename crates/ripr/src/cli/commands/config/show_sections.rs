//! The `config show` rows for settings that change analysis results but are
//! not part of the always-printed core (#20509): the configured default
//! base, production-like targets, test-harness registrations, the per-language
//! tables, `[typescript]`, `[perl]`, `[profiles.bun_ub]` and `[[overrides]]`.
//!
//! Human output prints `analysis.base_ref` always, because an unexpected base
//! is the first thing a user looks for, and every other row only when the
//! file sets it. JSON always carries every key so a consumer needs no
//! presence checks.

use crate::config::RiprConfig;
use std::path::Path;

fn slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn list_or_none(values: &[String]) -> String {
    if values.is_empty() {
        "none".to_string()
    } else {
        values.join(", ")
    }
}

fn production_like_targets(config: &RiprConfig) -> Vec<String> {
    config
        .analysis()
        .production_like_targets()
        .iter()
        .map(|path| slash_path(path))
        .collect()
}

/// Rows that belong under the `Analysis:` heading, after the core two.
pub(super) fn human_analysis_rows(config: &RiprConfig) -> Vec<String> {
    let analysis = config.analysis();
    let mut rows = vec![match analysis.base_ref() {
        Some(base) => format!("  base_ref: {base}"),
        None => "  base_ref: not set (pass --base, or ripr picks the default base)".to_string(),
    }];
    let targets = production_like_targets(config);
    if !targets.is_empty() {
        rows.push(format!("  production_like_targets: {}", targets.join(", ")));
    }
    for harness in analysis.test_harnesses() {
        rows.push(format!(
            "  test_harnesses: {} (target {}, kind {}, adapter {}, marker {})",
            harness.registration_id,
            slash_path(&harness.target),
            harness.kind.as_str(),
            harness.adapter.as_str(),
            harness.marker,
        ));
    }
    rows
}

/// Whole sections printed after `Suppressions:`, each only when the file
/// sets something in it.
pub(super) fn human_optional_sections(config: &RiprConfig) -> Vec<String> {
    let mut lines = Vec::new();
    let languages = config.languages();
    let mut language_rows = Vec::new();
    for (key, values) in [
        (
            "rust.generated_file_patterns",
            &languages.rust.generated_file_patterns,
        ),
        ("rust.handwritten_files", &languages.rust.handwritten_files),
        (
            "python.handwritten_files",
            &languages.python.handwritten_files,
        ),
        (
            "python.excluded_file_patterns",
            &languages.python.excluded_file_patterns,
        ),
        (
            "typescript.handwritten_files",
            &languages.typescript.handwritten_files,
        ),
        (
            "typescript.excluded_file_patterns",
            &languages.typescript.excluded_file_patterns,
        ),
    ] {
        if !values.is_empty() {
            language_rows.push(format!("  {key}: {}", list_or_none(values)));
        }
    }
    if !language_rows.is_empty() {
        lines.push("Language settings:".to_string());
        lines.extend(language_rows);
    }
    lines.push("TypeScript:".to_string());
    lines.push(format!(
        "  resolve_tsconfig_paths: {}",
        config.typescript().resolve_tsconfig_paths()
    ));
    let perl = &config.perl;
    if perl.producer.is_some() || perl.executable.is_some() || perl.cache_dir.is_some() {
        lines.push("Perl:".to_string());
        if let Some(producer) = perl.producer() {
            lines.push(format!("  producer: {producer}"));
        }
        if let Some(executable) = &perl.executable {
            let honored = if perl.executable().is_some() {
                ""
            } else {
                " (not used: set RIPR_ALLOW_REPO_PERL_EXECUTABLE=1 to allow it)"
            };
            lines.push(format!("  executable: {}{honored}", slash_path(executable)));
        }
        lines.push(format!("  timeout_ms: {}", perl.timeout_ms()));
        if let Some(cache_dir) = perl.cache_dir() {
            lines.push(format!("  cache_dir: {}", slash_path(cache_dir)));
        }
    }
    if let Some(bun_ub) = config.profiles().bun_ub() {
        lines.push("Profiles:".to_string());
        lines.push(format!(
            "  bun_ub.test_roots: {}",
            list_or_none(bun_ub.test_roots())
        ));
        lines.push(format!(
            "  bun_ub.bridge_hints: {}",
            bun_ub.display_bridge_hints()
        ));
    }
    if !config.overrides.is_empty() {
        lines.push("Overrides:".to_string());
        for row in &config.overrides {
            let (kind, value) = row.selector_parts();
            let settings: Vec<String> = row
                .set_keys()
                .into_iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            lines.push(format!("  {kind} {value}: {}", settings.join(", ")));
        }
    }
    lines
}

/// The JSON values merged into the `config_show` document.
pub(super) struct JsonSections {
    pub(super) base_ref: serde_json::Value,
    pub(super) production_like_targets: serde_json::Value,
    pub(super) test_harnesses: serde_json::Value,
    pub(super) language_settings: serde_json::Value,
    pub(super) typescript: serde_json::Value,
    pub(super) perl: serde_json::Value,
    pub(super) profiles: serde_json::Value,
    pub(super) overrides: serde_json::Value,
}

pub(super) fn json_sections(config: &RiprConfig) -> JsonSections {
    let analysis = config.analysis();
    let languages = config.languages();
    let perl = &config.perl;
    let harnesses: Vec<serde_json::Value> = analysis
        .test_harnesses()
        .iter()
        .map(|harness| {
            serde_json::json!({
                "registration_id": harness.registration_id,
                "target": slash_path(&harness.target),
                "kind": harness.kind.as_str(),
                "adapter": harness.adapter.as_str(),
                "marker": harness.marker,
            })
        })
        .collect();
    let overrides: Vec<serde_json::Value> = config
        .overrides
        .iter()
        .map(|row| {
            let (kind, value) = row.selector_parts();
            let settings: serde_json::Map<String, serde_json::Value> = row
                .set_keys()
                .into_iter()
                .map(|(key, value)| (key, serde_json::Value::from(value)))
                .collect();
            serde_json::json!({
                "selector": { "kind": kind, "value": value },
                "settings": settings,
            })
        })
        .collect();
    JsonSections {
        base_ref: serde_json::json!(analysis.base_ref()),
        production_like_targets: serde_json::json!(production_like_targets(config)),
        test_harnesses: serde_json::json!(harnesses),
        language_settings: serde_json::json!({
            "rust": {
                "generated_file_patterns": languages.rust.generated_file_patterns,
                "handwritten_files": languages.rust.handwritten_files,
            },
            "python": {
                "handwritten_files": languages.python.handwritten_files,
                "excluded_file_patterns": languages.python.excluded_file_patterns,
            },
            "typescript": {
                "handwritten_files": languages.typescript.handwritten_files,
                "excluded_file_patterns": languages.typescript.excluded_file_patterns,
            },
        }),
        typescript: serde_json::json!({
            "resolve_tsconfig_paths": config.typescript().resolve_tsconfig_paths(),
        }),
        perl: serde_json::json!({
            "producer": perl.producer(),
            "executable": perl.executable.as_deref().map(slash_path),
            "executable_allowed": perl.executable.is_some() && perl.executable().is_some(),
            "timeout_ms": perl.timeout_ms(),
            "cache_dir": perl.cache_dir().map(slash_path),
        }),
        profiles: serde_json::json!({
            "bun_ub": config.profiles().bun_ub().map(|bun_ub| serde_json::json!({
                "test_roots": bun_ub.test_roots(),
                "bridge_hints": bun_ub.display_bridge_hints(),
            })),
        }),
        overrides: serde_json::json!(overrides),
    }
}
