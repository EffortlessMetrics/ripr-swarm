//! #23710. RIPR-SPEC-0309, RIPR-SPEC-0153, RIPR-SPEC-0005 and RIPR-SPEC-0122.
//! Cargo resolves an ordinary module under a source root even when
//! its directory name is also used by a build tool. Check the exact finding,
//! its test and the inventory independently of the directory classifier.
use ripr::{
    CheckInput, Mode, OutputFormat, check_workspace_with_config, config::RiprConfig, render_check,
};
use serde_json::{Value, json};
use std::path::Path;
use tempfile::TempDir;

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n";
const BEFORE: &str = "pub fn rate(n: u32) -> u32 { if n > 5 { 1 } else { 0 } }";
const AFTER: &str = "pub fn rate(n: u32) -> u32 { if n >= 5 { 1 } else { 0 } }";
const NAMES: &[&str] = &[
    "goal",
    "fixtures",
    "node_modules",
    "examples",
    "benches",
    "out",
    "gen",
    "generated",
];

fn test(call: &str) -> String {
    format!(
        "#[test]\nfn pins() {{\n    assert_eq!({call}(5), 0);\n    assert_eq!({call}(9), 1);\n}}\n"
    )
}

fn patch(file: &str, line: usize) -> String {
    format!(
        "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -{line} +{line} @@\n-{BEFORE}\n+{AFTER}\n"
    )
}

struct Fixture {
    dir: TempDir,
    config: RiprConfig,
}
impl Fixture {
    fn new() -> Result<Self, String> {
        let fixture = Self {
            dir: tempfile::tempdir().map_err(|e| e.to_string())?,
            config: RiprConfig::default(),
        };
        fixture.manifest("")?;
        Ok(fixture)
    }

    fn write(&self, file: &str, source: &str) -> Result<(), String> {
        let path = self.dir.path().join(file);
        std::fs::create_dir_all(path.parent().ok_or("fixture parent")?)
            .map_err(|e| e.to_string())?;
        std::fs::write(path, source).map_err(|e| e.to_string())
    }

    fn manifest(&self, extra: &str) -> Result<(), String> {
        self.write("Cargo.toml", &format!("{MANIFEST}{extra}"))
    }

    fn plug(&self) -> Result<(), String> {
        self.write(
            "plug/Cargo.toml",
            "[package]\nname='plug'\nversion='0.1.0'\nedition='2021'\n[features]\non=[]\n",
        )?;
        self.write("plug/src/lib.rs", "")
    }

    fn changed_lib(&self, declarations: &str) -> Result<(), String> {
        self.write("src/lib.rs", &format!("{AFTER}\n{declarations}"))
    }

    fn check(&self, file: &str) -> Result<Value, String> {
        self.check_in(file, Mode::Ready)
    }

    fn check_in(&self, file: &str, mode: Mode) -> Result<Value, String> {
        let source =
            std::fs::read_to_string(self.dir.path().join(file)).map_err(|e| e.to_string())?;
        let line = source
            .lines()
            .position(|s| s == AFTER)
            .ok_or("missing boundary")?
            + 1;
        let output = self.analyze(&patch(file, line), mode)?;
        serde_json::from_str(&render_check(&output, &OutputFormat::Json)?)
            .map_err(|e| e.to_string())
    }

    fn analyze(&self, diff: &str, mode: Mode) -> Result<ripr::CheckOutput, String> {
        self.write("edit.diff", diff)?;
        check_workspace_with_config(
            CheckInput {
                root: self.dir.path().to_path_buf(),
                diff_file: Some(self.dir.path().join("edit.diff")),
                mode,
                format: OutputFormat::Json,
                include_unchanged_tests: true,
                ..CheckInput::default()
            },
            &self.config,
        )
    }

    fn exposed(&self, file: &str, evidence: &str) -> Result<(), String> {
        self.related(file, evidence, "exposed")
    }

    fn related(&self, file: &str, evidence: &str, classification: &str) -> Result<(), String> {
        self.related_in(file, evidence, classification, Mode::Ready)
    }

    fn related_in(
        &self,
        file: &str,
        evidence: &str,
        classification: &str,
        mode: Mode,
    ) -> Result<(), String> {
        let report = self.check_in(file, mode)?;
        let findings = report["findings"].as_array().ok_or("missing findings")?;
        assert_eq!(findings.len(), 1, "{file}: {}", report["analysis_outcome"]);
        let f = &findings[0];
        assert_eq!(f["classification"], classification, "{file}: {f}");
        assert_eq!(f["probe"]["family"], "predicate");
        let location = Path::new(f["probe"]["file"].as_str().ok_or("missing owner file")?);
        assert_eq!(
            location
                .strip_prefix(self.dir.path())
                .or_else(|_| location.strip_prefix("."))
                .unwrap_or(location),
            Path::new(file)
        );
        assert_eq!(f["probe"]["line"], 1);
        assert_eq!(f["probe"]["expression"], "n >= 5");
        assert_eq!(report["analysis_outcome"]["analysis_complete"], true);
        let tests = f["related_tests"].as_array().ok_or("missing tests")?;
        assert_eq!(tests.len(), 2, "{file}: {tests:?}");
        let source =
            std::fs::read_to_string(self.dir.path().join(evidence)).map_err(|e| e.to_string())?;
        let definition = source
            .lines()
            .position(|line| line.starts_with("fn pins()"))
            .ok_or("missing test definition")?
            + 1;
        let assertions: Vec<_> = source
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("assert_eq!("))
            .collect();
        assert_eq!(assertions.len(), 2);
        for (row, expected) in tests.iter().zip(assertions) {
            assert_eq!(row["file"], evidence, "{file}: {tests:?}");
            assert_eq!(row["name"], "pins");
            assert_eq!(row["line"], definition);
            assert_eq!(row["oracle_kind"], "exact_value");
            assert_eq!(row["relation_reason"], "direct_owner_call");
            assert_eq!(row["oracle"], expected, "{file}");
        }
        Ok(())
    }

    fn repo(&self) -> Result<Value, String> {
        let output = ripr::app::repo_seam_inventory_input(CheckInput {
            root: self.dir.path().to_path_buf(),
            format: OutputFormat::RepoExposureJson,
            ..CheckInput::default()
        });
        let report: Value =
            serde_json::from_str(&render_check(&output, &OutputFormat::RepoExposureJson)?)
                .map_err(|e| e.to_string())?;
        Ok(report)
    }

    fn check_proposal(&self, file: &str, allowed: bool) -> Result<(), String> {
        let private = AFTER.trim_start_matches("pub ");
        self.write(
            file,
            &format!("{private}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n}}\n"),
        )?;
        let report = self.repo()?;
        let seam = &report["seams"][0];
        assert_eq!(seam["file"], file);
        let expected = if allowed {
            json!({
                "file": file,
                "name": "rate_boundary_test",
                "reason": "use the producer-owned new-test target proposal",
            })
        } else {
            Value::Null
        };
        assert_eq!(
            seam["evidence_record"]["recommendation"]["recommended_test"], expected,
            "{file}"
        );
        Ok(())
    }

    fn inventory(&self) -> Result<Value, String> {
        Ok(self.repo()?["source_subject"]["corpus"]["analyzed_production_files"].clone())
    }
}

