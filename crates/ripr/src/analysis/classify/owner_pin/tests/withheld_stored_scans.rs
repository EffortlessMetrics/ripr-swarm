//! The narrowed run's withheld-file fold over the stored macro scans (#13754).
use super::*;

/// #13754: the narrowed run's withheld-file fold reads each file's binding
/// sites from the stored scans. The folded result is the one a parse of
/// every file gives, and a second fold over unchanged text parses nothing.
#[test]
fn the_withheld_fold_reads_stored_scans_and_keeps_its_result() -> Result<(), String> {
    use crate::analysis::seam_cache::RepoMacroSiteScanCache;
    use crate::analysis::syntax::take_binding_free_index_count;
    let dir = std::env::temp_dir().join(format!(
        "ripr-withheld-stored-scans-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let packages = BTreeSet::from(["core".to_string()]);
    // A routed crate-root glob, a file-wide `macro_rules!` that rebinds a
    // trusted name, a drop-in import, a site confined to one function
    // (which the fold must keep dropping) and a file with no site at all.
    let corpora: [&[(&str, &str)]; 4] = [
        &[
            ("e/src/lib.rs", "use proptest::prelude::*;\n"),
            (
                "e/src/checks.rs",
                "macro_rules! assert_eq {\n    ($a:expr, $b:expr) => {};\n}\n",
            ),
            (
                "e/tests/pretty.rs",
                "use pretty_assertions::assert_eq;\n\n#[test]\nfn t() {\n    assert_eq!(1, 1);\n}\n",
            ),
        ],
        &[
            (
                "f/src/scoped.rs",
                "pub fn f() {\n    macro_rules! assert_ne {\n        ($a:expr, $b:expr) => {};\n    }\n    assert_ne!(1, 2);\n}\n",
            ),
            ("f/src/plain.rs", "pub fn g() -> u32 {\n    1\n}\n"),
        ],
        &[
            ("g/src/a.rs", "pub fn g() -> u32 {\n    1\n}\n"),
            (
                "g/src/glob.rs",
                "#[macro_use]\nextern crate unknown_macros;\n",
            ),
            (
                "g/src/after.rs",
                "macro_rules! assert {\n    () => {};\n}\n",
            ),
        ],
        // Unparsable text refuses every trusted name, stored or not.
        &[
            (
                "h/src/plain.rs",
                "use std::fmt;\n\npub fn g() -> u32 {\n    1\n}\n",
            ),
            ("h/src/broken.rs", "use x::{;\nfn (\n"),
        ],
    ];
    let drop_ins = DropInManifests::default();
    let members = crate::analysis::facts::member_crates::MemberCrates::default();
    let fold = |files: &[(&str, &str)], stored: Option<&RepoMacroSiteScanCache>| {
        let mut withheld = WithheldMacroBindings::default();
        let _ = take_binding_free_index_count();
        let mut read = 0;
        for (path, source) in files {
            read += 1;
            if withheld.absorb_with_stored_scans(
                Path::new(path),
                source,
                &packages,
                &drop_ins,
                &members,
                stored,
            ) {
                break;
            }
        }
        (
            format!("{withheld:?}"),
            read,
            take_binding_free_index_count(),
        )
    };
    let mut shapes = BTreeSet::new();
    for (number, files) in corpora.iter().enumerate() {
        let cache = RepoMacroSiteScanCache::at_dir(dir.join(number.to_string()));
        let parsed = fold(files, None);
        let cold = fold(files, Some(&cache));
        let warm = fold(files, Some(&cache));
        assert_eq!((&cold.0, cold.1), (&parsed.0, parsed.1), "corpus {number}");
        assert_eq!((&warm.0, warm.1), (&parsed.0, parsed.1), "corpus {number}");
        assert!(parsed.2 > 0, "premise: corpus {number} parses a file");
        assert_eq!(cold.2, parsed.2, "the first fold scans what a parse scans");
        // Every file the fold read has its own entry, the unparsable one
        // included (its scan builds no index, so the count below cannot
        // tell a stored read of it from a parse).
        let entries = std::fs::read_dir(dir.join(number.to_string()))
            .map_err(|error| error.to_string())?
            .count();
        assert_eq!(entries, parsed.1, "corpus {number}: one entry per file");
        assert_eq!(
            warm.2, 0,
            "corpus {number}: unchanged text is not parsed again"
        );
        shapes.insert(parsed.0);
    }
    let _ = std::fs::remove_dir_all(&dir);
    // Premises: the corpora fold to different results, the scoped site is
    // dropped, and the third saturates before its last file.
    assert_eq!(shapes.len(), 4);
    assert!(fold(corpora[3], None).0.contains("Unparsed"));
    let scoped = fold(corpora[1], None);
    assert!(!scoped.0.contains("assert_ne"), "{}", scoped.0);
    assert_eq!(fold(corpora[2], None).1, 2);
    Ok(())
}

/// #13754: a stored scan is served only while the drop-in questions it
/// asked still get the answers it recorded. One store is read under two
/// manifest states for the same text: the fold under each state is the one
/// a parse gives, the two differ, and the changed answer parses once more.
#[test]
fn the_withheld_fold_rescans_when_a_recorded_drop_in_answer_changes() -> Result<(), String> {
    use crate::analysis::seam_cache::RepoMacroSiteScanCache;
    use crate::analysis::syntax::take_binding_free_index_count;
    let dir = std::env::temp_dir().join(format!(
        "ripr-withheld-stored-drop-in-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owner_return_pin_json_real_literal/input");
    let verified = DropInManifests::new(&fixture);
    let unverified = DropInManifests::default();
    let path = Path::new("tests/hidden.rs");
    let source =
        "use serde_json::json;\n\npub fn payload() -> serde_json::Value {\n    json!(null)\n}\n";
    assert!(verified.verified_literal_json(path), "premise: verified");
    assert!(!unverified.verified_literal_json(path), "premise: refused");
    let packages = BTreeSet::from(["demo".to_string()]);
    let members = crate::analysis::facts::member_crates::MemberCrates::default();
    let fold = |drop_ins: &DropInManifests, stored: Option<&RepoMacroSiteScanCache>| {
        let mut withheld = WithheldMacroBindings::default();
        let _ = take_binding_free_index_count();
        withheld.absorb_with_stored_scans(path, source, &packages, drop_ins, &members, stored);
        (format!("{withheld:?}"), take_binding_free_index_count())
    };
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let parsed_verified = fold(&verified, None);
    let parsed_unverified = fold(&unverified, None);
    assert_ne!(
        parsed_verified.0, parsed_unverified.0,
        "premise: the drop-in answer decides this file's sites"
    );
    // The first fold stores the scan with the answer `true`.
    assert_eq!(fold(&verified, Some(&cache)), parsed_verified);
    assert_eq!(
        fold(&verified, Some(&cache)),
        (parsed_verified.0.clone(), 0)
    );
    // The answer is now `false`: the stored scan does not replay.
    assert_eq!(fold(&unverified, Some(&cache)), parsed_unverified);
    // That scan has its own entry (#11613), so the changed answer is served
    // its own result from now on.
    assert_eq!(
        fold(&unverified, Some(&cache)),
        (parsed_unverified.0.clone(), 0)
    );
    // An entry is written once, so the first answer still replays.
    assert_eq!(fold(&verified, Some(&cache)), (parsed_verified.0, 0));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
