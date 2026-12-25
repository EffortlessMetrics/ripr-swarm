//! #20056: a related test file that declares its own item named like the
//! scrutinee's enum (`type Kind = Other;`, `struct Kind;`) can give it an
//! associated `const Beta`, so the test's `Kind::Beta` is a constant, not the
//! owner's variant. Arm selection must not read that input as selecting the
//! changed `Kind::Beta` arm.
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const FIXTURE: &str = "../../fixtures/rust_match_arm_test_type_alias_constant";

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `Kind::Beta` arm with `test` as `tests/t.rs`.
fn arm_class(test: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = Scratch(std::env::temp_dir().join(format!(
        "ripr-matcharm-test-type-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    std::fs::create_dir_all(root.0.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.0.join("tests")).map_err(|e| e.to_string())?;
    for path in ["Cargo.toml", "src/lib.rs"] {
        std::fs::copy(fixture.join("input").join(path), root.0.join(path))
            .map_err(|e| format!("{path}: {e}"))?;
    }
    std::fs::write(root.0.join("tests/t.rs"), test).map_err(|e| e.to_string())?;
    let output = check_workspace(CheckInput {
        root: root.0.clone(),
        diff_file: Some(fixture.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let [arm] = output
        .findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::MatchArm)
        .collect::<Vec<_>>()[..]
    else {
        return Err(format!("one changed arm expected: {:?}", output.findings));
    };
    if arm.probe.location.line != 10 {
        return Err(format!("the changed arm is line 10: {arm:?}"));
    }
    Ok(arm.class.clone())
}

#[test]
fn a_test_side_type_named_like_the_enum_does_not_select_the_changed_arm() -> Result<(), String> {
    let alias = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(FIXTURE)
            .join("input/tests/t.rs"),
    )
    .map_err(|e| e.to_string())?;
    assert!(alias.contains("type Kind = Other;"), "{alias}");
    let structure = "use app::weight;\nstruct Kind;\nimpl Kind {\n    const Beta: app::Kind = app::Kind::Alpha;\n}\n#[test]\nfn t() {\n    assert_eq!(weight(&Kind::Beta), 1);\n}\n";
    let renamed = "use app::weight;\nuse self::other::Other as Kind;\nmod other {\n    pub struct Other;\n    impl Other {\n        pub const Beta: app::Kind = app::Kind::Alpha;\n    }\n}\n#[test]\nfn t() {\n    assert_eq!(weight(&Kind::Beta), 1);\n}\n";
    for (case, test) in [
        ("alias", alias.as_str()),
        ("struct", structure),
        ("renamed import", renamed),
    ] {
        let class = arm_class(test)?;
        if class == ExposureClass::Exposed {
            return Err(format!(
                "{case}: the test's Kind::Beta is a constant: {class:?}"
            ));
        }
    }
    Ok(())
}

/// Controls: a test that imports the owner's `Kind` still selects the arm.
#[test]
fn the_owners_own_kind_still_selects_the_changed_arm() -> Result<(), String> {
    let pinned =
        "use app::{weight, Kind};\n#[test]\nfn t() {\n    assert_eq!(weight(&Kind::Beta), 5);\n}\n";
    assert_eq!(arm_class(pinned)?, ExposureClass::Exposed);
    Ok(())
}