fn assert_registration(report: &Value, file: &str, live: bool) -> Result<(), String> {
    let rows = report["findings"][0]["related_tests"]
        .as_array()
        .ok_or("missing tests")?;
    assert_eq!(rows.len(), usize::from(live), "{file} {rows:?}");
    if live {
        assert_eq!(rows[0]["file"], file);
        assert_eq!(rows[0]["name"], "pins");
        assert_eq!(rows[0]["line"], 2);
        assert_eq!(rows[0]["relation_reason"], "direct_owner_call");
    }
    Ok(())
}

#[test]
fn a_declared_production_gap_leads_over_an_exposed_sibling() -> Result<(), String> {
    for name in NAMES.iter().copied().chain(["target"]) {
        let f = Fixture::new()?;
        let file = format!("src/{name}/mod.rs");
        let lib = format!("pub mod {name};\npub mod zzz;\n{}", test("zzz::second"));
        f.write("src/lib.rs", &lib)?;
        f.write(&file, AFTER)?;
        f.write("src/zzz.rs", &AFTER.replace("rate", "second"))?;
        let diff = patch(&file, 1) + &patch("src/zzz.rs", 1).replace("rate", "second");
        let output = f.analyze(&diff, Mode::Ready)?;
        // A later checkout cannot change this run's ranking.
        f.write("src/lib.rs", "pub mod zzz;\n")?;
        assert_eq!(output.findings.len(), 2, "{file}");
        for (path, class) in [
            (file.as_str(), ripr::ExposureClass::NoStaticPath),
            ("src/zzz.rs", ripr::ExposureClass::Exposed),
        ] {
            assert!(
                output
                    .findings
                    .iter()
                    .any(|row| row.probe.location.file.ends_with(path) && row.class == class),
                "{path}: {class:?}"
            );
        }
        let human = render_check(&output, &OutputFormat::Human)?;
        let lead = human
            .lines()
            .find(|line| line.trim_start().starts_with("File: "))
            .ok_or("missing lead")?;
        assert!(lead.ends_with(&format!("{file}:1")), "{file}: {lead}");
    }
    Ok(())
}

#[test]
fn changed_modules_and_nested_children_have_one_real_witness() -> Result<(), String> {
    for name in NAMES {
        for nested in [false, true] {
            let f = Fixture::new()?;
            let (module, file, call) = if nested {
                f.write("src/a/mod.rs", &format!("pub mod {name};\n"))?;
                f.write(&format!("src/a/{name}/mod.rs"), "pub mod x;\n")?;
                (
                    "a",
                    format!("src/a/{name}/x.rs"),
                    format!("crate::a::{name}::x::rate"),
                )
            } else {
                (
                    *name,
                    format!("src/{name}/mod.rs"),
                    format!("crate::{name}::rate"),
                )
            };
            f.write(
                "src/lib.rs",
                &format!(
                    "pub mod {module};\n#[cfg(test)]\nmod tests {{\n{}\n}}\n",
                    test(&call)
                ),
            )?;
            f.write(&file, AFTER)?;
            f.exposed(&file, "src/lib.rs")?;
            if !nested {
                let mut paths = vec!["src/lib.rs", &file];
                paths.sort();
                assert_eq!(f.inventory()?, json!(paths), "{file}");
            }
        }
    }
    Ok(())
}

#[test]
fn test_only_modules_are_evidence_and_generated_copies_are_not() -> Result<(), String> {
    for name in NAMES {
        let f = Fixture::new()?;
        let evidence = format!("src/{name}/mod.rs");
        f.changed_lib(&format!("#[cfg(test)]\nmod {name};\n"))?;
        f.write(&evidence, &test("crate::rate"))?;
        f.write(
            "target/debug/build/demo/out/copied.rs",
            &test("crate::rate"),
        )?;
        f.write("node_modules/demo/src/lib.rs", &test("crate::rate"))?;
        f.write("fixtures/copied/src/lib.rs", &test("crate::rate"))?;
        f.exposed("src/lib.rs", &evidence)?;
        if *name != "goal" {
            assert_eq!(f.inventory()?, json!(["src/lib.rs"]), "{evidence}");
        }
    }
    Ok(())
}

#[test]
fn declared_integration_modules_contribute_only_their_own_tests() -> Result<(), String> {
    for (tree, target, class) in [
        (
            "tests",
            "name = \"off\"\npath = \"tests/off.rs\"\ntest = false",
            "exposed",
        ),
        (
            "qa",
            "name = \"it\"\npath = \"qa/it.rs\"\ntest = true",
            "weakly_exposed",
        ),
    ] {
        for name in ["goal", "fixtures", "node_modules"] {
            let f = Fixture::new()?;
            let evidence = format!("{tree}/{name}/mod.rs");
            f.manifest(&format!("[[test]]\n{target}\n"))?;
            f.write("src/lib.rs", AFTER)?;
            if tree == "tests" {
                f.write("tests/off.rs", "")?;
            }
            f.write(&format!("{tree}/it.rs"), &format!("mod {name};\n"))?;
            f.write(&evidence, &test("demo::rate"))?;
            f.related("src/lib.rs", &evidence, class)?;
            assert_eq!(f.inventory()?, json!(["src/lib.rs"]));
        }
    }
    Ok(())
}

