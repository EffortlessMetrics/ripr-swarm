#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn parsed(language: Option<LanguageId>) -> Value {
    serde_json::from_str(&render_json(language)).unwrap_or(Value::Null)
}

fn published() -> impl Iterator<Item = LanguageId> {
    LanguageId::ALL
        .into_iter()
        .filter(|language| in_published_registry(*language))
}

#[test]
fn julia_appears_in_no_0_1_projection() {
    assert!(!render_json(None).contains("julia"));
    assert!(!render_human(None).contains("Julia"));
    assert!(!render_markdown().contains("julia"));
}

#[test]
fn json_lists_every_cell_and_every_routed_language() {
    let doc = parsed(None);
    assert_eq!(doc["kind"], "ripr_language_capabilities");
    assert_eq!(
        doc["cells"].as_array().map(Vec::len),
        Some(CAPABILITY_CELLS.len())
    );
    assert_eq!(
        doc["languages"].as_array().map(Vec::len),
        Some(5),
        "0.1 publishes five languages; Julia waits for its successor"
    );
    assert_eq!(
        doc["support_state_vocabulary"].as_array().map(Vec::len),
        Some(7)
    );
}

#[test]
fn language_filter_narrows_cells_but_keeps_the_whole_table_digest() {
    let all = parsed(None);
    let python = parsed(Some(LanguageId::Python));
    let cells = python["cells"].as_array().cloned().unwrap_or_default();
    assert!(!cells.is_empty());
    assert!(cells.iter().all(|c| c["language"] == "python"));
    assert_eq!(all["semantic_digest"], python["semantic_digest"]);
    assert_eq!(python["filtered_by"]["language"], "python");
    assert!(all["filtered_by"].is_null());
    assert_eq!(python["digest_scope"], "whole_table");
}

#[test]
fn availability_does_not_change_cell_state() {
    let doc = parsed(Some(LanguageId::Perl));
    let repair = doc["cells"]
        .as_array()
        .and_then(|cells| cells.iter().find(|c| c["family"] == "repair_routing"))
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(repair["state"], "not_proven");
    assert!(doc["languages"][0]["adapter_compiled"].is_boolean());
}

#[test]
fn human_output_has_exactly_one_summary_line_per_language() {
    let all = render_human(None);
    for language in published() {
        let lines = all
            .lines()
            .filter(|line| line.starts_with(&format!("{} (", language.display_name())))
            .count();
        assert_eq!(lines, 1, "{language:?}: {all}");
    }
    let one = render_human(Some(LanguageId::Python));
    assert_eq!(
        one.lines()
            .filter(|line| line.contains(" (preview"))
            .count(),
        1,
        "{one}"
    );
}

#[test]
fn human_output_is_one_plain_sentence_per_language_without_registry_tokens() {
    let text = render_human(Some(LanguageId::TypeScript));
    // Build-feature aware: an uncompiled adapter still gets its sentence,
    // marked "not in this build".
    let marker = if LanguageId::TypeScript.is_available() {
        "TypeScript (preview): finds test gaps"
    } else {
        "TypeScript (preview; not in this build): finds test gaps"
    };
    assert!(text.contains(marker), "{text}");
    assert!(!text.contains("Python"), "{text}");
    let all = render_human(None);
    for language in published() {
        assert!(all.contains(language.display_name()), "{language:?}: {all}");
    }
    for token in [
        "RIPR-SPEC",
        "not_proven",
        "static_facts",
        "repair_routing",
        "supported_with_required_fallback",
        "usable_alpha",
        "typescript_diff_first",
        "ceiling",
    ] {
        assert!(!all.contains(token), "{token}: {all}");
    }
    assert!(all.contains("--json"), "{all}");
}
