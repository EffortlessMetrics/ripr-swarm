#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::{compact, finish};
use crate::output::format::OutputFormat;

fn check(input: &str, expected: &str) -> Result<(), String> {
    let original: serde_json::Value =
        serde_json::from_str(input).map_err(|error| format!("invalid test input: {error}"))?;
    let actual = compact(input.to_string());
    if actual != expected {
        return Err(format!("lexical mismatch: {actual:?} != {expected:?}"));
    }
    let parsed: serde_json::Value =
        serde_json::from_str(&actual).map_err(|error| format!("compaction broke JSON: {error}"))?;
    if parsed != original {
        return Err("compaction changed the JSON value".to_string());
    }
    if compact(actual.clone()) != actual {
        return Err("compaction must be idempotent".to_string());
    }
    Ok(())
}

#[test]
fn json_compact_preserves_order_number_lexemes_and_empty_values() -> Result<(), String> {
    check(
        "{\r\n\t\"z\" : -0, \"a\" : 1.2300e+02, \"nested\" : [ {}, [], null, true, false ]\r\n}\n",
        "{\"z\":-0,\"a\":1.2300e+02,\"nested\":[{},[],null,true,false]}\n",
    )?;
    check(" \r\n { } \t", "{}\n")?;
    check("[ ]", "[]\n")?;
    Ok(())
}

#[test]
fn json_compact_preserves_string_whitespace_unicode_and_escape_spelling() -> Result<(), String> {
    check(
        r#"{
  "text": " keep  spaces\tand\nlines\r; café 雪 🦀 ",
  "escape": "\u0061\/\"\\",
  "after": " still here "
}"#,
        concat!(
            r#"{"text":" keep  spaces\tand\nlines\r; café 雪 🦀 ","escape":"\u0061\/\"\\","after":" still here "}"#,
            "\n"
        ),
    )
}

#[test]
fn json_compact_handles_even_and_odd_backslash_runs() -> Result<(), String> {
    for count in 0..12 {
        for suffix in ["", "\" keep  spaces ", "雪\n\t\r"] {
            let text = format!("{}{}", "\\".repeat(count), suffix);
            let literal = serde_json::to_string(&text)
                .map_err(|error| format!("encode string control: {error}"))?;
            let input = format!("{{\n  \"text\": {literal},\n  \"next\": [ true, false ]\n}}\n");
            let expected = format!("{{\"text\":{literal},\"next\":[true,false]}}\n");
            check(&input, &expected)?;
        }
    }
    Ok(())
}

#[test]
fn json_compact_does_not_modify_legacy_json_bytes() -> Result<(), String> {
    let original = "{\n  \"text\": \" keep spaces \"\n}\n";
    if finish(original.to_string(), &OutputFormat::Json) != original {
        return Err("legacy JSON bytes changed".to_string());
    }
    if finish(original.to_string(), &OutputFormat::JsonCompact) != "{\"text\":\" keep spaces \"}\n"
    {
        return Err("compact format did not select the whitespace-only pass".to_string());
    }
    Ok(())
}