#[test]
fn package_narrowing_keeps_declared_tests_under_custom_roots() -> Result<(), String> {
    for name in ["goal", "examples", "benches"] {
        for tree in ["qa", "my_src"] {
            let f = Fixture::new()?;
            let (change, expected, call) = if tree == "qa" {
                f.manifest("[[test]]\nname=\"it\"\npath=\"qa/it.rs\"\n")?;
                f.write("src/lib.rs", AFTER)?;
                f.write("qa/it.rs", &format!("pub mod {name};\n"))?;
                ("src/lib.rs", "weakly_exposed", "demo::rate")
            } else {
                f.manifest("[lib]\npath=\"my_src/lib.rs\"\n")?;
                f.write(
                    "my_src/lib.rs",
                    &format!("{AFTER}\n#[cfg(test)]\nmod {name};\n"),
                )?;
                ("my_src/lib.rs", "exposed", "crate::rate")
            };
            let file = format!("{tree}/{name}/mod.rs");
            f.write(&file, &test(call))?;
            for mode in [Mode::Ready, Mode::Draft, Mode::Fast] {
                f.related_in(change, &file, expected, mode)?;
            }
        }
    }
    Ok(())
}

#[test]
fn a_repeated_target_name_cannot_move_a_member_boundary() -> Result<(), String> {
    for dir in ["examples", "benches"] {
        let f = Fixture::new()?;
        f.write(
            "Cargo.toml",
            "[workspace]\nmembers=['crate_a']\nresolver='2'\n",
        )?;
        f.write(
            "crate_a/Cargo.toml",
            &MANIFEST.replace(
                "[workspace]",
                &format!("auto{dir}=false\n[[test]]\nname='it'\npath='{dir}/it.rs'"),
            ),
        )?;
        f.write("crate_a/src/lib.rs", AFTER)?;
        f.write(&format!("crate_a/{dir}/it.rs"), "pub mod examples;\n")?;
        let file = format!("crate_a/{dir}/examples/mod.rs");
        f.write(&file, &test("demo::rate"))?;
        for mode in [Mode::Draft, Mode::Fast, Mode::Ready] {
            f.related_in("crate_a/src/lib.rs", &file, "exposed", mode)?;
        }
    }
    Ok(())
}

#[test]
fn a_changed_production_module_still_uses_the_packages_integration_tests() -> Result<(), String> {
    let f = Fixture::new()?;
    f.manifest("[lib]\npath='my_src/lib.rs'\ntest=false\n")?;
    f.write("my_src/lib.rs", "pub mod examples;\n")?;
    f.write("my_src/examples/mod.rs", AFTER)?;
    f.write("tests/it.rs", &test("demo::examples::rate"))?;
    for mode in [Mode::Draft, Mode::Fast, Mode::Ready] {
        f.related_in("my_src/examples/mod.rs", "tests/it.rs", "exposed", mode)?;
    }
    Ok(())
}

#[test]
fn package_narrowing_cannot_add_an_inactive_unchanged_helper() -> Result<(), String> {
    for name in ["examples", "benches"] {
        let f = Fixture::new()?;
        f.manifest("[lib]\npath='my_src/lib.rs'\n")?;
        f.write(
            "my_src/lib.rs",
            &format!(
                "{AFTER}\n#[test]\nfn unrelated() {{ assert_eq!(1+2,3); }}\n\
                 #[cfg(not(test))]\npub mod {name};\n"
            ),
        )?;
        f.write(&format!("my_src/{name}.rs"), "pub mod checks;\n")?;
        f.write(
            &format!("my_src/{name}/checks/mod.rs"),
            &test("crate::rate"),
        )?;
        for mode in [Mode::Draft, Mode::Fast] {
            let report = f.check_in("my_src/lib.rs", mode)?;
            let findings = report["findings"].as_array().ok_or("missing findings")?;
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0]["classification"], "static_unknown");
            let rows = findings[0]["related_tests"]
                .as_array()
                .ok_or("missing test rows")?;
            assert_eq!(rows.len(), 1, "{name}: {rows:?}");
            assert_eq!(rows[0]["file"], "my_src/lib.rs");
            assert_eq!(rows[0]["name"], "unrelated");
            assert_eq!(rows[0]["line"], 3);
            assert_eq!(rows[0]["oracle_kind"], "unknown");
            assert_eq!(rows[0]["relation_reason"], "same_test_file");
        }
    }
    Ok(())
}

#[test]
fn declared_source_roots_and_build_markers_recover_only_named_files() -> Result<(), String> {
    for (lib, name) in [
        ("my_src/lib.rs", "fixtures"),
        ("my_src/lib.rs", "node_modules"),
        ("my_src/lib.rs", "examples"),
        ("my_src/lib.rs", "benches"),
        ("lib.rs", "target"),
        ("src/lib.rs", "target"),
    ] {
        let f = Fixture::new()?;
        f.manifest(&format!("[lib]\npath = \"{lib}\"\n"))?;
        f.write(
            lib,
            &format!(
                "pub mod {name};\n#[cfg(test)]\nmod tests {{\n{}\n}}\n",
                test(&format!("crate::{name}::rate"))
            ),
        )?;
        let dir = Path::new(lib)
            .parent()
            .ok_or("library parent")?
            .join(name)
            .to_string_lossy()
            .replace('\\', "/");
        let file = format!("{dir}/mod.rs");
        f.write(&file, AFTER)?;
        if name == "target" {
            f.write(&format!("{dir}/CACHEDIR.TAG"), "Cargo build directory")?;
            f.write(
                &format!("{dir}/debug/build/x/out/gen.rs"),
                &test("crate::target::rate"),
            )?;
            f.write(&format!("{dir}/package/demo/src/lib.rs"), AFTER)?;
        }
        f.exposed(&file, lib)?;
        let mut paths = vec![lib, &file];
        paths.sort();
        assert_eq!(f.inventory()?, json!(paths), "{file}");
    }
    Ok(())
}

#[test]
fn a_declared_module_preserves_the_producers_inline_test_target() -> Result<(), String> {
    for (dir, name) in [
        ("src", "goal"),
        ("src", "fixtures"),
        ("src", "node_modules"),
        ("my_src", "target"),
    ] {
        let f = Fixture::new()?;
        f.manifest(&format!("[lib]\npath = \"{dir}/lib.rs\"\n"))?;
        f.write(&format!("{dir}/lib.rs"), &format!("pub mod {name};\n"))?;
        let file = format!("{dir}/{name}/mod.rs");
        f.check_proposal(&file, true)?;
    }
    Ok(())
}

