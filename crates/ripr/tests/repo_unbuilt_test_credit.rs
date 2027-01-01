//! #6979: repo-scoped analysis gives no credit to a test that ripr can show
//! a default `cargo test` does not run, on both repo paths (the seam
//! inventory behind `ripr pilot` and the repo formats, and
//! `check_workspace_repo` findings), and a targeted rerun refuses it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use ripr::{CheckInput, OutputFormat};

const LIB: &str = "pub fn discount(amount: u32) -> u32 {
    if amount >= 100 {
        amount - 10
    } else {
        amount
    }
}

#[cfg(test)]
mod tests;
";

const TEST: &str = "use super::super::discount;

#[test]
fn discount_at_boundary() {
    assert_eq!(discount(100), 90);
    assert_eq!(discount(99), 99);
}
";

const TEST_FILE: &str = "src/tests/discount_cases.rs";

/// The empty `[workspace]` keeps cargo from attaching the fixture to an
/// enclosing workspace when the temp directory sits inside one, which would
/// leave the `[[test]]` keys unread.
const MANIFEST: &str =
    "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n";

struct Crate(PathBuf);

impl Crate {
    /// `tests_mod` is the text of `src/tests/mod.rs`, which decides whether
    /// rustc compiles [`TEST_FILE`].
    fn new(tests_mod: &str) -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-repo-unbuilt-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let fixture = Self(root);
        fixture.write("Cargo.toml", MANIFEST)?;
        fixture.write("src/lib.rs", LIB)?;
        fixture.write("src/tests/mod.rs", tests_mod)?;
        fixture.write(TEST_FILE, TEST)?;
        Ok(fixture)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let full = self.0.join(path);
        let parent = full.parent().unwrap_or(Path::new(""));
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(full, text).map_err(|error| error.to_string())
    }

    fn input(&self) -> CheckInput {
        CheckInput {
            root: self.0.clone(),
            format: OutputFormat::RepoExposureJson,
            ..CheckInput::default()
        }
    }

    /// The seam-inventory report's seam count, and whether it names the test.
    fn seam_report(&self) -> Result<(u64, bool), String> {
        let output = ripr::app::repo_seam_inventory_input(self.input());
        let rendered = ripr::render_check(&output, &OutputFormat::RepoExposureJson)
            .map_err(|error| error.to_string())?;
        let report: serde_json::Value =
            serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
        let total = report["metrics"]["seams_total"]
            .as_u64()
            .ok_or("no seams_total")?;
        Ok((total, rendered.contains("discount_at_boundary")))
    }

    /// The finding count, and how many findings relate the test.
    fn findings(&self) -> Result<(usize, usize), String> {
        let output =
            ripr::app::check_workspace_repo(self.input()).map_err(|error| error.to_string())?;
        let related = output
            .findings
            .iter()
            .filter(|finding| {
                finding
                    .related_tests
                    .iter()
                    .any(|test| test.name == "discount_at_boundary")
            })
            .count();
        Ok((output.findings.len(), related))
    }

    /// The JSON report of `ripr rerun --changed-test <file>`.
    fn rerun(&self, file: &str) -> Result<serde_json::Value, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["rerun", "--changed-test", file, "--json", "--root"])
            .arg(&self.0)
            .env("RIPR_CACHE_DIR", self.0.join("target/ripr-cache"))
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
    }
}

impl Drop for Crate {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn an_undeclared_test_file_gets_no_repo_credit() -> Result<(), String> {
    let fixture = Crate::new("")?;

    let (seams, credited) = fixture.seam_report()?;
    assert!(seams > 0, "the owner still seeds seams");
    assert!(!credited, "seam inventory credited an uncompiled test");

