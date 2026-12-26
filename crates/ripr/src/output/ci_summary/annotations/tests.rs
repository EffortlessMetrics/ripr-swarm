#![cfg(not(ripr_lib_test_skip = "output"))]
use super::render_workflow_annotations;
use serde_json::{Value, json};

const TITLE: &str = "title=RIPR targeted test guidance";

fn rendered(document: &Value) -> Result<String, String> {
    render_workflow_annotations(document).map_err(|(_, err)| err)
}

#[test]
fn control_character_paths_drop_the_placement_and_name_the_location() -> Result<(), String> {
    // #6309: a property cannot carry ESC, so the placed form would name a
    // file that does not exist.
    let document = serde_json::json!({
        "comments": [
            { "placement": { "path": "src/a\u{1b}[2Jb.rs", "line": 7 },
              "reason": "Pin the value" },
            { "placement": { "path": "src/ok,file.rs", "line": 3 },
              "reason": "Pin the value" }
        ]
    });
    let rendered = render_workflow_annotations(&document).map_err(|(_, err)| err)?;
    assert_eq!(
        rendered,
        concat!(
            "::warning title=RIPR targeted test guidance::",
            "Location (file name has control characters, so not placed): ",
            "src/a\\u{1b}[2Jb.rs:7. Pin the value\n",
            "::warning file=src/ok%2Cfile.rs,line=3,",
            "title=RIPR targeted test guidance::Pin the value\n"
        )
    );
    Ok(())
}

#[test]
fn a_card_with_no_test_to_add_is_a_notice_and_a_gap_stays_a_warning() -> Result<(), String> {
    let card = |state: &str, line: u64| {
        json!({
            "gap_state": state,
            "placement": { "path": "src/a.rs", "line": line },
            "reason": "RIPR has no test to suggest here."
        })
    };
    let document = json!({ "comments": [
        card("static_limitation", 2),
        card("actionable", 3),
        // No gap_state: documents from before the field keep warning.
        { "placement": { "path": "src/a.rs", "line": 4 }, "reason": "older" }
    ] });
    assert_eq!(
        rendered(&document)?,
        format!(
            "::notice file=src/a.rs,line=2,{TITLE}::RIPR has no test to suggest here.\n\
                 ::warning file=src/a.rs,line=3,{TITLE}::RIPR has no test to suggest here.\n\
                 ::warning file=src/a.rs,line=4,{TITLE}::older\n"
        )
    );
    Ok(())
}

/// #14303: a card placed on another changed line of its function says
/// where the gap is; an exact placement, or one that names no other
/// line, keeps the plain reason.
#[test]
fn a_card_placed_on_another_changed_line_names_the_gap_line() -> Result<(), String> {
    let card = |mode: &str, seam_line: u64| {
        json!({
            "placement": { "path": "src/pricing.rs", "line": 3, "mode": mode },
            "source_location": { "line": seam_line },
            "seam": { "line": seam_line, "expression": "total_cents >= 5_000" },
            "reason": "Missing `5_000`."
        })
    };
    let document = json!({ "comments": [
        card("owner_function_changed_line", 5),
        card("same_file_changed_line", 9),
        card("exact_seam_line", 5),
        card("owner_function_changed_line", 3),
    ]});
    assert_eq!(
        rendered(&document)?,
        format!(
            "::warning file=src/pricing.rs,line=3,{TITLE}::Gap at line 5 (`total_cents >= 5_000`) of this function: Missing `5_000`.\n\
                 ::warning file=src/pricing.rs,line=3,{TITLE}::Gap at line 9 (`total_cents >= 5_000`) of this function: Missing `5_000`.\n\
                 ::warning file=src/pricing.rs,line=3,{TITLE}::Missing `5_000`.\n\
                 ::warning file=src/pricing.rs,line=3,{TITLE}::Missing `5_000`.\n"
        )
    );
    Ok(())
}

/// A multi-line gap expression is quoted on one line, not with its source
/// line breaks and indentation (seen live on a `format!` split over lines).
#[test]
fn a_displaced_multi_line_gap_expression_is_quoted_on_one_line() -> Result<(), String> {
    let document = json!({ "comments": [{
        "placement": { "path": "src/parse.rs", "line": 32, "mode": "owner_function_changed_line" },
        "source_location": { "line": 27 },
        "seam": { "line": 27, "expression": "Err(format!(\n                        \"bad {suffix:?}\"\n                    ))" },
        "reason": "No test to suggest."
    }]});
    assert_eq!(
        rendered(&document)?,
        format!(
            "::warning file=src/parse.rs,line=32,{TITLE}::Gap at line 27 (`Err(format!( \"bad {{suffix:?}}\" ))`) of this function: No test to suggest.\n"
        )
    );
    Ok(())
}