#[test]
fn explicit_cargo_targets_keep_their_evidence_roles() -> Result<(), String> {
    for (kind, name) in [
        ("bench", "benches"),
        ("example", "examples"),
        ("test", "fixtures"),
    ] {
        let f = Fixture::new()?;
        let file = format!("src/{name}/mod.rs");
        f.manifest(&format!(
            "[[{kind}]]\nname = \"extra\"\npath = \"src/{name}/../{name}/mod.rs\"\n"
        ))?;
        f.write("src/lib.rs", &format!("pub mod {name};\n"))?;
        f.write(&file, &format!("{AFTER}\nfn main() {{}}\n"))?;
        assert_eq!(f.check(&file)?["findings"], json!([]), "{kind}");
        assert_eq!(f.inventory()?, json!(["src/lib.rs"]), "{kind}");
    }
    Ok(())
}

#[test]
fn generated_names_and_parents_cannot_grant_source_exceptions() -> Result<(), String> {
    for (header, module) in [
        ("// @generated\n", "child"),
        ("", "bindings"),
        ("", "schema"),
        ("", "generated"),
        ("", "generated_http"),
        ("", "http_generated"),
    ] {
        let f = Fixture::new()?;
        f.write("src/lib.rs", "pub mod out;\n")?;
        f.write("src/out/mod.rs", &format!("{header}pub mod {module};\n"))?;
        let file = format!("src/out/{module}.rs");
        f.write(&file, AFTER)?;
        assert_eq!(f.check(&file)?["findings"], json!([]), "{file}");
        assert!(
            !f.inventory()?
                .as_array()
                .ok_or("missing files")?
                .contains(&json!(file)),
            "{file}"
        );
    }
    Ok(())
}

#[test]
fn a_production_only_module_cannot_supply_or_host_a_test() -> Result<(), String> {
    for name in ["fixtures", "node_modules", "out"] {
        let f = Fixture::new()?;
        let file = format!("src/{name}/mod.rs");
        let declaration = format!("#[cfg(not(test))]\npub mod {name};\n");
        f.changed_lib(&declaration)?;
        f.write(&file, &test("crate::rate"))?;
        let report = f.check("src/lib.rs")?;
        assert_eq!(
            report["findings"][0]["classification"], "no_static_path",
            "{file}"
        );
        assert_eq!(report["findings"][0]["related_tests"], json!([]), "{file}");

        f.write("src/lib.rs", &declaration)?;
        f.check_proposal(&file, false)?;
    }
    Ok(())
}

#[test]
fn an_unknown_mount_cannot_restore_an_inactive_module_test() -> Result<(), String> {
    let f = Fixture::new()?;
    f.manifest("[[bin]]\nname='demo'\npath='src/main.rs'\ntest=false\n")?;
    f.write(
        "src/main.rs",
        "fn main() {}\n#[test]\nfn unrelated() { assert_eq!(1+2,3); }\n",
    )?;
    f.changed_lib("#[cfg(not(test))]\npub mod fixtures;\n")?;
    f.write("src/fixtures/mod.rs", &test("crate::rate"))?;
    for noise in ["", "include!(concat!(env!(\"OUT_DIR\"), \"/m.rs\"));"] {
        f.write("fixtures/noise.rs", noise)?;
        let report = f.check("src/lib.rs")?;
        assert_eq!(report["findings"][0]["classification"], "no_static_path");
        assert_eq!(report["findings"][0]["related_tests"], json!([]));
    }
    Ok(())
}

#[test]
fn a_comment_in_a_path_override_cannot_admit_the_default_module() -> Result<(), String> {
    let f = Fixture::new()?;
    f.write("src/fixtures/mod.rs", &test("crate::rate"))?;
    f.write("src/real.rs", "pub fn real() -> u32 { 8 }\n")?;
    for attr in ["path", "path /* c */", "r#path /* = */"] {
        f.changed_lib(&format!("#[{attr} = \"real.rs\"]\npub mod fixtures;\n"))?;
        let expected = json!(["src/lib.rs", "src/real.rs"]);
        assert_eq!(f.inventory()?, expected, "{attr}");
        assert_registration(&f.check("src/lib.rs")?, "src/fixtures/mod.rs", false)?;
    }
    Ok(())
}

#[test]
fn a_same_file_hint_does_not_restore_an_inactive_test() -> Result<(), String> {
    // RIPR-SPEC-0001. A mention in another file leaves reach uncertain, and
    // the unrelated test is only a possible location. Neither is a witness.
    let f = Fixture::new()?;
    f.changed_lib(
        "#[cfg(not(test))]\npub mod fixtures;\n#[test]\nfn unrelated() { assert_eq!(1+2,3); }\n",
    )?;
    f.write("src/fixtures/mod.rs", &test("crate::rate"))?;
    let report = f.check("src/lib.rs")?;
    let finding = &report["findings"][0];
    assert_eq!(finding["classification"], "reachable_unrevealed");
    assert_eq!(finding["ripr"]["reach"]["state"], "weak");
    let tests = finding["related_tests"].as_array().ok_or("missing hints")?;
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0]["name"], "unrelated");
    assert_eq!(tests[0]["relation_reason"], "same_test_file");
    assert_eq!(tests[0]["oracle_kind"], "unknown");
    Ok(())
}

#[test]
fn switched_off_unit_tests_do_not_receive_proposals() -> Result<(), String> {
    for (entry, target) in [
        ("src/lib.rs", "[lib]"),
        (
            "src/main.rs",
            "[[bin]]\nname = \"demo\"\npath = \"src/main.rs\"",
        ),
    ] {
        let f = Fixture::new()?;
        let file = "src/fixtures/mod.rs";
        f.manifest(&format!("{target}\ntest = false\n"))?;
        f.write(entry, "pub mod fixtures;\nfn main() {}\n")?;
        f.check_proposal(file, false)?;
    }
    Ok(())
}