    let (findings, related) = fixture.findings()?;
    assert!(findings > 0, "the owner still has findings");
    assert_eq!(related, 0, "repo findings related an uncompiled test");
    Ok(())
}

#[test]
fn a_declared_test_file_keeps_its_repo_credit() -> Result<(), String> {
    let fixture = Crate::new("mod discount_cases;\n")?;

    let (_, credited) = fixture.seam_report()?;
    assert!(credited, "seam inventory lost a compiled test");

    let (_, related) = fixture.findings()?;
    assert!(related > 0, "repo findings lost a compiled test");
    Ok(())
}

/// Reruns twice, so the second run reads the file facts the first one cached.
fn assert_rerun_refuses(fixture: &Crate, file: &str) -> Result<(), String> {
    for run in ["cold", "warm"] {
        let report = fixture.rerun(file)?;
        assert_eq!(report["state"], "limited", "{run}: {report}");
        assert_eq!(
            report["limitation"]["kind"], "changed_test_owner_unresolved",
            "{run}: {report}"
        );
        let message = report["limitation"]["message"].as_str().unwrap_or("");
        assert!(
            message.contains("a default `cargo test` does not run"),
            "{run}: {report}"
        );
        assert_eq!(report["seams"].as_array().map(Vec::len), Some(0), "{run}");
    }
    Ok(())
}

#[test]
fn a_rerun_of_an_undeclared_test_file_keeps_refusing() -> Result<(), String> {
    assert_rerun_refuses(&Crate::new("")?, TEST_FILE)
}

/// A crate whose only compiled test sits in `tests/gate.rs`, under the same
/// name the repo helpers look for. `table` is appended to the manifest.
fn gate_crate(table: &str) -> Result<Crate, String> {
    let fixture = Crate::new("")?;
    fixture.write("Cargo.toml", &format!("{MANIFEST}{table}"))?;
    fixture.write(
        "tests/gate.rs",
        "#[test]\nfn discount_at_boundary() {\n    assert_eq!(p::discount(100), 90);\n}\n",
    )?;
    Ok(fixture)
}

const GATE_OFF: &str = "\n[[test]]\nname = \"gate\"\ntest = false\n";

#[test]
fn a_switched_off_test_target_gets_no_repo_credit() -> Result<(), String> {
    let running = gate_crate("")?;
    assert!(running.seam_report()?.1, "seam inventory lost a run test");
    assert!(running.findings()?.1 > 0, "repo findings lost a run test");

    let switched_off = gate_crate(GATE_OFF)?;
    let (seams, credited) = switched_off.seam_report()?;
    assert!(seams > 0, "the owner still seeds seams");
    assert!(!credited, "seam inventory credited a switched-off test");
    let (findings, related) = switched_off.findings()?;
    assert!(findings > 0, "the owner still has findings");
    assert_eq!(related, 0, "repo findings related a switched-off test");
    Ok(())
}

#[test]
fn a_rerun_of_a_switched_off_test_target_refuses() -> Result<(), String> {
    assert_rerun_refuses(&gate_crate(GATE_OFF)?, "tests/gate.rs")
}

/// Index composition already leaves these tests out, so the selector matches
/// no parsed test and keeps the older limitation.
#[test]
fn a_rerun_of_a_plain_undeclared_src_file_stays_unresolved() -> Result<(), String> {
    let fixture = Crate::new("")?;
    fixture.write("src/orphan_tests.rs", "#[test]\nfn orphan() {}\n")?;
    let report = fixture.rerun("src/orphan_tests.rs")?;
    assert_eq!(report["state"], "limited", "{report}");
    assert_eq!(
        report["limitation"]["kind"], "changed_test_unresolved",
        "{report}"
    );
    Ok(())
}

#[test]
fn a_rerun_of_a_declared_test_file_selects_its_seams() -> Result<(), String> {
    let fixture = Crate::new("mod discount_cases;\n")?;
    for run in ["cold", "warm"] {
        let report = fixture.rerun(TEST_FILE)?;
        assert!(report["limitation"].is_null(), "{run}: {report}");
        assert!(
            report["seams"]
                .as_array()
                .is_some_and(|seams| !seams.is_empty()),
            "{run}: {report}"
        );
    }
    Ok(())
}

const RUNNER: &str = "#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass(\"tests/ui/pass_*.rs\");
}
";

