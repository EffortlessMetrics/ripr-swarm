#![cfg(not(ripr_lib_test_skip = "analysis::go_package"))]
//! #6509. Receipts are compared after a fresh project selection.
use super::super::selection::{Limits, SourceAdmission, SourcePolicy, Workspace};
use super::{
    BuildContext, ConsumedEnrichment, FactInputs, ReceiptError, observe_snapshot, receipt,
    receipt_for_analyzer,
};
use std::collections::{BTreeMap, BTreeSet};

const LIMITS: Limits = Limits {
    entries: 64,
    bytes: 16_384,
    packages: 8,
};
const SYNTAX: FactInputs<'static> = FactInputs {
    generation: "fixture.package-facts.v1",
    build: None,
    enrichment: None,
};

struct Header(&'static str);
impl SourcePolicy for Header {
    fn generation(&self) -> &str {
        self.0
    }
    fn header(&self, _: &str, bytes: &[u8]) -> SourceAdmission {
        // Known declaration spans in this fixture. Never infer a package from a filename.
        let name = match bytes {
            b"package calc\n" => Some(8..12),
            b"package calc_test\n" => Some(8..17),
            _ => None,
        };
        SourceAdmission::Parsed(name)
    }
    fn selected(&self, _: &str, _: &[u8], ordinary: Option<&str>) -> bool {
        ordinary == Some("calc")
    }
}

fn layout() -> BTreeMap<String, Vec<u8>> {
    [
        ("go.work", "go 1.22\nuse ./m\n"),
        ("m/go.mod", "module example.test/a\n"),
        ("m/calc.go", "package calc\n"),
        ("m/calc_test.go", "package calc_test\n"),
    ]
    .into_iter()
    .map(|(p, b)| (p.to_owned(), b.as_bytes().to_vec()))
    .collect()
}

#[test]
fn selected_context_and_consumed_enrichment_partition_the_same_project() -> Result<(), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let files = layout();
    let policy = Header("fixture.header.v1");
    let observe = |inputs, policy: &Header| {
        observe_snapshot(
            tmp.path(),
            &files,
            "m/go.mod",
            Workspace::RootFile,
            LIMITS,
            policy,
            inputs,
        )
        .map_err(|e| format!("{e:?}"))
    };
    let (selected, original) = observe(SYNTAX, &policy)?;
    assert_eq!(selected.packages, ["."]);
    assert!(original.is_current(original.cache_key().as_bytes()));
    assert!(!original.is_current(original.portable_key().as_bytes()));
    let (_, relocated) = observe_snapshot(
        &tmp.path().join("relocated"),
        &files,
        "m/go.mod",
        Workspace::RootFile,
        LIMITS,
        &policy,
        SYNTAX,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(relocated.portable_key(), original.portable_key());
    assert!(!relocated.is_current(original.cache_key().as_bytes()));
    let plain_tags = BTreeSet::new();
    let cgo_tags = BTreeSet::from(["cgo".to_owned()]);
    let other_tags = BTreeSet::from(["integration".to_owned()]);
    let linux = BuildContext {
        goos: "linux",
        goarch: "amd64",
        tags: &plain_tags,
        cgo_enabled: None,
    };
    let mut keys = BTreeSet::from([original.cache_key().to_owned()]);
    for build in [
        linux,
        BuildContext {
            cgo_enabled: Some(false),
            ..linux
        },
        BuildContext {
            cgo_enabled: Some(true),
            ..linux
        },
        BuildContext {
            goos: "darwin",
            ..linux
        },
        BuildContext {
            goarch: "arm64",
            ..linux
        },
        BuildContext {
            tags: &cgo_tags,
            ..linux
        },
        BuildContext {
            tags: &other_tags,
            ..linux
        },
    ] {
        let (selection, receipt) = observe(
            FactInputs {
                build: Some(build),
                ..SYNTAX
            },
            &policy,
        )?;
        assert_eq!(selection.currentness, selected.currentness);
        assert!(keys.insert(receipt.cache_key().to_owned()));
    }
    for enrichment in [
        ConsumedEnrichment::Complete([1; 32]),
        ConsumedEnrichment::Partial([1; 32]),
        ConsumedEnrichment::Complete([2; 32]),
    ] {
        let (_, receipt) = observe(
            FactInputs {
                enrichment: Some(enrichment),
                ..SYNTAX
            },
            &policy,
        )?;
        assert!(keys.insert(receipt.cache_key().to_owned()));
    }
    let (_, next_fact) = observe(
        FactInputs {
            generation: "fixture.package-facts.v2",
            ..SYNTAX
        },
        &policy,
    )?;
    let (_, next_parser) = observe(SYNTAX, &Header("fixture.header.v2"))?;
    assert!(keys.insert(next_fact.cache_key().to_owned()));
    assert!(keys.insert(next_parser.cache_key().to_owned()));
    assert_eq!(original, observe(SYNTAX, &policy)?.1);
    for inputs in [
        FactInputs {
            generation: "",
            ..SYNTAX
        },
        FactInputs {
            build: Some(BuildContext {
                goarch: "",
                ..linux
            }),
            ..SYNTAX
        },
    ] {
        assert!(matches!(
            observe_snapshot(
                tmp.path(),
                &files,
                "m/go.mod",
                Workspace::RootFile,
                LIMITS,
                &policy,
                inputs
            ),
            Err(ReceiptError::MissingIdentity)
        ));
    }
    Ok(())
}

#[test]
fn concrete_key_binds_the_analyzer_identity() -> Result<(), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (selection, observed) = observe_snapshot(
        tmp.path(),
        &layout(),
        "m/go.mod",
        Workspace::RootFile,
        LIMITS,
        &Header("fixture.header.v1"),
        SYNTAX,
    )
    .map_err(|e| format!("{e:?}"))?;
    let keyed = |analyzer: &str| {
        receipt_for_analyzer(&selection, SYNTAX, analyzer).map_err(|e| format!("{e:?}"))
    };
    let first = keyed("analyzer-a")?;
    let second = keyed("analyzer-b")?;
    assert_eq!(first.portable_key(), second.portable_key());
    assert!(!second.is_current(first.cache_key().as_bytes()));
    // The production path passes this build's identity, not some other value.
    let current = keyed(crate::build_identity::cache_identity())?;
    assert_eq!(observed, current);
    assert_eq!(receipt(&selection, SYNTAX), Ok(current));
    Ok(())
}