#[test]
fn a_binary_requires_its_default_features_to_grant_a_module() -> Result<(), String> {
    let strong = "default=['alias/on']";
    for (feature, defaults, table, enabled) in [
        ("extra", "", "", false),
        ("extra", "default=['extra']", "", true),
        ("default", "default=[]", "", true),
        ("plug", "default=['plug/on']", "dependencies", true),
        ("plug", "default=['plug?/on']", "dependencies", false),
        ("alias", strong, "build-dependencies", true),
        ("alias", strong, "build_dependencies", true),
        ("alias", strong, "target.'cfg(all())'.dependencies", true),
        (
            "alias",
            strong,
            "target.'cfg(all())'.build-dependencies",
            true,
        ),
        ("alias", strong, "target.'cfg(any())'.dependencies", false),
        (
            "alias",
            strong,
            "target.'cfg(any())'.build-dependencies",
            false,
        ),
        ("alias", strong, "target.'cfg(test)'.dependencies", false),
        (
            "alias",
            "default=['alias?/on']",
            "build-dependencies",
            false,
        ),
    ] {
        let f = Fixture::new()?;
        let mut manifest = MANIFEST.to_string();
        if !table.is_empty() {
            manifest.push_str(&format!(
                "[{table}]\n{feature}={{package='plug',optional=true,path='plug'}}\n"
            ));
            f.plug()?;
        }
        f.write("Cargo.toml", &format!(
            "{manifest}[features]\nextra=[]\n{defaults}\n[[bin]]\nname='demo'\nrequired-features=['{feature}']\n"
        ))?;
        f.write("src/lib.rs", "")?;
        let pins = test("crate::fixtures::rate");
        f.write(
            "src/main.rs",
            &format!("pub mod fixtures;\nfn main() {{}}\n{pins}"),
        )?;
        let file = "src/fixtures/mod.rs";
        f.write(file, AFTER)?;
        assert_eq!(
            f.inventory()?
                .as_array()
                .ok_or("missing inventory")?
                .contains(&json!(file)),
            enabled,
            "{table} {defaults}"
        );
        if enabled {
            f.exposed(file, "src/main.rs")?;
        } else {
            assert_eq!(f.check(file)?["findings"], json!([]));
        }
    }
    Ok(())
}

#[test]
fn required_features_gate_tests_loaded_from_an_integration_root() -> Result<(), String> {
    for (root, entry, class) in [
        ("qa", "qa/it.rs", "weakly_exposed"),
        ("tests/it", "tests/it/main.rs", "exposed"),
    ] {
        let f = Fixture::new()?;
        let file = format!("{root}/fixtures/mod.rs");
        f.plug()?;
        f.write("src/lib.rs", AFTER)?;
        f.write(entry, "mod fixtures;\n")?;
        f.write(&file, &test("demo::rate"))?;
        for (gate, runs) in [("any()", false), ("all()", true)] {
            f.manifest(&format!(
                "[target.'cfg({gate})'.build-dependencies]\nalias={{package='plug',optional=true,path='plug'}}\n\
                 [features]\ndefault=['alias/on']\n\
                 [[test]]\nname='it'\npath='{entry}'\nrequired-features=['alias']\n"
            ))?;
            if runs {
                f.related("src/lib.rs", &file, class)?;
            } else {
                assert_registration(&f.check("src/lib.rs")?, &file, false)?;
            }
            assert_eq!(f.inventory()?, json!(["plug/src/lib.rs", "src/lib.rs"]));
        }
    }
    Ok(())
}

#[test]
fn the_legacy_binary_fallback_keeps_the_declared_target_flags() -> Result<(), String> {
    for flags in ["", "required-features = [\"off\"]"] {
        let f = Fixture::new()?;
        let file = "src/fixtures/mod.rs";
        let legacy = MANIFEST.replace("edition = \"2021\"", "autobins = false");
        f.write(
            "Cargo.toml",
            &format!("{legacy}[features]\noff = []\n[[bin]]\nname = \"extra\"\n{flags}\n"),
        )?;
        f.write("src/lib.rs", "")?;
        f.write(
            "src/main.rs",
            &format!(
                "pub mod fixtures;\nfn main() {{}}\n#[cfg(test)]\nmod tests {{\n{}\n}}\n",
                test("crate::fixtures::rate")
            ),
        )?;
        f.write(file, AFTER)?;
        if flags.is_empty() {
            f.exposed(file, "src/main.rs")?;
        } else {
            assert_eq!(f.check(file)?["findings"], json!([]));
        }
    }
    Ok(())
}

#[test]
fn a_custom_main_does_not_run_the_modules_tests() -> Result<(), String> {
    for (entry, file, declaration) in [
        (
            "qa/it.rs",
            "qa/fixtures/mod.rs",
            "[[test]]\nname = \"it\"\npath = \"qa/it.rs\"",
        ),
        ("src/main.rs", "src/fixtures/mod.rs", ""),
    ] {
        for header in [
            "#![no_main]",
            "#![cfg_attr(test, no_main)]",
            "#![doc = \"[link]\"]\n#![no_main]",
        ] {
            let f = Fixture::new()?;
            f.manifest(&format!("{declaration}\n"))?;
            f.write("src/lib.rs", AFTER)?;
            f.write(
                entry,
                &format!("{header}\nmod fixtures;\n#[no_mangle] pub extern \"C\" fn main() -> i32 {{ 0 }}\n"),
            )?;
            f.write(file, &test("demo::rate"))?;
            let report = f.check("src/lib.rs")?;
            let findings = report["findings"].as_array().ok_or("missing findings")?;
            assert_eq!(findings.len(), 1, "{entry} {header}");
            assert_eq!(findings[0]["related_tests"], json!([]), "{file} {header}");
            assert_eq!(
                f.inventory()?
                    .as_array()
                    .ok_or("missing inventory")?
                    .contains(&json!(file)),
                entry == "src/main.rs"
            );
        }
    }
    Ok(())
}

#[test]
fn a_tool_directory_keeps_existing_routes_outside_its_exclusion() -> Result<(), String> {
    for (dir, name) in [
        ("my_src", "goal"),
        ("my_src", "out"),
        ("my_src", "generated"),
        ("my_src", "gen"),
        ("src", "examples"),
        ("src", "benches"),
    ] {
        let f = Fixture::new()?;
        let root = format!("{dir}/lib.rs");
        f.manifest(&format!("[lib]\npath = \"{root}\"\n"))?;
        let module = if dir == "src" {
            f.write(&format!("{dir}/{name}.rs"), "pub mod checks;\n")?;
            format!("{name}/checks/mod.rs")
        } else {
            format!("{name}/mod.rs")
        };
        let file = format!("{dir}/{module}");
        f.write(&root, &format!(
            "{AFTER}\n#[cfg(not(test))]\npub mod {name};\n#[cfg(test)]\n#[path=\"{module}\"]\nmod checks;\n"
        ))?;
        f.write(&file, &test("crate::rate"))?;
        let report = f.check(&root)?;
        let finding = &report["findings"][0];
        assert_eq!(finding["classification"], "infection_unknown", "{file}");
        assert_eq!(finding["related_tests"][0]["file"], file);
        assert_eq!(finding["related_tests"][0]["name"], "pins");
    }
    Ok(())
}

