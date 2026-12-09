#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::owner_pin"))]
use super::{file_constants, stored_file_constants, workspace_constant_table};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::nesting_parse_calls;
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use std::path::{Path, PathBuf};

const SOURCES: [(&str, &str); 6] = [
    ("src/plain.rs", "pub fn plain() -> u32 { 1 }\n"),
    (
        "src/items.rs",
        concat!(
            "pub const LIMIT: u32 = quota(2); // trailing \"note\"\n",
            "static mut COUNT: usize = 0;\n",
            "pub static r#NAME: &str = \"a /* not a comment */\";\n",
            "const _: () = ();\n",
            "pub const fn quota(n: u32) -> u32 { n }\n",
            "fn body() -> u32 { const INNER: [u32; 2] = [1, 2]; INNER[0] }\n",
            "extern \"C\" { static FOREIGN: u32; }\n",
        ),
    ),
    (
        "src/macros.rs",
        concat!(
            "thread_local! { static CELL: std::cell::Cell<u32> = std::cell::Cell::new(3); }\n",
            "lazy_static::lazy_static! { static ref TABLE: Vec<u32> = vec![1]; }\n",
            "macro_rules! noop { () => {} }\n",
            "noop!();\n",
        ),
    ),
    (
        "src/unicode.rs",
        "pub const ÉTÉ: &str = \"été\";\npub const AFTER: char = 'é';\n",
    ),
    (
        "src/typed.rs",
        "pub const MAP: [(u8, &str); 1] = [(1, \"x\")];\nimpl S { pub const ASSOC: u8 = 4; }\npub struct S;\n",
    ),
    (
        "src/static_lifetime.rs",
        "pub fn name() -> &'static str { \"n\" }\n",
    ),
];

fn parsed_index() -> Result<RustIndex, String> {
    let mut index = RustIndex::default();
    for (path, source) in SOURCES {
        let facts = RaRustSyntaxAdapter.summarize_file(Path::new(path), source)?;
        index.insert_file_only(PathBuf::from(path), facts);
    }
    Ok(index)
}

/// #13754: the constant table reads the producer's stored item ranges
/// instead of parsing every workspace file again, and gets the same
/// table.
#[test]
fn stored_constant_syntax_builds_the_same_table_without_parsing() -> Result<(), String> {
    let index = parsed_index()?;
    // Premise: every clean source carries stored syntax that answers
    // exactly what a fresh parse does, and the corpus exercises items,
    // raw names, nested items, macro bodies and multibyte text.
    for (path, source) in SOURCES {
        let file = index
            .files()
            .get(Path::new(path))
            .ok_or_else(|| format!("{path} indexed"))?;
        let stored = file
            .data()
            .constant_syntax
            .as_deref()
            .ok_or_else(|| format!("{path} has stored constant syntax"))?;
        assert_eq!(
            stored_file_constants(source, stored),
            Some(file_constants(source)),
            "{path}"
        );
    }
    let names: Vec<String> = SOURCES
        .iter()
        .flat_map(|(_, source)| file_constants(source))
        .map(|(name, _, _)| name)
        .collect();
    for expected in [
        "LIMIT", "COUNT", "NAME", "INNER", "CELL", "TABLE", "ÉTÉ", "AFTER", "MAP", "ASSOC",
    ] {
        assert!(
            names.iter().any(|name| name == expected),
            "{expected} in {names:?}"
        );
    }

    // The counter is per thread, so build each table on one pool worker,
    // where `map_scans` stays in line on the calling thread.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .map_err(|error| error.to_string())?;
    let counted = |index: &RustIndex| {
        pool.install(|| {
            let before = nesting_parse_calls();
            let table = workspace_constant_table(index);
            (table, nesting_parse_calls() - before)
        })
    };
    let (stored_table, stored_parses) = counted(&index);
    assert_eq!(stored_parses, 0, "stored syntax leaves nothing to parse");

    // Hand-built facts carry no stored syntax: the table parses and agrees.
    let mut owned = index.clone();
    for (path, _) in SOURCES {
        let mut facts = owned
            .owned_file(Path::new(path))
            .ok_or_else(|| format!("{path} indexed"))?;
        facts.constant_syntax = None;
        owned.insert_file_only(PathBuf::from(path), facts);
    }
    let (parsed_table, parses) = counted(&owned);
    assert_eq!(
        parses, 5,
        "without stored syntax each file spelling `const` or `static` parses"
    );
    assert_eq!(stored_table, parsed_table);
    Ok(())
}

/// The fixtures above pin named shapes; this ratchet runs the same
/// equivalence over a real tree, ripr's own syntax sources, so a later
/// change to the producer's walk that drops or reorders an entry fails
/// here instead of silently moving an owner-pin verdict.
#[test]
fn stored_constant_syntax_matches_a_fresh_parse_on_real_sources() -> Result<(), String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/analysis/syntax");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|error| error.to_string())?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect();
    paths.sort();
    let mut compared = 0usize;
    let mut with_constants = 0usize;
    for path in &paths {
        let source = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        let Ok(facts) = RaRustSyntaxAdapter.summarize_file(path, &source) else {
            continue;
        };
        let stored = facts
            .constant_syntax
            .as_deref()
            .ok_or_else(|| format!("{} has stored constant syntax", path.display()))?;
        let parsed = file_constants(&source);
        assert_eq!(
            stored_file_constants(&source, stored),
            Some(parsed.clone()),
            "{}",
            path.display()
        );
        compared += 1;
        with_constants += usize::from(!parsed.is_empty());
    }
    // Premise: the corpus is real and exercises the stored path.
    assert!(
        compared >= 15,
        "compared {compared} of {} files",
        paths.len()
    );
    assert!(
        with_constants >= 10,
        "{with_constants} files declare constants"
    );
    Ok(())
}

/// A stored range off a character boundary (a corrupt or foreign cache
/// entry) is not trusted: the caller falls back to parsing.
#[test]
fn a_stored_range_off_a_char_boundary_is_refused() {
    use crate::analysis::syntax::constant_items::ConstantSyntax;
    let source = "pub const ÉTÉ: u8 = 1;\n";
    let stored = [ConstantSyntax::Item {
        name: (11, 13),
        body: (20, 21),
        ty: None,
    }];
    assert_eq!(stored_file_constants(source, &stored), None);
}
