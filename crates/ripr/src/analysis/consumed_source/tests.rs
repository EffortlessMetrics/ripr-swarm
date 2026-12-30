#![cfg(not(ripr_lib_test_skip = "analysis::consumed_source"))]
use super::*;

/// #11444: a refusal names the changed file with `/` separators on every
/// host (a Windows path arrives with `\`).
#[test]
fn refusal_reasons_name_paths_with_forward_slashes() {
    let path = || PathBuf::from("src\\lib.rs");
    for refusal in [
        CustodyRefusal::FindingsUnobserved(path()),
        CustodyRefusal::InventoryUnobserved(path()),
        CustodyRefusal::Moved(path()),
    ] {
        let text = refusal.describe();
        assert!(text.contains("`src/lib.rs`"), "{text}");
        assert!(!text.contains('\\'), "{text}");
    }
}

#[test]
fn raw_encoding_and_conflicting_observations_remain_distinct() -> Result<(), String> {
    let path = Path::new("src/lib.rs");
    let mut sources = ConsumedRustSources::default();
    let raw = b"\xef\xbb\xbfpub fn f() {}\r\n\xff";
    sources.record(path, Some(raw));
    let expected = format!("{:x}", Sha256::digest(raw));
    if sources.digest(path).as_ref() != Some(&expected) {
        return Err("raw BOM, CRLF and invalid UTF-8 bytes were not retained".into());
    }
    sources.record(path, Some(raw));
    if sources.digest(path).as_ref() != Some(&expected) {
        return Err("identical repeated input became conflicting".into());
    }
    sources.record(path, Some(b"pub fn f() {}\n"));
    sources.record(path, Some(raw));
    if sources.digest(path).is_some() {
        return Err("conflicting observation regained authority".into());
    }
    Ok(())
}

#[test]
fn first_drift_flags_changed_or_unreadable_captured_paths_only() -> Result<(), String> {
    let lib = Path::new("src/lib.rs");
    let other = Path::new("src/other.rs");
    let mut sources = ConsumedRustSources::default();
    sources.record(lib, Some(b"fn a() {}\n"));
    sources.record(Path::new("src/unavailable.rs"), None);
    let same = |_: &Path| Some(b"fn a() {}\n".to_vec());
    if sources.first_drift([lib], same).is_some() {
        return Err("identical bytes must not drift".into());
    }
    let edited = |_: &Path| Some(b"fn a() { 1; }\n".to_vec());
    if sources.first_drift([lib], edited) != Some(CustodyRefusal::Drifted(lib.to_path_buf())) {
        return Err("changed bytes must drift naming the path".into());
    }
    if sources.first_drift([lib], |_: &Path| None)
        != Some(CustodyRefusal::Drifted(lib.to_path_buf()))
    {
        return Err("an unreadable captured path must drift".into());
    }
    // Paths without a captured commitment make no claim and cannot drift.
    let unreadable = |_: &Path| None;
    if sources
        .first_drift([other, Path::new("src/unavailable.rs")], unreadable)
        .is_some()
    {
        return Err("an uncommitted path must not drift".into());
    }
    Ok(())
}

#[test]
fn missing_unknown_and_outside_paths_cannot_mint_commitments() -> Result<(), String> {
    let path = Path::new("src/lib.rs");
    let mut sources = ConsumedRustSources::default();
    sources.record(path, None);
    sources.record(path, Some(b"later bytes"));
    sources.record(Path::new("../outside.rs"), Some(b"outside"));
    for candidate in [
        path,
        Path::new("unknown.rs"),
        Path::new("../outside.rs"),
        Path::new("/outside.rs"),
        Path::new(""),
    ] {
        if sources.digest(candidate).is_some() {
            return Err(format!(
                "unavailable input acquired authority: {}",
                candidate.display()
            ));
        }
    }
    Ok(())
}
fn carrier(entries: &[(&str, Option<&[u8]>)]) -> ConsumedRustSources {
    let mut sources = ConsumedRustSources::default();
    for (path, bytes) in entries {
        sources.record(Path::new(path), *bytes);
    }
    sources
}