const PASS_FILE: &str = "tests/ui/pass_a.rs";

/// A crate whose only test of `discount` is a trybuild pass file. The local
/// name `latest` spells `test`, which makes the file a candidate for the
/// unrun-test reading. `table` is appended to the manifest.
fn trybuild_crate(runner: &str, table: &str) -> Result<Crate, String> {
    let fixture = Crate::new("")?;
    fixture.write(
        "Cargo.toml",
        &format!("{MANIFEST}[dev-dependencies]\ntrybuild = \"1\"\n{table}"),
    )?;
    fixture.write("tests/ui.rs", runner)?;
    fixture.write(
        PASS_FILE,
        "fn main() {\n    let latest = p::discount(100);\n    assert_eq!(latest, 90);\n    assert_eq!(p::discount(99), 99);\n}\n",
    )?;
    Ok(fixture)
}

/// The seam report's gripped count, and how many findings relate any test
/// in `file`.
fn credit_of(fixture: &Crate, file: &str) -> Result<(u64, usize), String> {
    let output = ripr::app::repo_seam_inventory_input(fixture.input());
    let rendered = ripr::render_check(&output, &OutputFormat::RepoExposureJson)
        .map_err(|error| error.to_string())?;
    let report: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    let metrics = &report["metrics"];
    assert!(
        metrics["seams_total"].as_u64().is_some_and(|n| n > 0),
        "the owner still seeds seams: {metrics}"
    );
    let gripped = ["strongly_gripped", "weakly_gripped"]
        .iter()
        .map(|key| metrics[*key].as_u64().ok_or_else(|| format!("no {key}")))
        .sum::<Result<u64, _>>()?;
    let findings = ripr::app::check_workspace_repo(fixture.input())
        .map_err(|error| error.to_string())?
        .findings;
    assert!(!findings.is_empty(), "the owner still has findings");
    let related = findings
        .iter()
        .filter(|finding| {
            finding
                .related_tests
                .iter()
                .any(|test| test.file.ends_with(file))
        })
        .count();
    Ok((gripped, related))
}

#[test]
fn a_trybuild_pass_file_keeps_its_repo_credit() -> Result<(), String> {
    let fixture = trybuild_crate(RUNNER, "")?;
    let (gripped, related) = credit_of(&fixture, PASS_FILE)?;
    assert!(gripped > 0, "seam inventory lost a trybuild pass file");
    assert!(related > 0, "repo findings lost a trybuild pass file");

    // Its test is selected. The rerun does not resolve `p::discount` from a
    // fixture, but it must not say that Cargo leaves the file out.
    for run in ["cold", "warm"] {
        let report = fixture.rerun(PASS_FILE)?;
        assert_eq!(
            report["selector"]["selected_test_count"], 1,
            "{run}: {report}"
        );
        let message = report["limitation"]["message"].as_str().unwrap_or("");
        assert!(!message.contains("does not run"), "{run}: {report}");
    }
    Ok(())
}

#[test]
fn a_file_no_trybuild_runner_selects_gets_no_repo_credit() -> Result<(), String> {
    let no_runner = "#[test]\nfn ui() {}\n";
    let other_glob = RUNNER.replace("pass_*", "other_*");
    let ignored = RUNNER.replace("#[test]", "#[test]\n#[ignore]");
    let compiled_out = RUNNER.replace("#[test]", "#[cfg(any())]\n#[test]");
    let module_out = format!("#[cfg(any())]\nmod off {{\n{RUNNER}}}\n");
    let reasoned = RUNNER.replace("#[test]", "#[test]\n#[ignore = \"reason\"]");
    for runner in [
        no_runner,
        other_glob.as_str(),
        ignored.as_str(),
        compiled_out.as_str(),
        module_out.as_str(),
        reasoned.as_str(),
    ] {
        let fixture = trybuild_crate(runner, "")?;
        assert_eq!(credit_of(&fixture, PASS_FILE)?, (0, 0), "{runner}");
    }
    Ok(())
}