#[test]
fn an_enabled_integration_root_keeps_its_registered_test() -> Result<(), String> {
    for (name, leaf) in [
        ("examples", "mod.rs"),
        ("benches", "mod.rs"),
        ("fixtures", "mod.rs"),
        ("examples", "child.rs"),
        ("benches", "child.rs"),
        ("fixtures", "child.rs"),
    ] {
        let entry = format!("src/{name}/mod.rs");
        let file = format!("src/{name}/{leaf}");
        let f = Fixture::new()?;
        f.changed_lib(&format!("#[cfg(not(test))]\npub mod {name};\n"))?;
        let mut body = test("demo::rate");
        if file != entry {
            f.write(&file, &body)?;
            body = "pub mod child;\n".into();
        }
        for (setting, gate, live) in [
            ("", "", true),
            ("test=false", "", false),
            ("", "#![cfg(not(test))]\n", false),
        ] {
            f.manifest(&format!(
                "[[test]]\nname='verify'\npath='{entry}'\n{setting}\n"
            ))?;
            f.write(&entry, &format!("{gate}{body}"))?;
            assert_registration(&f.check("src/lib.rs")?, &file, live)?;
            let mut expected = vec!["src/lib.rs"];
            if file != entry {
                expected.push(&file);
            }
            expected.sort();
            assert_eq!(f.inventory()?, json!(expected));
        }
    }
    Ok(())
}

#[test]
fn a_second_test_route_preserves_existing_evidence_only() -> Result<(), String> {
    for name in ["examples", "benches"] {
        let f = Fixture::new()?;
        let file = format!("src/{name}/mod.rs");
        let declaration = format!(
            "#[cfg(not(test))]\nmod {name};\n#[cfg(test)]\n#[path=\"{name}/mod.rs\"]\nmod checks;\n"
        );
        f.changed_lib(&declaration)?;
        f.write(&file, &test("crate::rate"))?;
        for mode in [Mode::Draft, Mode::Fast, Mode::Ready] {
            let report = f.check_in("src/lib.rs", mode)?;
            let finding = &report["findings"][0];
            assert_eq!(finding["classification"], "infection_unknown");
            assert_registration(&report, &file, true)?;
            assert_eq!(finding["related_tests"][0]["oracle_kind"], "unknown");
        }
        assert_eq!(f.inventory()?, json!([file, "src/lib.rs"]));

        // A test-only alias is insufficient authority to place a new test.
        f.write("src/lib.rs", &declaration)?;
        f.check_proposal(&file, false)?;
    }
    Ok(())
}

#[test]
fn a_test_path_needs_an_active_parent_and_valid_spelling() -> Result<(), String> {
    let f = Fixture::new()?;
    f.changed_lib("pub mod examples;\n")?;
    f.write(
        "src/examples/mod.rs",
        "#[cfg(not(test))]\npub mod child;\n#[cfg(test)]\n#[path=\"child.rs\"]\nmod checks;\n",
    )?;
    let file = "src/examples/child.rs";
    f.write(file, &test("crate::rate"))?;
    let report = f.check("src/lib.rs")?;
    let witness = &report["findings"][0]["related_tests"][0];
    assert_eq!(witness["file"], file);
    assert_eq!(witness["name"], "pins");

    for (dir, runs) in [("benches", true), ("bridge", true), ("absent", false)] {
        let f = Fixture::new()?;
        f.write("src/bridge/marker.txt", "present")?;
        f.write(
            "src/lib.rs",
            &format!(
                "{AFTER}\n#[cfg(not(test))]\npub mod benches;\n#[cfg(test)]\n\
             #[path=\"{dir}/../benches/mod.rs\"]\nmod checks;\n"
            ),
        )?;
        f.write("src/benches/mod.rs", &test("crate::rate"))?;
        assert_registration(&f.check("src/lib.rs")?, "src/benches/mod.rs", runs)?;
        if dir == "bridge" {
            let root = f.dir.path();
            assert_eq!(f.repo()?["seams"][0]["related_tests"][0]["name"], "pins");
            // No Rust or Cargo input changed. A cached route must still expire.
            std::fs::rename(root.join("src/bridge"), root.join("src/unused"))
                .map_err(|e| e.to_string())?;
            assert_eq!(f.repo()?["seams"][0]["related_tests"], json!([]));
        }
    }
    Ok(())
}

#[test]
fn a_new_cargo_marker_invalidates_the_cached_test_route() -> Result<(), String> {
    let f = Fixture::new()?;
    f.changed_lib("#[cfg(not(test))]\npub mod target;\n")?;
    f.write("src/target/mod.rs", &test("crate::rate"))?;
    let files = f.inventory()?;
    assert_eq!(files, json!(["src/lib.rs", "src/target/mod.rs"]));
    f.write("src/target/CACHEDIR.TAG", "cargo cache")?;
    let report = f.repo()?;
    assert_eq!(
        report["source_subject"]["corpus"]["analyzed_production_files"],
        files
    );
    assert_eq!(report["seams"][0]["related_tests"], json!([]));
    Ok(())
}

#[test]
fn a_cached_child_test_tracks_its_unlisted_entry_point() -> Result<(), String> {
    let f = Fixture::new()?;
    let entry = "src/fixtures/verify.rs";
    f.manifest(&format!("[[test]]\nname='verify'\npath='{entry}'\n"))?;
    f.changed_lib("#[cfg(not(test))]\npub mod fixtures;\n")?;
    f.write("src/fixtures/mod.rs", "pub mod child;\n")?;
    let file = "src/fixtures/child.rs";
    f.write(file, &test("demo::rate"))?;
    f.write(entry, "mod child;\n")?;
    assert_eq!(f.repo()?["seams"][0]["related_tests"][0]["file"], file);
    f.write(entry, "#![cfg(not(test))]\nmod child;\n")?;
    assert_eq!(f.repo()?["seams"][0]["related_tests"], json!([]));
    Ok(())
}