#[test]
fn agreement_requires_every_findings_path_to_match_and_binds_the_inventory_context()
-> Result<(), String> {
    let findings = carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", Some(b"t"))]);
    let inventory = carrier(&[
        ("src/lib.rs", Some(b"a")),
        ("tests/t.rs", Some(b"t")),
        ("src/other.rs", Some(b"o")),
    ]);
    let agreed = ConsumedRustSources::establish_agreement(&findings, &inventory)
        .map_err(|refusal| refusal.describe())?;
    // Deterministic and independent of observation order.
    let reordered = carrier(&[
        ("src/other.rs", Some(b"o")),
        ("tests/t.rs", Some(b"t")),
        ("src/lib.rs", Some(b"a")),
    ]);
    let again = ConsumedRustSources::establish_agreement(&findings, &reordered)
        .map_err(|refusal| refusal.describe())?;
    if agreed != again {
        return Err("the commitment must not depend on observation order".into());
    }
    // Equal-result movement: an inventory-only helper changes the
    // commitment although every findings path still agrees.
    let moved_helper = carrier(&[
        ("src/lib.rs", Some(b"a")),
        ("tests/t.rs", Some(b"t")),
        ("src/other.rs", Some(b"o2")),
    ]);
    let helper = ConsumedRustSources::establish_agreement(&findings, &moved_helper)
        .map_err(|refusal| refusal.describe())?;
    if helper == agreed {
        return Err("a changed consumed helper must change the commitment".into());
    }
    // A path rename with identical bytes is a different context.
    let renamed = carrier(&[
        ("src/lib.rs", Some(b"a")),
        ("tests/t.rs", Some(b"t")),
        ("src/renamed.rs", Some(b"o")),
    ]);
    let renamed = ConsumedRustSources::establish_agreement(&findings, &renamed)
        .map_err(|refusal| refusal.describe())?;
    if renamed == agreed {
        return Err("the commitment must bind paths, not only byte multisets".into());
    }
    Ok(())
}