/// A `cfg` or `cfg_attr` that a test build does not settle as off keeps the
/// runner's selection.
#[test]
fn a_gated_but_live_trybuild_runner_keeps_its_repo_credit() -> Result<(), String> {
    let under = |attribute: &str| RUNNER.replace("#[test]", &format!("{attribute}\n#[test]"));
    for runner in [
        under("#[cfg(test)]"),
        under("#[cfg(not(any()))]"),
        under("#[cfg(unix)]"),
        under("#[cfg_attr(miri, ignore)]"),
        format!("mod on {{\n{RUNNER}}}\n"),
    ] {
        let fixture = trybuild_crate(&runner, "")?;
        let (gripped, related) = credit_of(&fixture, PASS_FILE)?;
        assert!(gripped > 0 && related > 0, "{gripped} {related}: {runner}");
    }
    Ok(())
}

#[test]
fn a_pass_file_of_a_switched_off_runner_gets_no_repo_credit() -> Result<(), String> {
    let fixture = trybuild_crate(RUNNER, "[[test]]\nname = \"ui\"\ntest = false\n")?;
    assert_eq!(credit_of(&fixture, PASS_FILE)?, (0, 0));
    assert_rerun_refuses(&fixture, PASS_FILE)?;

    // The same without `test` anywhere in the fixture's text: its registered
    // `main` still follows the runner.
    fixture.write(
        PASS_FILE,
        "fn main() {\n    assert_eq!(p::discount(100), 90);\n}\n",
    )?;
    assert_eq!(credit_of(&fixture, PASS_FILE)?, (0, 0));
    assert_rerun_refuses(&fixture, PASS_FILE)
}

/// A pass file that a compiled target also loads as a module keeps its own
/// `#[test]` when the runner is switched off, so a rerun does not refuse it.
#[test]
fn a_compiled_pass_file_with_its_own_test_is_not_refused() -> Result<(), String> {
    let fixture = trybuild_crate(RUNNER, "[[test]]\nname = \"ui\"\ntest = false\n")?;
    fixture.write(
        PASS_FILE,
        "fn main() {}\n\n#[test]\nfn discount_at_boundary() {\n    assert_eq!(p::discount(100), 90);\n}\n",
    )?;
    fixture.write(
        "tests/loader.rs",
        "#[path = \"ui/pass_a.rs\"]\nmod pass_a;\n",
    )?;
    let report = fixture.rerun(PASS_FILE)?;
    assert_eq!(report["selector"]["selected_test_count"], 1, "{report}");
    let message = report["limitation"]["message"].as_str().unwrap_or("");
    assert!(!message.contains("does not run"), "{report}");
    Ok(())
}

const HARNESS_FILE: &str = "tests/gate/main.rs";

const FLAT_HARNESS_FILE: &str = "tests/gate.rs";

const HARNESS_CONFIG: &str = "[[analysis.test_harnesses]]
registration_id = \"gate\"
target = \"tests/gate/main.rs\"
kind = \"custom_harness\"
adapter = \"libtest_mimic_v1\"
marker = \"libtest_mimic\"
";

/// A directory-style `harness = false` target whose trials assert on
/// `discount`, registered in `ripr.toml` when `registered`.
fn harness_crate(registered: bool) -> Result<Crate, String> {
    harness_crate_at(HARNESS_FILE, registered)
}