#[test]
fn an_interior_test_root_can_keep_an_existing_example_path() -> Result<(), String> {
    for name in ["examples", "benches"] {
        let f = Fixture::new()?;
        let entry = format!("src/{name}/verify.rs");
        let file = format!("src/{name}/mod.rs");
        f.manifest(&format!("[[test]]\nname='verify'\npath='{entry}'\n"))?;
        f.changed_lib(&format!("#[cfg(not(test))]\npub mod {name};\n"))?;
        f.write(&file, &test("crate::rate"))?;
        for (gate, live) in [
            ("", true),
            ("#![cfg(not(test))]\n", false),
            ("#![no_main]\n", false),
        ] {
            f.write(
                &entry,
                &format!("{gate}pub use demo::rate;\n#[path=\"mod.rs\"] mod checks;\n"),
            )?;
            assert_registration(&f.check("src/lib.rs")?, &file, live)?;
        }
    }
    Ok(())
}

#[test]
fn nested_directories_keep_the_remaining_test_after_a_helper_changes() -> Result<(), String> {
    let f = Fixture::new()?;
    f.manifest("[[test]]\nname='verify'\npath='src/examples/verify.rs'\n")?;
    f.changed_lib("#[cfg(not(test))]\npub mod examples;\n#[cfg(test)]\n#[path=\"fixtures/gate.rs\"] mod gate;\n")?;
    f.write("src/examples/mod.rs", "pub mod benches;\n")?;
    f.write("src/examples/benches/mod.rs", "pub mod main;\n")?;
    let file = "src/examples/benches/main.rs";
    f.write(file, &test("crate::rate"))?;
    let entry = "src/examples/verify.rs";
    f.write(
        entry,
        "pub use demo::rate;\n#[path=\"benches/main.rs\"] mod checks;\n",
    )?;
    let gate = "src/fixtures/gate.rs";
    f.write(
        gate,
        "#[path=\"../examples/benches/main.rs\"] mod checks;\n",
    )?;
    assert_eq!(f.repo()?["seams"][0]["related_tests"][0]["file"], file);
    f.write(gate, "")?;
    assert_registration(&f.check("src/lib.rs")?, file, true)?;
    assert_eq!(f.repo()?["seams"][0]["related_tests"][0]["file"], file);
    f.write(entry, "")?;
    assert_eq!(f.repo()?["seams"][0]["related_tests"], json!([]));
    Ok(())
}

#[test]
fn only_the_existing_test_survives_a_route_through_an_excluded_helper() -> Result<(), String> {
    let file = "src/examples/mod.rs";
    for (declaration, helper) in [
        ("mod bridge;", "src/bridge.rs"),
        ("#[path=\"bridge.rs\"] mod checks;", "src/bridge.rs"),
        (
            "#[path=\"support/mod.rs\"] mod checks;",
            "src/support/mod.rs",
        ),
        (
            "#[path=\"target/helper.rs\"] mod checks;",
            "src/target/helper.rs",
        ),
    ] {
        let f = Fixture::new()?;
        f.changed_lib(&format!(
            "#[cfg(not(test))]\nmod examples;\n#[cfg(test)]\n{declaration}\n"
        ))?;
        f.write(file, &test("crate::rate"))?;
        let prefix = if helper == "src/bridge.rs" { "" } else { "../" };
        let mut body = format!("#[path=\"{prefix}examples/mod.rs\"]\nmod other;\n");
        if helper == "src/target/helper.rs" {
            f.write("src/target/CACHEDIR.TAG", "cargo cache")?;
            body.insert_str(0, "// @generated\n");
            body.push_str("#[test]\nfn decoy() { assert_eq!(crate::rate(9), 1); }\n");
        }
        f.write(helper, &body)?;
        let result = f.check("src/lib.rs")?;
        let finding = &result["findings"][0];
        assert_eq!(finding["classification"], "infection_unknown", "{helper}");
        assert_registration(&result, file, true)?;
        if helper == "src/target/helper.rs" {
            assert_eq!(f.inventory()?, json!([file, "src/lib.rs"]));
        }
    }
    Ok(())
}

#[test]
fn an_inline_test_path_validates_its_directory_before_the_default_child() -> Result<(), String> {
    for (dir, runs) in [("bridge", true), ("absent", false)] {
        let f = Fixture::new()?;
        let file = "src/benches/child.rs";
        f.write("src/bridge/marker.txt", "present")?;
        f.write(
            "src/lib.rs",
            &format!(
                "{AFTER}\n#[cfg(not(test))]\nmod benches;\n#[cfg(test)]\n\
             #[path=\"{dir}/../benches\"]\nmod checks {{ mod child; }}\n"
            ),
        )?;
        f.write("src/benches/mod.rs", "pub mod child;\n")?;
        f.write(file, &test("crate::rate"))?;
        assert_registration(&f.check("src/lib.rs")?, file, runs)?;
    }
    Ok(())
}

#[test]
fn proposed_tests_need_a_test_build_even_under_a_custom_root() -> Result<(), String> {
    for name in ["examples", "benches", "target"] {
        for (gate, disabled) in [("", false), ("#[cfg(not(test))]\n", false), ("", true)] {
            let f = Fixture::new()?;
            let file = format!("my_src/{name}/checks/mod.rs");
            let settings = if disabled { "test=false\n" } else { "" };
            f.manifest(&format!("[lib]\npath='my_src/lib.rs'\n{settings}"))?;
            f.write("my_src/lib.rs", &format!("{gate}pub mod {name};\n"))?;
            f.write(
                "tests/it.rs",
                "#[test]\nfn unrelated() { assert_eq!(1+2,3); }\n",
            )?;
            f.write(&format!("my_src/{name}.rs"), "pub mod checks;\n")?;
            f.check_proposal(&file, gate.is_empty() && !disabled)?;
        }
    }
    Ok(())
}

#[test]
fn a_second_test_route_checks_the_leaf_and_every_directory() -> Result<(), String> {
    let f = Fixture::new()?;
    let file = "src/examples/mod.rs";
    let mounted =
        "#[cfg(not(test))]\nmod examples;\n#[cfg(test)]\n#[path=\"examples/mod.rs\"]\nmod checks;";
    f.changed_lib(&format!("{mounted}\n"))?;
    f.write(
        file,
        &format!("#![cfg(not(test))]\n{}", test("crate::rate")),
    )?;
    assert_registration(&f.check("src/lib.rs")?, file, false)?;

    let f = Fixture::new()?;
    f.write(
        "src/lib.rs",
        &format!(
            "{AFTER}\n#[cfg(not(test))]\nmod fixtures;\n#[cfg(test)]\n\
         #[path=\"fixtures/examples/mod.rs\"]\nmod checks;\n"
        ),
    )?;
    f.write("src/fixtures/mod.rs", "pub mod examples;\n")?;
    let nested = "src/fixtures/examples/mod.rs";
    f.write(nested, &test("crate::rate"))?;
    assert_registration(&f.check("src/lib.rs")?, nested, false)?;
    Ok(())
}

