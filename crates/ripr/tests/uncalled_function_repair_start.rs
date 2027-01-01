//! #20755: a new function nothing in the workspace calls gets a repair start
//! for its changed return value, as its changed boundary already did.
//!
//! Controls: a function something calls, a test that invokes a macro ripr
//! cannot see through, and a tail with no value to pin keep the refusal.

#[path = "common/fixture_temp.rs"]
mod fixture_temp;

use fixture_temp::fixture_temp_dir;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"dd\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const TYPE: &str = "pub struct V {\n    pub pre: String,\n}\n\nimpl V {\n";
const NEW: &str = "    pub fn new() -> Self {\n        V { pre: String::new() }\n    }\n}\n";
const ADDED: &str =
    "    pub fn is_prerelease(&self) -> bool {\n        !self.pre.is_empty()\n    }\n\n";
const CALLER: &str = "    pub fn label(&self) -> &'static str {\n        if self.is_prerelease() { \"pre\" } else { \"rel\" }\n    }\n\n";
const TESTS: &str = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn makes() {\n        assert_eq!(V::new().pre.len(), 0);\n    }\n}\n";
const TESTS_MACRO: &str = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    macro_rules! mystery {\n        ($e:expr) => {\n            $e\n        };\n    }\n\n    #[test]\n    fn makes() {\n        assert_eq!(mystery!(V::new().pre.len()), 0);\n    }\n}\n";
const TESTS_OPAQUE_MACRO: &str = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn makes() {\n        assert_eq!(other_crate::mystery!(V::new().pre.len()), 0);\n    }\n}\n";
const NO_START: &str = "no repair start offered";

struct Repo(PathBuf);

impl Repo {
    fn create(added: &str, tests: &str) -> Result<Self, String> {
        Self::create_with(added, tests, &[])
    }

    fn create_with(added: &str, tests: &str, extra: &[(&str, &str)]) -> Result<Self, String> {
        Self::create_from("", added, tests, extra)
    }

