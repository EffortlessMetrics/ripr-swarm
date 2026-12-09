#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::EmbedMacroShadows;
use super::RustEmbedResourceMacro;
use super::rust_embed_file_scan;
use std::path::Path;

#[test]
fn parser_extracts_include_str_and_include_bytes_literals() -> Result<(), String> {
    let source = r#"
// include_str!("comment.json");
const NOTE: &str = "include_str!(\"string.json\")";
fn read() {
    let _ = include_str!("data.json");
    let _ = include_bytes!(concat!(env!("OUT_DIR"), "/x.bin"));
}
"#;
    let directives = directives(source, EmbedMacroShadows::default())?;
    assert_eq!(directives.len(), 2);
    assert_eq!(
        directives[0].literal_path.as_deref(),
        Some(Path::new("data.json"))
    );
    assert_eq!(directives[0].macro_kind, RustEmbedResourceMacro::IncludeStr);
    assert!(directives[1].literal_path.is_none());
    assert_eq!(
        directives[1].macro_kind,
        RustEmbedResourceMacro::IncludeBytes
    );
    Ok(())
}

fn directives(
    source: &str,
    scope: EmbedMacroShadows,
) -> Result<Vec<super::RustEmbedResourceDirective>, String> {
    rust_embed_file_scan(source, 16).directives(scope)
}

fn shadows_of(source: &str) -> EmbedMacroShadows {
    rust_embed_file_scan(source, 16).shadows()
}

#[test]
fn same_file_macro_rules_flags_only_the_unqualified_call() -> Result<(), String> {
    let source = r#"
macro_rules! include_str {
    ($path:literal) => { "fixed" };
}
const DATA: &str = include_str!("data.json");
const TRUSTED: &str = std::include_str!("data.json");
"#;
    let found = directives(source, EmbedMacroShadows::default())?;
    assert_eq!(found.len(), 2);
    assert!(found[0].shadowed, "unqualified call is shadowed");
    assert!(!found[1].shadowed, "std-qualified call is the real macro");
    Ok(())
}

#[test]
fn shadow_scan_sees_definitions_and_imports_in_any_position() {
    let flags = |source: &str| {
        let shadows = shadows_of(source);
        (
            shadows.shadows(RustEmbedResourceMacro::IncludeStr),
            shadows.shadows(RustEmbedResourceMacro::IncludeBytes),
        )
    };
    // Module-scoped macro_rules!, #[macro_use] module, macro 2.0.
    assert_eq!(
        flags("mod m { macro_rules! include_str { () => {}; } }"),
        (true, false)
    );
    assert_eq!(
        flags("#[macro_use] mod macros { macro_rules! include_bytes { () => {}; } }"),
        (false, true)
    );
    assert_eq!(flags("pub macro include_str() {}"), (true, false));
    // Imports and renames that bind the name, flat or nested.
    assert_eq!(flags("use crate::macros::include_str;"), (true, false));
    assert_eq!(
        flags("use crate::macros::{include_bytes, other};"),
        (false, true)
    );
    assert_eq!(
        flags("use crate::macros::mine as include_str;"),
        (true, false)
    );
    // Controls: std re-imports, unrelated names, `as _`, mentions in strings and comments.
    assert_eq!(flags("use std::include_str;"), (false, false));
    assert_eq!(
        flags("use std::{include_bytes, include_str};"),
        (false, false)
    );
    assert_eq!(
        flags("use crate::macros::include_str as _;"),
        (false, false)
    );
    assert_eq!(flags("use crate::macros::include_string;"), (false, false));
    assert_eq!(
        flags("// macro_rules! include_str\nconst S: &str = \"macro_rules! include_str\";"),
        (false, false)
    );
}

#[test]
fn scope_shadows_from_another_file_flag_the_call() -> Result<(), String> {
    let source = r#"const DATA: &str = include_str!("data.json");"#;
    assert!(!directives(source, EmbedMacroShadows::default())?[0].shadowed);
    let other = shadows_of("macro_rules! include_str { () => {}; }");
    let flagged = directives(source, other)?;
    assert!(flagged[0].shadowed);
    // A shadowed include_bytes does not flag include_str.
    let bytes_only = shadows_of("macro_rules! include_bytes { () => {}; }");
    assert!(!directives(source, bytes_only)?[0].shadowed);
    Ok(())
}

#[test]
fn unparseable_file_fails_closed_on_every_embed_name_it_mentions() {
    // Not a Rust file: the parser reports it unreadable, so nothing can be
    // established about a macro it might define. Each name it mentions counts
    // as shadowed; a name it does not mention stays trusted.
    let source = "fn ( ??? include_str ???";
    assert!(
        super::parse_clean_source_file(source).is_none(),
        "control: the fixture must be unparseable"
    );
    let scan = rust_embed_file_scan(source, 16);
    let shadows = scan.shadows();
    assert!(shadows.shadows(RustEmbedResourceMacro::IncludeStr));
    assert!(!shadows.shadows(RustEmbedResourceMacro::IncludeBytes));
    // The file's own directives are unavailable, with the named reason.
    assert_eq!(
        scan.directives(EmbedMacroShadows::default())
            .err()
            .as_deref(),
        Some("rust_embed_resource_parent_parse_unavailable")
    );
    // A parseable control that mentions neither name shadows nothing.
    assert_eq!(shadows_of("fn ok() {}"), EmbedMacroShadows::default());
}

#[test]
fn one_scan_serves_every_scope_without_reparsing() -> Result<(), String> {
    // The same scan answers for different package scopes: only the scope
    // decides `shadowed`, so the producer parses each file once.
    use crate::analysis::syntax::nesting_parse_calls;
    let before = nesting_parse_calls();
    let scan = rust_embed_file_scan(r#"const D: &str = include_str!("d.json");"#, 16);
    assert!(!scan.directives(EmbedMacroShadows::default())?[0].shadowed);
    assert!(scan.directives(shadows_of("macro_rules! include_str { () => {}; }"))?[0].shadowed);
    assert!(!scan.directives(shadows_of("macro_rules! include_bytes { () => {}; }"))?[0].shadowed);
    // The scan itself is not changed by a scope query.
    assert!(!scan.directives(EmbedMacroShadows::default())?[0].shadowed);
    // The discriminator: scanning and four scope queries parse exactly once.
    // `shadows_of` parses its own scope source, so count those separately.
    let after = nesting_parse_calls();
    assert_eq!(
        after - before,
        3,
        "one parse for the scan plus one per scope source, none per query"
    );
    Ok(())
}