#[test]
fn identical_notices_on_one_line_print_once_but_warnings_do_not_collapse() -> Result<(), String> {
    let card = |state: &str| {
        json!({
            "gap_state": state,
            "placement": { "path": "src/a.rs", "line": 2 },
            "reason": "Same words."
        })
    };
    let notices = json!({ "comments": [card("static_limitation"), card("static_limitation")] });
    assert_eq!(notices["comments"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        rendered(&notices)?,
        format!("::notice file=src/a.rs,line=2,{TITLE}::Same words.\n")
    );
    // Control: the same duplication on warnings is the retired program's
    // behavior and stays.
    let warnings = json!({ "comments": [card("actionable"), card("actionable")] });
    assert_eq!(
        rendered(&warnings)?,
        format!("::warning file=src/a.rs,line=2,{TITLE}::Same words.\n").repeat(2)
    );
    Ok(())
}

/// #18043: a displaced "no test to suggest" card shares its placed line
/// with a card on that line; the reviewer sees the non-finding once.
#[test]
fn one_notice_per_placed_line_whether_or_not_the_card_is_displaced() -> Result<(), String> {
    let card = |state: &str, line: u64, seam_line: u64, mode: &str, reason: &str| {
        json!({
            "gap_state": state,
            "placement": { "path": "src/lib.rs", "line": line, "mode": mode },
            "seam": { "line": seam_line, "expression": "total" },
            "reason": reason
        })
    };
    let unknown = "RIPR has no test to suggest here (static evidence state: unknown).";
    // Displaced card first: the card on its own line still wins the line.
    let document = json!({ "comments": [
        card("unknown", 3, 5, "owner_function_changed_line", unknown),
        card("unknown", 3, 3, "exact_seam_line", unknown),
    ]});
    assert_eq!(
        rendered(&document)?,
        format!("::notice file=src/lib.rs,line=3,{TITLE}::{unknown}\n")
    );
    // Two displaced cards: the first wins.
    let document = json!({ "comments": [
        card("unknown", 3, 5, "owner_function_changed_line", unknown),
        card("unknown", 3, 7, "owner_function_changed_line", unknown),
    ]});
    assert_eq!(
        rendered(&document)?,
        format!(
            "::notice file=src/lib.rs,line=3,{TITLE}::Gap at line 5 (`total`) of this function: {unknown}\n"
        )
    );
    // A displaced actionable card keeps its warning and prefix beside the
    // notice on the same line.
    let document = json!({ "comments": [
        card("unknown", 3, 3, "exact_seam_line", unknown),
        card("actionable", 3, 10, "owner_function_changed_line", "Pin it."),
    ]});
    assert_eq!(
        rendered(&document)?,
        format!(
            "::notice file=src/lib.rs,line=3,{TITLE}::{unknown}\n\
             ::warning file=src/lib.rs,line=3,{TITLE}::Gap at line 10 (`total`) of this function: Pin it.\n"
        )
    );
    // Notices on different lines are both kept.
    let document = json!({ "comments": [
        card("unknown", 3, 3, "exact_seam_line", unknown),
        card("unknown", 4, 4, "exact_seam_line", unknown),
    ]});
    assert_eq!(
        rendered(&document)?,
        format!(
            "::notice file=src/lib.rs,line=3,{TITLE}::{unknown}\n\
             ::notice file=src/lib.rs,line=4,{TITLE}::{unknown}\n"
        )
    );
    // Unplaceable paths dedupe on the same key.
    let hidden = |reason: &str| {
        json!({ "gap_state": "unknown",
                "placement": { "path": "src/a\u{1b}b.rs", "line": 2 }, "reason": reason })
    };
    let document = json!({ "comments": [hidden("one"), hidden("two")] });
    let printed = rendered(&document)?;
    assert_eq!(printed.lines().count(), 1, "{printed}");
    assert!(printed.ends_with("src/a\\u{1b}b.rs:2. one\n"), "{printed}");
    Ok(())
}

#[test]
fn a_document_without_placed_comments_prints_nothing() -> Result<(), String> {
    // Constructs: each document parses as the shape its case names.
    let no_key = json!({});
    let not_a_list = json!({ "comments": "none" });
    let empty = json!({ "comments": [] });
    let unplaced = json!({ "comments": [
        { "reason": "no placement" },
        { "placement": null, "reason": "null placement" },
        { "placement": { "path": "src/a.rs" }, "reason": "no line" },
        { "placement": { "line": 3 }, "reason": "no path" },
        { "placement": { "path": false, "line": 3 }, "reason": "false path" },
        { "placement": { "path": "src/a.rs", "line": false }, "reason": "false line" }
    ] });
    assert!(no_key.get("comments").is_none());
    assert!(not_a_list["comments"].is_string());
    assert_eq!(empty["comments"].as_array().map(Vec::len), Some(0));
    assert_eq!(unplaced["comments"].as_array().map(Vec::len), Some(6));
    for document in [&no_key, &not_a_list, &empty, &unplaced] {
        assert_eq!(rendered(document)?, "");
    }
    // Discriminating control: the same shape with both fields present places.
    let placed = json!({ "comments": [
        { "placement": { "path": "src/a.rs", "line": 3 }, "reason": "placed" }
    ] });
    assert_eq!(
        rendered(&placed)?,
        format!("::warning file=src/a.rs,line=3,{TITLE}::placed\n")
    );
    Ok(())
}

#[test]
fn a_missing_or_falsy_reason_falls_back_to_the_default_text() -> Result<(), String> {
    let placement = json!({ "path": "src/a.rs", "line": 1 });
    let document = json!({ "comments": [
        { "placement": placement },
        { "placement": placement, "reason": null },
        { "placement": placement, "reason": false },
        { "placement": placement, "reason": "" }
    ] });
    assert_eq!(document["comments"].as_array().map(Vec::len), Some(4));
    let default = format!("::warning file=src/a.rs,line=1,{TITLE}::RIPR targeted test guidance\n");
    // An empty string is truthy in jq, so it is kept, not defaulted.
    let kept_empty = format!("::warning file=src/a.rs,line=1,{TITLE}::\n");
    assert_eq!(
        rendered(&document)?,
        format!("{default}{default}{default}{kept_empty}")
    );
    Ok(())
}

#[test]
fn the_repair_start_is_named_only_when_the_field_is_present() -> Result<(), String> {
    let with = |repair: Value| {
        json!({ "comments": [{
            "placement": { "path": "src/a.rs", "line": 2 },
            "reason": "Pin it.",
            "llm_guidance": { "repair_command": repair }
        }] })
    };
    let present = with(json!("ripr agent repair --seam-id s1"));
    assert_eq!(
        present["comments"][0]["llm_guidance"]["repair_command"],
        "ripr agent repair --seam-id s1"
    );
    assert_eq!(
        rendered(&present)?,
        format!(
            "::warning file=src/a.rs,line=2,{TITLE}::Pin it. Start the repair: ripr agent repair --seam-id s1\n"
        )
    );
    // The literal string "null", an empty command and null stay absent.
    let absent = format!("::warning file=src/a.rs,line=2,{TITLE}::Pin it.\n");
    for repair in [json!("null"), json!(""), Value::Null, json!(false)] {
        let document = with(repair);
        assert!(document["comments"][0]["llm_guidance"].is_object());
        assert_eq!(rendered(&document)?, absent);
    }
    // Control: no guidance object at all is also absent.
    let bare = json!({ "comments": [{
        "placement": { "path": "src/a.rs", "line": 2 }, "reason": "Pin it."
    }] });
    assert!(bare["comments"][0].get("llm_guidance").is_none());
    assert_eq!(rendered(&bare)?, absent);
    Ok(())
}

#[test]
fn placement_and_message_text_are_escaped_for_their_slot() -> Result<(), String> {
    let document = json!({ "comments": [{
        "placement": { "path": "a:b,c%d.rs", "line": "7" },
        "reason": "50% done\r\nnext: a,b"
    }] });
    assert_eq!(document["comments"][0]["placement"]["line"], "7");
    // A string line is used raw; property text escapes `:` `,` `%`; data
    // text escapes only `%` and line breaks.
    assert_eq!(
        rendered(&document)?,
        format!("::warning file=a%3Ab%2Cc%25d.rs,line=7,{TITLE}::50%25 done%0D%0Anext: a,b\n")
    );
    // A numeric line prints as compact JSON, and zero is still placed.
    let numeric = json!({ "comments": [{
        "placement": { "path": "a.rs", "line": 0 }, "reason": "r"
    }] });
    assert_eq!(
        rendered(&numeric)?,
        format!("::warning file=a.rs,line=0,{TITLE}::r\n")
    );
    Ok(())
}

#[test]
fn an_unplaceable_path_without_a_line_names_the_file_alone() -> Result<(), String> {
    let document = json!({ "comments": [{
        "placement": { "path": "a\u{7}b.rs", "line": 0 },
        "reason": "r",
        "llm_guidance": { "repair_command": "fix it" }
    }] });
    assert_eq!(document["comments"][0]["placement"]["line"], 0);
    assert_eq!(
        rendered(&document)?,
        format!(
            "::warning {TITLE}::Location (file name has control characters, so not placed): a\\u{{07}}b.rs. r Start the repair: fix it\n"
        )
    );
    Ok(())
}

#[test]
fn a_value_of_the_wrong_type_stops_the_output_with_the_lines_so_far() {
    let good = json!({
        "placement": { "path": "src/a.rs", "line": 1 }, "reason": "first"
    });
    let first_line = format!("::warning file=src/a.rs,line=1,{TITLE}::first\n");
    let message = "comments.json holds a value whose type the annotation format cannot encode";
    let bad_cases = [
        // placement is a string, so `.placement.path` is a type error.
        json!({ "placement": "src/a.rs", "reason": "x" }),
        // a non-string path or reason cannot go through gsub.
        json!({ "placement": { "path": 5, "line": 1 }, "reason": "x" }),
        json!({ "placement": { "path": "a.rs", "line": 1 }, "reason": 5 }),
        // a non-string repair command cannot be appended to the reason.
        json!({
            "placement": { "path": "a.rs", "line": 1 }, "reason": "x",
            "llm_guidance": { "repair_command": 5 }
        }),
        // guidance that is not an object breaks the lookup itself.
        json!({
            "placement": { "path": "a.rs", "line": 1 }, "reason": "x",
            "llm_guidance": "text"
        }),
        // a comment that is not an object breaks `.placement`.
        json!("not an object"),
    ];
    for bad in bad_cases {
        let document = json!({ "comments": [good, bad, good] });
        assert_eq!(document["comments"].as_array().map(Vec::len), Some(3));
        // Control: the good comment alone renders.
        assert_eq!(
            render_workflow_annotations(&json!({ "comments": [good] })),
            Ok(first_line.clone())
        );
        assert_eq!(
            render_workflow_annotations(&document),
            Err((first_line.clone(), message.to_string())),
            "{bad}"
        );
    }
    // A top-level value that is not an object fails before any line.
    assert_eq!(
        render_workflow_annotations(&json!(["x"])),
        Err((String::new(), message.to_string()))
    );
}

#[test]
fn withheld_findings_become_notices_only_on_confirmed_changed_lines() {
    let report = serde_json::json!({"comments":[], "suppressed":[
        {"reason":"static_limitation","file":"src/a.rs","line":4,"on_changed_line":true,"message":"no_static_path for is_stable"},
        {"reason":"static_limitation","file":"src/a.rs","line":3,"on_changed_line":false,"message":"context"},
        {"reason":"static_limitation","file":"src/a.rs","line":2,"message":"old record"},
        {"reason":"summary_cap","file":"src/a.rs","line":1,"on_changed_line":true,"message":"other"}
    ]});
    assert_eq!(
        render_workflow_annotations(&report).as_deref(),
        Ok(
            "::notice file=src/a.rs,line=4,title=RIPR targeted test guidance::no_static_path for is_stable\n"
        )
    );
}

/// #17926: a gap record the gap-ledger route rendered no card for is a
/// notice on its line in words, not its ledger token; a duplicate is not.
#[test]
fn a_withheld_gap_record_is_a_worded_notice() -> Result<(), String> {
    let record = |reason: &str| json!({"gap_id": "gap:pr:x", "file": "src/calc.ts", "line": 2, "reason": reason, "message": "not_actionable_gap"});
    let document = json!({
        "analysis_scope": {"scope": "gap_ledger_artifact"},
        "comments": [],
        "suppressed": [record("not_pr_comment_eligible"), record("duplicate_dedupe_fingerprint")],
    });
    assert_eq!(
        rendered(&document)?,
        format!(
            "::notice file=src/calc.ts,line=2,{TITLE}::No repair card for this finding; see the gap ledger\n"
        )
    );
    let mut base_head = document.clone();
    base_head["analysis_scope"]["scope"] = json!("diff_scoped_changed_files");
    assert_eq!(rendered(&base_head)?, "");
    Ok(())
}