fn harness_crate_at(file: &str, registered: bool) -> Result<Crate, String> {
    let fixture = Crate::new("")?;
    fixture.write(
        "Cargo.toml",
        &format!(
            "{MANIFEST}[dev-dependencies]\nlibtest-mimic = \"0.8\"\n[[test]]\nname = \"gate\"\npath = \"{file}\"\nharness = false\n"
        ),
    )?;
    fixture.write(
        file,
        "use libtest_mimic::{Arguments, Trial};

fn main() {
    let args = Arguments::from_args();
    let trials = vec![Trial::test(\"discount_at_boundary\", || {
        assert_eq!(p::discount(100), 90);
        assert_eq!(p::discount(99), 99);
        Ok(())
    })];
    libtest_mimic::run(&args, trials).exit();
}

#[test]
fn never_run_without_libtest() {}
",
    )?;
    if registered {
        fixture.write("ripr.toml", &HARNESS_CONFIG.replace(HARNESS_FILE, file))?;
    }
    Ok(fixture)
}

/// The library entry points take harness registrations from the loaded
/// config, so this one goes through the binary.
fn harness_gripped(fixture: &Crate) -> Result<u64, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--format", "repo-exposure-json", "--root"])
        .arg(&fixture.0)
        .env("RIPR_CACHE_DIR", fixture.0.join("target/ripr-cache"))
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    ["strongly_gripped", "weakly_gripped"]
        .iter()
        .map(|key| {
            report["metrics"][*key]
                .as_u64()
                .ok_or_else(|| format!("no {key}: {report}"))
        })
        .sum()
}

#[test]
fn a_registered_directory_harness_keeps_its_repo_credit() -> Result<(), String> {
    assert!(harness_gripped(&harness_crate(true)?)? > 0);
    Ok(())
}

#[test]
fn an_unregistered_directory_harness_gets_no_repo_credit() -> Result<(), String> {
    let fixture = harness_crate(false)?;
    assert_eq!(harness_gripped(&fixture)?, 0);
    assert_rerun_refuses(&fixture, HARNESS_FILE)
}

/// Commits the fixture, moves the boundary (`>=` to `>`) in a second commit,
/// and returns each `check --base HEAD~1` finding's class and whether it
/// relates the trial.
fn boundary_change_findings(fixture: &Crate) -> Result<Vec<(String, bool)>, String> {
    let git = |args: &[&str]| -> Result<(), String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&fixture.0)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        Ok(())
    };
    git(&["init", "-q"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-q", "-m", "base"])?;
    fixture.write("src/lib.rs", &LIB.replace(">= 100", "> 100"))?;
    git(&["commit", "-q", "-a", "-m", "change"])?;

    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--base", "HEAD~1", "--json", "--root"])
        .arg(&fixture.0)
        .env("RIPR_CACHE_DIR", fixture.0.join("target/ripr-cache"))
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings: {report}"))?;
    findings
        .iter()
        .map(|finding| {
            let class = finding["classification"]
                .as_str()
                .ok_or_else(|| format!("no classification: {finding}"))?;
            let related = finding["related_tests"].as_array().is_some_and(|tests| {
                tests
                    .iter()
                    .any(|test| test["name"] == "discount_at_boundary")
            });
            Ok((class.to_string(), related))
        })
        .collect()
}

#[test]
fn a_diff_reads_a_registered_directory_harness_like_the_flat_form() -> Result<(), String> {
    for file in [HARNESS_FILE, FLAT_HARNESS_FILE] {
        let findings = boundary_change_findings(&harness_crate_at(file, true)?)?;
        assert!(!findings.is_empty(), "{file}");
        assert!(
            findings
                .iter()
                .all(|(class, related)| class == "static_unknown" && *related),
            "{file}: {findings:?}"
        );
    }
    Ok(())
}

#[test]
fn a_diff_gives_an_unregistered_directory_harness_no_credit() -> Result<(), String> {
    let findings = boundary_change_findings(&harness_crate(false)?)?;
    assert!(!findings.is_empty());
    assert!(
        findings
            .iter()
            .all(|(class, related)| class == "no_static_path" && !related),
        "{findings:?}"
    );
    Ok(())
}