#[test]
fn entry_and_byte_budgets_partition_the_same_selection() -> Result<(), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let files = layout();
    let observe = |limits| {
        observe_snapshot(
            tmp.path(),
            &files,
            "m/go.mod",
            Workspace::RootFile,
            limits,
            &Header("fixture.header.v1"),
            SYNTAX,
        )
        .map_err(|e| format!("{e:?}"))
    };
    let (selected, original) = observe(LIMITS)?;
    for limits in [
        Limits {
            entries: LIMITS.entries + 1,
            ..LIMITS
        },
        Limits {
            bytes: LIMITS.bytes + 1,
            ..LIMITS
        },
    ] {
        let (selection, other) = observe(limits)?;
        // The selection digest does not move, so only the receipt can tell them apart.
        assert_eq!(selection.currentness, selected.currentness);
        assert_ne!(original.portable_key(), other.portable_key());
        assert!(!other.is_current(original.cache_key().as_bytes()));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn worktree_receipts_require_the_same_root_and_current_inputs()
-> Result<(), Box<dyn std::error::Error>> {
    use super::observe_worktree;
    use std::{fs, path::Path};
    let tmp = tempfile::tempdir()?;
    let first = tmp.path().join("first");
    let moved = tmp.path().join("relocated");
    let policy = Header("fixture.header.v1");
    for root in [&first, &moved] {
        fs::create_dir_all(root.join("m"))?;
        for (path, bytes) in layout() {
            fs::write(root.join(path), bytes)?;
        }
    }
    let observe = |root: &Path| {
        observe_worktree(
            root,
            "m/go.mod",
            Workspace::RootFile,
            LIMITS,
            &policy,
            SYNTAX,
        )
        .map_err(|e| format!("{e:?}"))
    };
    let (selection, recorded) = observe(&first)?;
    assert_eq!(selection.packages, ["."]);
    let saved = tmp.path().join("receipt");
    fs::write(&saved, recorded.cache_key())?;
    let (warm, current) = observe(&first)?;
    assert_eq!(selection, warm);
    let saved_bytes = fs::read(&saved)?;
    assert!(current.is_current(&saved_bytes));
    for invalid in [
        b"old-schema".as_slice(),
        recorded.portable_key().as_bytes(),
        &saved_bytes[..saved_bytes.len() - 1],
    ] {
        assert!(!current.is_current(invalid));
    }
    let mut trailing = saved_bytes.clone();
    trailing.push(0);
    assert!(!current.is_current(&trailing));
    let mut corrupt = saved_bytes.clone();
    corrupt[10] ^= 1;
    assert!(!current.is_current(&corrupt));
    let (relocated, other) = observe(&moved)?;
    assert_eq!(selection.packages, relocated.packages);
    assert_eq!(recorded.portable_key(), other.portable_key());
    assert!(!other.is_current(&saved_bytes));
    for (path, changed) in [
        ("m/go.mod", "module example.test/b\n"),
        ("go.work", "go 1.22\nuse ./m\n// changed\n"),
        ("m/calc_test.go", "package calc\n"),
    ] {
        let path = first.join(path);
        let original = fs::read(&path)?;
        fs::write(&path, changed)?;
        let (_, new) = observe(&first)?;
        assert_ne!(recorded.portable_key(), new.portable_key());
        assert!(!new.is_current(&saved_bytes));
        fs::write(path, original)?;
    }
    fs::rename(first.join("m/calc.go"), first.join("m/moved.go"))?;
    assert_ne!(recorded, observe(&first)?.1);
    fs::rename(first.join("m/moved.go"), first.join("m/calc.go"))?;
    assert_eq!(recorded, observe(&first)?.1);
    fs::remove_file(first.join("m/go.mod"))?;
    assert!(matches!(
        observe_worktree(
            &first,
            "m/go.mod",
            Workspace::RootFile,
            LIMITS,
            &policy,
            SYNTAX
        ),
        Err(ReceiptError::Selection(_))
    ));
    Ok(())
}