    fn create_from(
        old: &str,
        added: &str,
        tests: &str,
        extra: &[(&str, &str)],
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = fixture_temp_dir().join(format!(
            "ripr-uncalled-start-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", CARGO_TOML)?;
        repo.write("src/lib.rs", &format!("{TYPE}{old}{NEW}{tests}"))?;
        for (name, text) in extra {
            repo.write(name, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        repo.write("src/lib.rs", &format!("{TYPE}{added}{NEW}{tests}"))?;
        repo.git(&[
            "commit",
            "-q",
            "--allow-empty",
            "--no-gpg-sign",
            "-am",
            "change",
        ])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn ripr(&self, args: &[&str]) -> Result<String, String> {
        self.run_ripr(args, false)
    }

    /// Like [`Self::ripr`], with the cache trace on standard error.
    fn ripr_traced(&self, args: &[&str]) -> Result<String, String> {
        self.run_ripr(args, true)
    }

    fn run_ripr(&self, args: &[&str], traced: bool) -> Result<String, String> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
        command.current_dir(&self.0).args(args);
        if traced {
            command.env("RIPR_REPO_EXPOSURE_LATENCY_TRACE", "1");
        }
        let output = command.output().map_err(|e| e.to_string())?;
        Ok(format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }

    fn check(&self) -> Result<String, String> {
        self.ripr(&["check", "--base", "HEAD~1"])
    }

    /// The printed `ripr repair <id> ..` command, run as printed.
    fn run_printed_repair(&self, check: &str) -> Result<String, String> {
        let line = check
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("ripr repair "))
            .ok_or_else(|| format!("no repair command printed\n{check}"))?;
        let args: Vec<&str> = line.split_whitespace().skip(1).collect();
        self.ripr(&args)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn offers_repair_start(check: &str) -> bool {
    check
        .lines()
        .any(|line| line.trim_start().starts_with("ripr repair "))
}

#[test]
fn uncalled_function_return_value_gets_a_repair_start() -> Result<(), String> {
    let repo = Repo::create(ADDED, TESTS)?;
    let check = repo.check()?;
    assert!(
        check.contains("Static exposure: no path"),
        "precondition: nothing calls the new function\n{check}"
    );
    assert!(offers_repair_start(&check), "{check}");
    assert!(!check.contains(NO_START), "{check}");
    // The command check prints is one `ripr repair` accepts.
    let repair = repo.run_printed_repair(&check)?;
    assert!(repair.contains("Repair prepared for seam"), "{repair}");
    Ok(())
}

/// The route lookup in `check` reads a few files only. A caller in a file it
/// does not read must still keep the refusal.
#[test]
fn caller_in_another_file_keeps_the_refusal() -> Result<(), String> {
    const OTHER: &str = "pub fn label(v: &crate::V) -> &'static str {\n    if v.is_prerelease() { \"pre\" } else { \"rel\" }\n}\n";
    let repo = Repo::create_with(
        ADDED,
        &format!("\npub mod other;\n{TESTS}"),
        &[("src/other.rs", OTHER)],
    )?;
    let check = repo.check()?;
    assert!(check.contains(NO_START), "{check}");
    assert!(!offers_repair_start(&check), "{check}");
    Ok(())
}

/// `fn r#name` is called as `name(..)`: the bare spelling is a caller. The
/// function and its caller exist at the base, so the changed return value is
/// the only finding and the route lookup is about it.
#[test]
fn raw_identifier_function_called_by_its_bare_name_keeps_the_refusal() -> Result<(), String> {
    const OLD: &str =
        "    pub fn r#is_prerelease(&self) -> bool {\n        self.pre.len() > 1\n    }\n\n";
    const RAW: &str =
        "    pub fn r#is_prerelease(&self) -> bool {\n        !self.pre.is_empty()\n    }\n\n";
    const OTHER: &str = "pub fn label(v: &crate::V) -> &'static str {\n    if v.is_prerelease() { \"pre\" } else { \"rel\" }\n}\n";
    let tests = format!("\npub mod other;\n{TESTS}");
    let repo = Repo::create_from(OLD, RAW, &tests, &[("src/other.rs", OTHER)])?;
    let check = repo.check()?;
    assert!(
        check.contains("src/lib.rs:7"),
        "precondition: the finding is the changed return value\n{check}"
    );
    assert!(!offers_repair_start(&check), "{check}");
    let repair = repo.ripr(&["repair"])?;
    assert!(!repair.contains("Repair prepared for seam"), "{repair}");
    Ok(())
}

#[test]
fn called_function_keeps_the_refusal() -> Result<(), String> {
    let repo = Repo::create(&format!("{ADDED}{CALLER}"), TESTS)?;
    let check = repo.check()?;
    assert!(check.contains(NO_START), "{check}");
    assert!(!offers_repair_start(&check), "{check}");
    Ok(())
}

#[test]
fn neighbouring_opaque_macro_keeps_the_refusal() -> Result<(), String> {
    let repo = Repo::create(ADDED, TESTS_OPAQUE_MACRO)?;
    let check = repo.check()?;
    assert!(check.contains(NO_START), "{check}");
    assert!(!offers_repair_start(&check), "{check}");
    Ok(())
}

/// #17339: a macro defined in full beside the test, which never names the new
/// function, hides nothing, so the start is offered and works.
#[test]
fn macro_defined_beside_the_test_keeps_the_start() -> Result<(), String> {
    let repo = Repo::create(ADDED, TESTS_MACRO)?;
    let repair = repo.run_printed_repair(&repo.check()?)?;
    assert!(repair.contains("Repair prepared for seam"), "{repair}");
    Ok(())
}

/// The route lookup in `check` reads the changed file and the tests listed on
/// the finding. A test elsewhere that hides its calls in a macro leaves the
/// spot undecided for `ripr repair`, so `check` must not print a start that
/// `ripr repair` refuses.
#[test]
fn opaque_macro_in_an_integration_test_prints_no_dead_command() -> Result<(), String> {
    const INTEGRATION: &str = "use dd::V;\n\n#[test]\nfn makes_one() {\n    other_crate::drive!();\n    assert_eq!(V::new().pre.len(), 0);\n}\n";
    let repo = Repo::create_with(ADDED, TESTS, &[("tests/t.rs", INTEGRATION)])?;
    let check = repo.check()?;
    assert!(
        check.contains("(unreferenced in workspace)"),
        "precondition: check reads the function as uncalled\n{check}"
    );
    assert!(check.contains(NO_START), "{check}");
    assert!(!offers_repair_start(&check), "{check}");
    let repair = repo.ripr(&["repair"])?;
    assert!(!repair.contains("Repair prepared for seam"), "{repair}");
    Ok(())
}

/// Without the macro the same integration test keeps the start, and the
/// printed command prepares it.
#[test]
fn plain_integration_test_keeps_the_start() -> Result<(), String> {
    const INTEGRATION: &str =
        "use dd::V;\n\n#[test]\nfn makes_one() {\n    assert_eq!(V::new().pre.len(), 0);\n}\n";
    let repo = Repo::create_with(ADDED, TESTS, &[("tests/t.rs", INTEGRATION)])?;
    let repair = repo.run_printed_repair(&repo.check()?)?;
    assert!(repair.contains("Repair prepared for seam"), "{repair}");
    Ok(())
}

/// #20863: discovery skips some paths that a `mod` still mounts. A caller
/// there is compiled code, so the function is not unreferenced. The skipped
/// files are read from disk as text, whatever mounts them.
#[test]
fn caller_in_a_mounted_file_discovery_skips_keeps_the_refusal() -> Result<(), String> {
    const OTHER: &str = "pub fn label(v: &crate::V) -> &'static str {\n    if v.is_prerelease() { \"pre\" } else { \"rel\" }\n}\n";
    for (module, file) in [
        ("pub mod generated;", "src/generated.rs"),
        ("pub mod fixtures;", "src/fixtures/mod.rs"),
        (
            "pub mod outer {\n    pub mod generated;\n}",
            "src/outer/generated.rs",
        ),
        (
            "#[path = \"generated.rs\"]\npub mod made;",
            "src/generated.rs",
        ),
    ] {
        let repo = Repo::create_with(ADDED, &format!("\n{module}\n{TESTS}"), &[(file, OTHER)])?;
        let check = repo.check()?;
        assert!(check.contains("Static exposure:"), "{module}: {check}");
        assert!(
            !check.contains("unreferenced in workspace"),
            "{module}: {check}"
        );
        assert!(!offers_repair_start(&check), "{module}: {check}");
    }
    Ok(())
}

/// Modules with no caller in them do not withhold the start: a plain one,
/// one inside an inline module, and one in a file discovery skips.
#[test]
fn modules_without_a_caller_keep_the_start() -> Result<(), String> {
    const PLAIN: &str = "pub fn unrelated() -> u8 {\n    7\n}\n";
    for (module, file, text) in [
        ("pub mod other;", "src/other.rs", PLAIN),
        (
            "pub mod outer {\n    pub mod inner;\n}",
            "src/outer/inner.rs",
            PLAIN,
        ),
        // A skipped file that does not name the function withholds nothing.
        ("pub mod generated;", "src/generated.rs", PLAIN),
    ] {
        let repo = Repo::create_with(ADDED, &format!("\n{module}\n{TESTS}"), &[(file, text)])?;
        let check = repo.check()?;
        assert!(
            check.contains("unreferenced in workspace"),
            "{module}: {check}"
        );
        assert!(offers_repair_start(&check), "{module}: {check}");
    }
    Ok(())
}

/// A repo-wide report stores what it read, and no cache key covers a file that
/// discovery skips. A caller added there afterwards still withdraws the start,
/// as one in an indexed file does.
#[test]
fn stored_result_does_not_outlive_a_caller_added_to_a_skipped_file() -> Result<(), String> {
    const PLAIN: &str = "pub fn unrelated() -> u8 {\n    7\n}\n";
    const CALLS: &str = "pub fn label(v: &crate::V) -> bool {\n    v.is_prerelease()\n}\n";
    const REPORT: [&str; 5] = ["check", "--mode", "ready", "--format", "repo-exposure-json"];
    // The claim about `is_prerelease`; `label` below has no caller either.
    const CLAIM: &str =
        "\"value\": \"!self.pre.is_empty()\", \"reason\": \"nothing in the workspace calls";
    const HIT: &str = "phase=total status=cache_hit";
    for name in ["generated", "other"] {
        let file = format!("src/{name}.rs");
        let module = format!("\npub mod {name};\n{TESTS}");
        let repo = Repo::create_with(ADDED, &module, &[(&file, PLAIN)])?;
        let check = repo.check()?;
        for run in ["first", "stored"] {
            let report = repo.ripr_traced(&REPORT)?;
            assert!(report.contains(CLAIM), "{file}, {run}: {report}");
            // The second run must be served from the store, or the test
            // proves nothing. A build from an uncommitted tree stores under
            // a per-process identity and fails here: commit first.
            assert_eq!(
                report.contains(HIT),
                run == "stored",
                "{file}, {run}: {report}"
            );
        }
        let repair = repo.run_printed_repair(&check)?;
        assert!(repair.contains("Repair prepared"), "{file}: {repair}");

        // A second name for the defining file is no caller. The new file
        // listing is computed once, and that result is then served: a
        // re-read that took the link for a caller would compute every time.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("lib.rs", repo.0.join("src/alias.rs"))
                .map_err(|e| e.to_string())?;
            repo.ripr_traced(&REPORT)?;
            let report = repo.ripr_traced(&REPORT)?;
            assert!(report.contains(CLAIM), "{file}, alias: {report}");
            assert!(report.contains(HIT), "{file}, alias: {report}");
            std::fs::remove_file(repo.0.join("src/alias.rs")).map_err(|e| e.to_string())?;
        }

        repo.write(&file, CALLS)?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "--amend", "-am", "caller"])?;
        let report = repo.ripr(&REPORT)?;
        assert!(!report.contains(CLAIM), "{file}: {report}");
        let repair = repo.run_printed_repair(&check)?;
        assert!(!repair.contains("Repair prepared"), "{file}: {repair}");
    }
    Ok(())
}

/// A tail with no value to pin gets no start from any command.
#[test]
fn unpinnable_returns_get_no_start() -> Result<(), String> {
    for tail in [
        "todo!()",
        "unimplemented!()",
        "unreachable!()",
        "panic!(\"no {}\", self.pre)",
        "std::process::exit(1)",
    ] {
        let added =
            format!("    pub fn is_prerelease(&self) -> bool {{\n        {tail}\n    }}\n\n");
        assert_no_start(&Repo::create(&added, TESTS)?, tail)?;
    }
    Ok(())
}

/// `ripr check` leaves a workspace member that does not depend on the changed
/// one out of its default run, so it cannot say nothing calls the function.
/// `ripr pilot` reads the whole workspace and prints a start: that command must
/// prepare the repair, not refuse on check's narrower reading.
#[test]
fn pilot_start_beside_an_unrelated_member_is_accepted() -> Result<(), String> {
    const MEMBERS: &str = "[package]\nname = \"dd\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"other\"]\n";
    const OTHER: &str = "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let repo = Repo::create_with(
        ADDED,
        TESTS,
        &[
            ("Cargo.toml", MEMBERS),
            ("other/Cargo.toml", OTHER),
            ("other/src/lib.rs", "pub fn two() -> u32 {\n    2\n}\n"),
        ],
    )?;
    let pilot = repo.ripr(&["pilot"])?;
    let command = pilot
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("repair this gap: ripr "))
        .ok_or_else(|| format!("no repair command printed\n{pilot}"))?;
    let args: Vec<&str> = command.split_whitespace().collect();
    let repair = repo.ripr(&args)?;
    assert!(!repair.contains("refusal code="), "{repair}");
    let bare = repo.ripr(&["repair"])?;
    assert!(!bare.contains("offers no repair start"), "{bare}");
    Ok(())
}