#[test]
fn a_test_path_cannot_add_its_children_to_the_production_walk() -> Result<(), String> {
    for declaration in ["mod checks;", "mod checks { mod child; }"] {
        let f = Fixture::new()?;
        let path = if declaration.ends_with(';') {
            "examples/mod.rs"
        } else {
            "examples"
        };
        let test_route = format!("#[cfg(test)]\n#[path=\"{path}\"]\n{declaration}\n");
        let production = "#[cfg(not(test))]\nmod examples;\n";
        f.changed_lib(&format!("{production}{test_route}"))?;
        f.write("src/examples/mod.rs", "pub mod child;\n")?;
        f.write("src/examples/child.rs", &test("crate::rate"))?;
        let report = f.check("src/lib.rs")?;
        let witness = &report["findings"][0]["related_tests"][0];
        assert_eq!(witness["file"], "src/examples/child.rs");
        assert_eq!(witness["name"], "pins");
        assert_eq!(
            f.inventory()?,
            json!(["src/examples/child.rs", "src/examples/mod.rs", "src/lib.rs"])
        );
        f.changed_lib(&test_route)?;
        assert_eq!(f.inventory()?, json!(["src/lib.rs"]));
    }
    Ok(())
}

#[test]
fn a_disabled_binary_cannot_hide_the_library_that_shares_its_file() -> Result<(), String> {
    for auto in [true, false] {
        let f = Fixture::new()?;
        let manifest = MANIFEST.replace("[workspace]", &format!("autolib = {auto}\n[workspace]"));
        f.write("Cargo.toml", &format!("{manifest}[features]\noff=[]\n[[bin]]\nname=\"extra\"\npath=\"src/lib.rs\"\nrequired-features=[\"off\"]\n"))?;
        f.write("src/main.rs", "fn main() {}\n")?;
        f.write(
            "src/lib.rs",
            &format!(
                "pub mod fixtures;\n#[cfg(test)]\nmod tests {{\n{}}}\nfn main() {{}}\n",
                test("crate::fixtures::rate")
            ),
        )?;
        let file = "src/fixtures/mod.rs";
        f.write(file, AFTER)?;
        if auto {
            f.exposed(file, "src/lib.rs")?;
        } else {
            assert_eq!(f.check(file)?["findings"], json!([]));
        }
    }
    Ok(())
}

#[test]
fn only_a_live_cargo_root_can_admit_an_excluded_module() -> Result<(), String> {
    let f = Fixture::new()?;
    f.manifest("[[bin]]\nname = \"demo\"\npath = \"entry.rs\"\n")?;
    f.write("entry.rs", "fn main() {}\n")?;
    f.write("src/main.rs", "pub mod fixtures;\nfn main() {}\n")?;
    f.write("src/fixtures/mod.rs", AFTER)?;
    assert_eq!(f.check("src/fixtures/mod.rs")?["findings"], json!([]));

    let f = Fixture::new()?;
    f.write("src/lib.rs", "")?;
    f.write("src/out/copy/Cargo.toml", &MANIFEST.replace("demo", "copy"))?;
    f.write("src/out/copy/src/lib.rs", "pub mod gen;\n")?;
    f.write("src/out/copy/src/gen/mod.rs", AFTER)?;
    assert_eq!(
        f.check("src/out/copy/src/gen/mod.rs")?["findings"],
        json!([])
    );
    Ok(())
}

#[test]
fn an_exact_handwritten_leaf_keeps_its_normal_precedence() -> Result<(), String> {
    let file = "src/fixtures/schema.rs";
    for patterns in [&[][..], &[file][..]] {
        let mut f = Fixture::new()?;
        f.write(
            "src/lib.rs",
            &format!(
                "pub mod fixtures;\n#[cfg(test)]\nmod tests {{\n{}\n}}\n",
                test("crate::fixtures::schema::rate")
            ),
        )?;
        f.write("src/fixtures/mod.rs", "pub mod schema;\n")?;
        f.write(file, AFTER)?;
        f.config
            .languages
            .rust
            .handwritten_files
            .push(file.to_owned());
        f.config.languages.rust.generated_file_patterns =
            patterns.iter().map(|s| (*s).to_string()).collect();
        if patterns.is_empty() {
            f.exposed(file, "src/lib.rs")?;
        } else {
            assert_eq!(f.check(file)?["findings"], json!([]));
        }
    }
    Ok(())
}

#[test]
fn conventional_outputs_and_unmounted_lookalikes_are_not_source() -> Result<(), String> {
    for name in &NAMES[1..] {
        let f = Fixture::new()?;
        f.write(
            "src/lib.rs",
            &format!(
                "{AFTER}\n#[cfg(test)]\nmod tests {{\n{}\n}}\n",
                test("crate::rate")
            ),
        )?;
        let file = format!("src/{name}/mod.rs");
        f.write(&file, &format!("{AFTER}\n{}", test("crate::rate")))?;
        assert_eq!(f.check(&file)?["findings"], json!([]), "{file}");
        f.exposed("src/lib.rs", "src/lib.rs")?;
    }
    for name in ["out", "generated", "fixtures", "node_modules"] {
        let file = format!("src/{name}/mod.rs");
        for header in [true, false] {
            let mut f = Fixture::new()?;
            f.write("src/lib.rs", &format!("pub mod {name};\n{AFTER}\n"))?;
            if !header {
                f.config
                    .languages
                    .rust
                    .generated_file_patterns
                    .push(format!("src/{name}/**"));
            }
            let prefix = if header { "// @generated\n" } else { "" };
            f.write(&file, &format!("{prefix}{AFTER}\n{}", test("crate::rate")))?;
            assert_eq!(f.check(&file)?["findings"], json!([]), "{file}");
            assert_eq!(
                f.check("src/lib.rs")?["findings"][0]["related_tests"],
                json!([]),
                "{file}"
            );
            // The public repo renderer uses default settings. The CLI test
            // configured_rust_modules_stay_out_of_the_inventory covers patterns.
            if header {
                assert_eq!(f.inventory()?, json!(["src/lib.rs"]), "{file}");
            }
        }
    }
    Ok(())
}
