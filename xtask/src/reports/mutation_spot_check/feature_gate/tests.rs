use super::*;

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n[features]\ndefault = [\"std\"]\nstd = []\nserde = [\"dep:serde\"]\nfull = [\"serde\"]\n";
const LIB: &str = "pub mod plain;\n#[cfg(feature = \"serde\")]\nmod wire;\n#[cfg(feature = \"std\")]\npub mod io;\n\n#[cfg(all(feature = \"serde\", unix))]\npub fn unix_only(a: u8) -> bool {\n    a > 1\n}\n\n#[cfg(not(feature = \"std\"))]\npub fn no_std(a: u8) -> bool {\n    a > 1\n}\n\n#[cfg(any(feature = \"serde\", unix))]\npub fn either(a: u8) -> bool {\n    a > 1\n}\n";

struct Checkout(PathBuf);

impl Checkout {
    fn new(name: &str, manifest: &str) -> Result<Self, String> {
        let root =
            std::env::temp_dir().join(format!("ripr-feature-gate-{name}-{}", std::process::id()));
        for (path, text) in [
            ("Cargo.toml", manifest),
            ("src/lib.rs", LIB),
            ("src/plain.rs", "pub fn f(a: u8) -> bool {\n    a > 1\n}\n"),
            ("src/io.rs", "pub fn f(a: u8) -> bool {\n    a > 1\n}\n"),
            (
                "src/wire.rs",
                "mod inner;\npub fn f(a: u8) -> bool {\n    a > 1\n}\n",
            ),
            (
                "src/wire/inner.rs",
                "pub fn f(a: u8) -> bool {\n    a > 1\n}\n",
            ),
        ] {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            fs::write(path, text).map_err(|error| error.to_string())?;
        }
        Ok(Self(root))
    }

    /// The gate of each `(file, line)` under a run with `arguments`.
    fn gates(&self, arguments: &[&str], summary: &str) -> Vec<Option<String>> {
        const PLACES: [(&str, u64); 7] = [
            ("src/plain.rs", 2),
            ("src/io.rs", 2),
            ("src/wire.rs", 3),
            ("src/wire/inner.rs", 2),
            ("src/lib.rs", 9),
            ("src/lib.rs", 14),
            ("src/lib.rs", 19),
        ];
        let name = |(file, line): (&str, u64)| format!("{file}:{line}:7: replace > with <");
        let mutants = PLACES.map(|(file, line)| {
            json!({"name": name((file, line)), "file": file, "span": {"start": {"line": line, "column": 7}}})
        });
        let outcomes = PLACES.map(|place| {
            json!({"scenario": {"Mutant": {"name": name(place)}}, "summary": summary,
                   "phase_results": [{"phase": "Build", "argv": arguments}]})
        });
        let disabled = disabled_mutants(&self.0, &json!(mutants), &json!({"outcomes": outcomes}));
        PLACES
            .iter()
            .map(|place| disabled.get(&name(*place)).cloned())
            .collect()
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn some(text: &str) -> Option<String> {
    Some(text.to_string())
}

#[test]
fn a_disabled_feature_excludes_the_code_and_the_files_it_gates() -> Result<(), String> {
    let checkout = Checkout::new("default", MANIFEST)?;
    let serde = "feature = \"serde\"";
    assert_eq!(
        checkout.gates(&["cargo", "test", "--package=demo@0.1.0"], "MissedMutant"),
        [
            None,
            None,
            some(serde),
            some(serde),
            some("all(feature = \"serde\", unix)"),
            some("not(feature = \"std\")"),
            None,
        ]
    );
    Ok(())
}

#[test]
fn the_recorded_command_decides_which_features_are_on() -> Result<(), String> {
    let checkout = Checkout::new("command", MANIFEST)?;
    let gated = |arguments: &[&str]| {
        let mut all = vec!["cargo", "test", "--package=demo@0.1.0"];
        all.extend(arguments);
        checkout
            .gates(&all, "MissedMutant")
            .iter()
            .map(Option::is_some)
            .collect::<Vec<_>>()
    };
    let no = false;
    // `full` turns `serde` on; `std` stays on through `default`.
    for features in [&["--features=full"][..], &["--features", "demo/serde"][..]] {
        assert_eq!(gated(features), [no, no, no, no, no, true, no]);
    }
    assert_eq!(
        gated(&["--no-default-features"]),
        [no, true, true, true, true, no, no]
    );
    // Everything is on, or the set is not readable: nothing is excluded.
    for unread in [
        "--all-features",
        "--workspace",
        "--package=other",
        "-Fserde",
    ] {
        assert_eq!(gated(&[unread]), [no; 7], "{unread}");
    }
    Ok(())
}

#[test]
fn a_dev_dependency_that_may_turn_the_feature_on_keeps_the_outcome() -> Result<(), String> {
    for (name, dependency) in [
        ("self", "demo = { path = \".\", features = [\"serde\"] }"),
        ("workspace", "helper = { workspace = true }"),
    ] {
        let checkout = Checkout::new(
            name,
            &format!("{MANIFEST}[dev-dependencies]\n{dependency}\n"),
        )?;
        let gates = checkout.gates(&["cargo", "test"], "MissedMutant");
        assert!(gates.iter().all(Option::is_none), "{name}: {gates:?}");
    }
    let checkout = Checkout::new(
        "registry",
        &format!("{MANIFEST}[dev-dependencies]\nserde_json = \"1\"\n"),
    )?;
    let gates = checkout.gates(&["cargo", "test"], "MissedMutant");
    assert!(gates.iter().any(Option::is_some), "{gates:?}");
    Ok(())
}

#[test]
fn only_a_missed_mutant_is_reclassified() -> Result<(), String> {
    let checkout = Checkout::new("caught", MANIFEST)?;
    let gates = checkout.gates(&["cargo", "test"], "CaughtMutant");
    assert!(gates.iter().all(Option::is_none), "{gates:?}");

    let disabled = BTreeMap::from([("m".to_string(), "feature = \"serde\"".to_string())]);
    let mut outcomes = json!({"outcomes": [
        {"scenario": {"Mutant": {"name": "m"}}, "summary": "MissedMutant"},
        {"scenario": {"Mutant": {"name": "n"}}, "summary": "MissedMutant"},
    ]});
    mark_outcomes(&mut outcomes, &disabled);
    assert_eq!(outcomes["outcomes"][0]["summary"], FEATURE_DISABLED);
    assert_eq!(outcomes["outcomes"][1]["summary"], "MissedMutant");
    assert_eq!(
        summary(&disabled),
        json!({"count": 1, "by_cfg": {"feature = \"serde\"": 1}})
    );
    Ok(())
}