#[test]
fn agreement_refuses_moved_missing_unobserved_and_empty_observations() -> Result<(), String> {
    let findings = carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", Some(b"t"))]);
    let refusal_is = |inventory: &ConsumedRustSources,
                      findings: &ConsumedRustSources,
                      want: CustodyRefusal,
                      case: &str|
     -> Result<(), String> {
        match ConsumedRustSources::establish_agreement(findings, inventory) {
            Err(got) if got == want => Ok(()),
            other => Err(format!("{case}: expected {want:?}, got {other:?}")),
        }
    };
    refusal_is(
        &carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", Some(b"t2"))]),
        &findings,
        CustodyRefusal::Moved(PathBuf::from("tests/t.rs")),
        "moved test bytes",
    )?;
    refusal_is(
        &carrier(&[("src/lib.rs", Some(b"a"))]),
        &findings,
        CustodyRefusal::InventoryUnobserved(PathBuf::from("tests/t.rs")),
        "a path the inventory never observed",
    )?;
    refusal_is(
        &carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", None)]),
        &findings,
        CustodyRefusal::InventoryUnobserved(PathBuf::from("tests/t.rs")),
        "an unavailable inventory observation",
    )?;
    let mut conflicting = carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", Some(b"t"))]);
    conflicting.record(Path::new("tests/t.rs"), Some(b"other"));
    refusal_is(
        &conflicting,
        &findings,
        CustodyRefusal::InventoryUnobserved(PathBuf::from("tests/t.rs")),
        "a conflicting inventory observation",
    )?;
    // An uncaptured inventory entry outside the findings still refuses:
    // the card side read it and cannot vouch for it.
    refusal_is(
        &carrier(&[
            ("src/lib.rs", Some(b"a")),
            ("tests/t.rs", Some(b"t")),
            ("src/gone.rs", None),
        ]),
        &findings,
        CustodyRefusal::InventoryUnobserved(PathBuf::from("src/gone.rs")),
        "an unavailable inventory-only observation",
    )?;
    // An escaped or absolute key is not recordable, so it is unobserved.
    let escaped = carrier(&[("src/lib.rs", Some(b"a")), ("../t.rs", Some(b"t"))]);
    refusal_is(
        &escaped,
        &carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", Some(b"t"))]),
        CustodyRefusal::InventoryUnobserved(PathBuf::from("tests/t.rs")),
        "an out-of-root inventory key",
    )?;
    refusal_is(
        &carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", Some(b"t"))]),
        &carrier(&[("src/lib.rs", None), ("tests/t.rs", Some(b"t"))]),
        CustodyRefusal::FindingsUnobserved(PathBuf::from("src/lib.rs")),
        "an unavailable findings observation",
    )?;
    refusal_is(
        &carrier(&[("src/lib.rs", Some(b"a"))]),
        &ConsumedRustSources::default(),
        CustodyRefusal::FindingsObservedNothing,
        "an empty findings carrier",
    )?;
    // A non-normal key is recorded as an uncaptured observation, so it
    // refuses on either side instead of being dropped.
    refusal_is(
        &carrier(&[
            ("src/lib.rs", Some(b"a")),
            ("tests/t.rs", Some(b"t")),
            ("../escaped.rs", Some(b"x")),
        ]),
        &findings,
        CustodyRefusal::InventoryUnobserved(PathBuf::from("../escaped.rs")),
        "a recorded out-of-root inventory key",
    )?;
    refusal_is(
        &findings,
        &carrier(&[("src/lib.rs", Some(b"a")), ("/abs/t.rs", Some(b"t"))]),
        CustodyRefusal::FindingsUnobserved(PathBuf::from("/abs/t.rs")),
        "a recorded absolute findings key",
    )?;
    // Absorbing a conflicting carrier never regains authority.
    let mut folded = carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", Some(b"t"))]);
    folded.absorb(carrier(&[("tests/t.rs", Some(b"other"))]));
    refusal_is(
        &carrier(&[("src/lib.rs", Some(b"a")), ("tests/t.rs", Some(b"t"))]),
        &folded,
        CustodyRefusal::FindingsUnobserved(PathBuf::from("tests/t.rs")),
        "a conflicting findings observation",
    )?;
    Ok(())
}

/// A file read only for its gates is an input the findings rest on: drift,
/// a deleted parent directory and agreement all see it. It is not an analyzed
/// source, so it has no digest to open a document on (#15037).
#[test]
fn a_gate_read_is_an_input_but_not_an_analyzed_source() {
    let lib = Path::new("src/lib.rs");
    let gate = Path::new("src/nested/gate.rs");
    let bytes: &[u8] = b"#[cfg(test)]\npub use crate::fake::stub as ready;\n";
    let mut findings = carrier(&[("src/lib.rs", Some(b"mod nested;\n"))]);
    findings.record_gate_read(gate, Some(bytes));
    assert_eq!(findings.digest(gate), None);
    assert!(findings.digest(lib).is_some());
    assert!(findings.is_captured_input(gate) && findings.is_captured_input(lib));
    assert!(findings.any_captured_below(Path::new("src/nested")));
    let mut absorbed = ConsumedRustSources::default();
    absorbed.absorb(findings.clone());
    for sources in [&findings, &absorbed] {
        assert_eq!(sources.first_drift([gate], |_| Some(bytes.to_vec())), None);
        assert_eq!(
            sources.first_drift([gate], |_| Some(b"edited".to_vec())),
            Some(CustodyRefusal::Drifted(gate.to_path_buf()))
        );
    }
    let inventory = |gate_bytes| {
        carrier(&[
            ("src/lib.rs", Some(b"mod nested;\n")),
            ("src/nested/gate.rs", gate_bytes),
        ])
    };
    let agreement =
        |inventory| ConsumedRustSources::establish_agreement(&findings, &inventory).err();
    assert_eq!(agreement(inventory(Some(bytes))), None);
    assert_eq!(
        agreement(inventory(Some(b"edited"))),
        Some(CustodyRefusal::Moved(gate.to_path_buf()))
    );
}
