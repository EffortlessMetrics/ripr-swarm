//! Issue #11613: within one run a test body is masked once, however many
//! owners, imports and gates ask for it, and a body that names no `import` is
//! not scanned for a dynamic import.

use super::classifier::{
    DYNAMIC_IMPORT_BODY_READS, ts_mask_literals_and_comments, unshadowed_owner_namespace_receivers,
};
use super::related_tests::{DirectoryModuleCacheScope, MASKS_COMPUTED};
use super::*;

const TEXTS: &[&str] = &[
    "it('a', () => {\n  const { cost } = h; // const { fake } = h\n  expect(cost).toBe('const');\n});",
    "it('b', () => {\n  const t = `x ${deep} y`;\n  expect(/a'b/.test(t)).toBe(true);\n});",
    "",
];

fn masks_computed() -> usize {
    MASKS_COMPUTED.with(std::cell::Cell::get)
}

#[test]
fn a_run_masks_each_text_once_and_drops_it_with_the_run() {
    let outside: Vec<String> = TEXTS
        .iter()
        .map(|text| ts_mask_literals_and_comments(text))
        .collect();
    let start = masks_computed();
    {
        let _run = DirectoryModuleCacheScope::open();
        for _ in 0..20 {
            for (text, expected) in TEXTS.iter().zip(&outside) {
                assert_eq!(&ts_mask_literals_and_comments(text), expected);
            }
        }
        assert_eq!(masks_computed(), start + TEXTS.len());
    }
    // Outside a run nothing is kept, and a new run starts empty.
    let _ = ts_mask_literals_and_comments(TEXTS[0]);
    let _ = ts_mask_literals_and_comments(TEXTS[0]);
    assert_eq!(masks_computed(), start + TEXTS.len() + 2);
    let _run = DirectoryModuleCacheScope::open();
    let _ = ts_mask_literals_and_comments(TEXTS[0]);
    assert_eq!(masks_computed(), start + TEXTS.len() + 3);
}

#[test]
fn only_a_body_that_names_import_is_scanned_for_a_dynamic_one() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/pricing.ts"),
        "export function total(a: number) { return a; }\n",
    );
    let owner = owners.first().ok_or("the source holds one owner")?;
    let receivers = |body: &str| -> Result<(Vec<String>, usize), String> {
        let tests = extract_tests(Path::new("src/pricing.test.ts"), body);
        let test = tests.first().ok_or("the source holds one test")?;
        let before = DYNAMIC_IMPORT_BODY_READS.with(std::cell::Cell::get);
        let found = unshadowed_owner_namespace_receivers(test, owner, None, None);
        Ok((
            found,
            DYNAMIC_IMPORT_BODY_READS.with(std::cell::Cell::get) - before,
        ))
    };
    let (found, reads) = receivers(
        "import * as pricing from './pricing';\nit('a', () => { expect(pricing.total(1)).toBe(1); });\n",
    )?;
    assert_eq!((found, reads), (vec!["pricing".to_string()], 0));
    let (found, reads) = receivers(
        "it('b', async () => {\n  const ns = await import('./pricing');\n  expect(ns.total(1)).toBe(1);\n});\n",
    )?;
    assert_eq!(found, vec!["ns".to_string()]);
    assert!(reads > 0, "a dynamic import must still be read");
    Ok(())
}