/// No test can name a function nested in another function's body.
#[test]
fn nested_function_gets_no_start() -> Result<(), String> {
    const OLD: &str = "    pub fn outer(&self) -> u32 {\n        fn inner(n: u32) -> u32 {\n            n * 2\n        }\n        3\n    }\n\n";
    for old in [OLD, &OLD.replace("fn inner(n: u32) -> u32 {\n            n * 2\n        }", "struct S;\n        impl S {\n            fn inner(n: u32) -> u32 {\n                n * 2\n            }\n        }")] {
        let repo = Repo::create_from(old, &old.replace("n * 2", "n * 5"), TESTS, &[])?;
        let check = repo.check()?;
        assert!(
            check.contains("(unreferenced in workspace)"),
            "precondition: the nested function is the finding\n{check}"
        );
        assert_no_start(&repo, "nested")?;
    }
    Ok(())
}

/// A function that takes a callback and returns nothing has no value to pin,
/// whatever arrow its signature holds, and code under `bin/` keeps the refusal
/// from every command.
#[test]
fn no_returned_value_and_program_entries_get_no_start() -> Result<(), String> {
    let unit = "    pub fn w(&self, f: impl Fn() -> u32) {\n        drop(f())\n    }\n\n";
    assert_no_start(&Repo::create(unit, TESTS)?, "unit")?;

    let repo = Repo::create_with("", TESTS, &[("src/bin/tool.rs", BIN)])?;
    repo.write(
        "src/bin/tool.rs",
        &format!("fn dbl(x: u32) -> u32 {{\n    x * 2\n}}\n{BIN}"),
    )?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-am", "bin"])?;
    assert_no_start(&repo, "bin")
}

const BIN: &str = "fn main() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {\n        assert_eq!(1, 1);\n    }\n}\n";

fn assert_no_start(repo: &Repo, case: &str) -> Result<(), String> {
    let check = repo.check()?;
    assert!(!offers_repair_start(&check), "{case}\n{check}");
    let repair = repo.ripr(&["repair"])?;
    assert!(
        !repair.contains("Repair prepared for seam"),
        "{case}\n{repair}"
    );
    Ok(())
}
