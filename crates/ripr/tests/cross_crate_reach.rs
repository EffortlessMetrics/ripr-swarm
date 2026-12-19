//! #11401: a test in one workspace crate that reaches a change through that
//! crate's function, which calls a function of another workspace crate.
//!
//! The audit case: `wscore::discount` changed `price > 100` to `price >= 100`,
//! `app::checkout` returns `wscore::discount(price)`, and the only test is
//! `assert_eq!(checkout(100), 90)` in `app/tests`. The boundary input 100 goes
//! straight through `checkout` and the exact `== 90` pin notices the change,
//! so `ripr check` reads it as noticed instead of "no static path".
//!
//! Every negative changes ONE thing from that positive and keeps the changed
//! owner and line the same, so none of them can pass for a different reason.
//! The first test of each family asserts the generated fixture itself (the
//! finding is on `wscore/src/lib.rs:2`, `price >= 100`) before any claim.
//!
//! Bare `ripr repair` reads the same change through its own seam producer,
//! which does not follow a call into another crate. It asks `ripr check` about
//! the changed spot (slice 2 of #11401), so repair says the change is already
//! noticed exactly when check does, and never starts beside that test. Where
//! check does not read the change as noticed, repair keeps its own answer.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const ROOT_TOML: &str = "[workspace]\nmembers = [\"wscore\", \"app\"]\nresolver = \"2\"\n";
const WSCORE_TOML: &str = "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const APP_TOML: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nwscore = { path = \"../wscore\" }\n";

const RENAMED_APP_TOML: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\ndisc = { path = \"../wscore\", package = \"wscore\" }\n";
const RENAMED_APP_LIB: &str =
    "pub fn checkout(price: u32) -> u32 {\n    disc::discount(price)\n}\n";

/// The audit caller with the callee imported by name and called bare.
fn bare_lib(import: &str) -> String {
    format!("{import}\n\npub fn checkout(price: u32) -> u32 {{\n    discount(price)\n}}\n")
}

const WSCORE_OLD: &str = "pub fn discount(price: u32) -> u32 {\n    if price > 100 {\n        price - 10\n    } else {\n        price\n    }\n}\n";
const WSCORE_NEW: &str = "pub fn discount(price: u32) -> u32 {\n    if price >= 100 {\n        price - 10\n    } else {\n        price\n    }\n}\n";
const APP_LIB: &str = "pub fn checkout(price: u32) -> u32 {\n    wscore::discount(price)\n}\n";
const APP_TEST: &str = "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(100), 90);\n}\n";

/// The plain summary fragments the check screen prints.
const NOTICED: &str = "1 appear noticed by tests";
const NOT_NOTICED: &str = "0 appear noticed by tests";
/// #17614: the merged identity gate's reading of an inline re-export import.
const INLINE_REEXPORT: &str = "0 appear noticed by tests, 1 partly noticed";
const NO_PATH: &str = "1 no test path";
const UNCLEAR: &str = "1 unclear";

/// The files of one workspace on `main`; `wscore/src/lib.rs` changes on
/// `feature` from `WSCORE_OLD` to `WSCORE_NEW`.
struct Case {
    files: Vec<(&'static str, String)>,
    /// The file `feature` rewrites, and its text there.
    changed: (&'static str, String),
    /// Where the finding must sit on the check screen.
    location: &'static str,
}

impl Case {
    fn audit() -> Self {
        Self {
            files: vec![
                ("Cargo.toml", ROOT_TOML.to_string()),
                ("wscore/Cargo.toml", WSCORE_TOML.to_string()),
                ("wscore/src/lib.rs", WSCORE_OLD.to_string()),
                ("app/Cargo.toml", APP_TOML.to_string()),
                ("app/src/lib.rs", APP_LIB.to_string()),
                ("app/tests/t.rs", APP_TEST.to_string()),
            ],
            changed: ("wscore/src/lib.rs", WSCORE_NEW.to_string()),
            location: "./wscore/src/lib.rs:2",
        }
    }

    /// The audit case with the callee in `wscore/src/<file>` under the public
    /// module declared by `lib_rs`, called as `wscore::<path>::discount`.
    fn in_file(lib_rs: &str, file: &'static str, path: &str) -> Self {
        let mut case = Self::audit()
            .with("wscore/src/lib.rs", lib_rs)
            .with(file, WSCORE_OLD)
            .with(
                "app/src/lib.rs",
                &format!("pub fn checkout(price: u32) -> u32 {{\n    wscore::{path}::discount(price)\n}}\n"),
            );
        case.changed = (file, WSCORE_NEW.to_string());
        case.location = match file {
            "wscore/src/pricing.rs" => "./wscore/src/pricing.rs:2",
            _ => "./wscore/src/pricing/rules.rs:2",
        };
        case
    }

    /// app -> mid -> wscore: `app` depends on `mid` only, `mid` on `wscore`.
    fn chain() -> Self {
        Self::audit()
            .with(
                "Cargo.toml",
                "[workspace]\nmembers = [\"wscore\", \"mid\", \"app\"]\nresolver = \"2\"\n",
            )
            .with(
                "mid/Cargo.toml",
                "[package]\nname = \"mid\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nwscore = { path = \"../wscore\" }\n",
            )
            .with("mid/src/lib.rs", APP_LIB)
            .with(
                "app/Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nmid = { path = \"../mid\" }\n",
            )
            .with(
                "app/src/lib.rs",
                "pub fn run(price: u32) -> u32 {\n    mid::checkout(price)\n}\n",
            )
            .with(
                "app/tests/t.rs",
                "use app::run;\n\n#[test]\nfn run_discounts() {\n    assert_eq!(run(100), 90);\n}\n",
            )
    }

    /// Replace (or add) one file of the base commit.
    fn with(mut self, path: &'static str, text: &str) -> Self {
        match self.files.iter_mut().find(|(name, _)| *name == path) {
            Some(entry) => entry.1 = text.to_string(),
            None => self.files.push((path, text.to_string())),
        }
        self
    }

    /// Drop one file from the base commit.
    fn without(mut self, path: &str) -> Self {
        self.files.retain(|(name, _)| *name != path);
        self
    }
}

struct Repo(PathBuf);

impl Repo {
    fn create(case: &Case) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-cross-crate-reach-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        for (path, text) in &case.files {
            repo.write(path, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.git(&["branch", "-M", "main"])?;
        repo.git(&["checkout", "-qb", "feature"])?;
        repo.write(case.changed.0, &case.changed.1)?;
        repo.git(&["commit", "-qam", "change"])?;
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

    fn ripr(&self, args: &[&str]) -> Result<Output, String> {
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())
    }

    /// The `ripr check` screen with `extra` flags added.
    fn check(&self, extra: &[&str]) -> Result<String, String> {
        let mut args = vec!["check", "--base", "main"];
        args.extend_from_slice(extra);
        Ok(text(&self.ripr(&args)?))
    }

    /// Bare `ripr repair`: whether it started, and its text.
    fn repair(&self) -> Result<(bool, String), String> {
        let output = self.ripr(&["repair", "--root", "."])?;
        Ok((output.status.success(), text(&output)))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The id after `ripr repair ` on the check screen, if check offers a start.
fn check_start_id(check: &str) -> Option<&str> {
    check.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix("ripr repair ")?;
        let id = rest.split_whitespace().next()?;
        (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
    })
}

/// The fixture built what the test says it did: one finding, on the changed
/// comparison in `wscore`.
fn assert_changed_subject(case: &str, check: &str) -> Result<(), String> {
    assert_changed_subject_at(case, check, "./wscore/src/lib.rs:2")
}

fn assert_changed_subject_at(case: &str, check: &str, location: &str) -> Result<(), String> {
    if !check.contains(&format!("File: {location}"))
        || !check.contains("Changed behavior: price >= 100")
        || !check.contains("1 changed behavior checked")
    {
        return Err(format!(
            "{case}: the finding must be the changed `price >= 100` in wscore:\n{check}"
        ));
    }
    Ok(())
}

/// Neither command may start a repair: check offers no start, bare repair
/// does not start.
fn assert_no_repair_start(case: &str, repo: &Repo, check: &str) -> Result<(), String> {
    if let Some(id) = check_start_id(check) {
        return Err(format!("{case}: check must not offer `ripr repair {id}`"));
    }
    let (started, repair) = repo.repair()?;
    if started {
        return Err(format!("{case}: bare repair must not start:\n{repair}"));
    }
    Ok(())
}

/// The unit test of the owner's package: it calls the changed function far from
/// the boundary, so it reaches the change without pinning it.
const OWNER_PACKAGE_TEST: &str = "use wscore::discount;\n\n#[test]\nfn small_price_is_unchanged() {\n    assert_eq!(discount(5), 5);\n}\n";

/// Bare repair does not start and says the changed code is already noticed,
/// in the words check's agreement uses, with no leftover "could not establish"
/// or "missing evidence" claim.
fn assert_repair_says_noticed(case: &str, repo: &Repo) -> Result<(), String> {
    let (started, repair) = repo.repair()?;
    if started
        || !repair.contains("Nothing to do for this change")
        || !repair.contains("reads this changed code as already noticed by a test")
        || repair.contains("could not establish")
        || repair.contains("missing evidence")
        || repair.contains("repair route not ready")
    {
        return Err(format!(
            "{case}: bare repair must say the change is already noticed and not start:\n{repair}"
        ));
    }
    Ok(())
}

/// A negative with an open gap: check reads the change as partly noticed and
/// offers a start, and bare repair starts that same repair.
fn assert_open_gap_starts(case: &str, base: Case) -> Result<(), String> {
    let repo = Repo::create(&base)?;
    let check = repo.check(&[])?;
    assert_changed_subject_at(case, &check, base.location)?;
    if check.contains(NOTICED) || !check.contains("1 partly noticed") {
        return Err(format!("{case}: check must read a partial gap:\n{check}"));
    }
    let Some(id) = check_start_id(&check) else {
        return Err(format!("{case}: check must offer a repair start:\n{check}"));
    };
    let id = id.to_string();
    let (started, repair) = repo.repair()?;
    if !started || !repair.contains(&id) {
        return Err(format!(
            "{case}: bare repair must start the repair check names ({id}):\n{repair}"
        ));
    }
    Ok(())
}

/// A negative: the same changed line, read as `summary_part`, never as noticed,
/// and no repair start anywhere.
fn assert_not_noticed(case: &str, base: Case, summary_part: &str) -> Result<(), String> {
    let repo = Repo::create(&base)?;
    let check = repo.check(&[])?;
    assert_changed_subject_at(case, &check, base.location)?;
    if !check.contains(NOT_NOTICED) || check.contains(NOTICED) || !check.contains(summary_part) {
        return Err(format!(
            "{case}: must not read as noticed, and must read `{summary_part}`:\n{check}"
        ));
    }
    assert_no_repair_start(case, &repo, &check)
}

/// A positive: check reads the changed line as noticed and exposed, offers no
/// start, and bare repair says the change is already noticed.
fn assert_noticed(case: &str, base: Case) -> Result<(), String> {
    let repo = Repo::create(&base)?;
    let check = repo.check(&[])?;
    assert_changed_subject_at(case, &check, base.location)?;
    if !check.contains(NOTICED) || !check.contains("Static exposure: exposed") {
        return Err(format!("{case}: must read noticed and exposed:\n{check}"));
    }
    assert_no_repair_start(case, &repo, &check)?;
    assert_repair_says_noticed(case, &repo)
}

#[test]
fn boundary_pin_through_another_crates_function_is_noticed_by_check() -> Result<(), String> {
    let repo = Repo::create(&Case::audit())?;
    let check = repo.check(&[])?;
    assert_changed_subject("audit", &check)?;
    if !check.contains(NOTICED)
        || !check.contains("Static exposure: exposed")
        || !check.contains("Related test: app/tests/t.rs:4 checkout_discounts")
    {
        return Err(format!(
            "the checkout(100) == 90 pin must read noticed:\n{check}"
        ));
    }
    // Nothing is left to repair: no start from check, none from bare repair.
    assert_no_repair_start("audit", &repo, &check)
}

#[test]
fn narrow_check_modes_that_leave_the_test_out_claim_nothing() -> Result<(), String> {
    // The unchanged `app` test is outside these modes' evidence, so they must
    // not read it as noticed, and must not claim a definite no-path either: the
    // search never ran there, so the honest reading is unclear (#5316). As
    // always, they offer no start.
    for extra in [&["--no-unchanged-tests"][..], &["--mode", "instant"][..]] {
        let repo = Repo::create(&Case::audit())?;
        let check = repo.check(extra)?;
        assert_changed_subject(&format!("audit {extra:?}"), &check)?;
        if check.contains(NOTICED) || check.contains(NO_PATH) || !check.contains(UNCLEAR) {
            return Err(format!(
                "{extra:?}: the unread test must read as unclear, neither noticed nor no-path:\n{check}"
            ));
        }
        if !check.contains("partial index reach abstains") {
            return Err(format!(
                "{extra:?}: the unclear reading must name the partial-index limit:\n{check}"
            ));
        }
        assert_no_repair_start(&format!("audit {extra:?}"), &repo, &check)?;
        // Bare repair takes no mode: it reads the whole workspace, as the
        // default check does, so it names the same noticed change.
        assert_repair_says_noticed(&format!("audit {extra:?}"), &repo)?;
    }
    Ok(())
}

#[test]
fn bare_repair_agrees_the_audit_case_is_already_noticed() -> Result<(), String> {
    let repo = Repo::create(&Case::audit())?;
    let check = repo.check(&[])?;
    assert_changed_subject("audit", &check)?;
    if !check.contains(NOTICED) {
        return Err(format!(
            "precondition: check reads the pin as noticed:\n{check}"
        ));
    }
    assert_repair_says_noticed("audit", &repo)
}

#[test]
fn an_unrelated_test_in_the_owners_package_does_not_start_a_repair_beside_the_pin()
-> Result<(), String> {
    // `wscore/tests/other.rs` calls `discount` at an input far from the
    // boundary. It reaches the changed code but does not pin it, so the seam
    // looked open and repair started beside the `checkout(100) == 90` pin.
    let case = Case::audit().with("wscore/tests/other.rs", OWNER_PACKAGE_TEST);
    let repo = Repo::create(&case)?;
    let check = repo.check(&[])?;
    assert_changed_subject("unrelated test", &check)?;
    if !check.contains(NOTICED) || check_start_id(&check).is_some() {
        return Err(format!(
            "check must read the pin as noticed and offer no start:\n{check}"
        ));
    }
    assert_repair_says_noticed("unrelated test", &repo)
}

#[test]
fn an_unrelated_test_beside_a_pin_off_the_boundary_still_starts_the_same_repair()
-> Result<(), String> {
    // One change from the test above: the cross-crate pin is at 150, not 100.
    // Nothing notices the boundary, so check and repair both offer the start.
    assert_open_gap_starts(
        "off the boundary",
        Case::audit()
            .with("wscore/tests/other.rs", OWNER_PACKAGE_TEST)
            .with(
                "app/tests/t.rs",
                "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(150), 140);\n}\n",
            ),
    )
}

#[test]
fn an_unrelated_test_beside_a_loose_cross_crate_check_still_starts_the_same_repair()
-> Result<(), String> {
    assert_open_gap_starts(
        "loose check",
        Case::audit()
            .with("wscore/tests/other.rs", OWNER_PACKAGE_TEST)
            .with(
                "app/tests/t.rs",
                "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert!(checkout(100) > 0);\n}\n",
            ),
    )
}

#[test]
fn an_unrelated_test_beside_a_renamed_loose_check_still_starts_the_same_repair()
-> Result<(), String> {
    // The renamed dependency is followed now; one change from the noticed
    // renamed case below (the pin is loose) keeps the gap and the start.
    assert_open_gap_starts(
        "renamed dependency, loose check",
        Case::audit()
            .with("wscore/tests/other.rs", OWNER_PACKAGE_TEST)
            .with("app/Cargo.toml", RENAMED_APP_TOML)
            .with("app/src/lib.rs", RENAMED_APP_LIB)
            .with(
                "app/tests/t.rs",
                "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert!(checkout(100) > 0);\n}\n",
            ),
    )
}

#[test]
fn an_unrelated_test_beside_a_changed_argument_still_starts_the_same_repair() -> Result<(), String>
{
    assert_open_gap_starts(
        "transformed argument",
        Case::audit()
            .with("wscore/tests/other.rs", OWNER_PACKAGE_TEST)
            .with(
                "app/src/lib.rs",
                "pub fn checkout(price: u32) -> u32 {\n    wscore::discount(price + 1)\n}\n",
            ),
    )
}

#[test]
fn an_argument_the_intermediate_function_changes_is_not_noticed() -> Result<(), String> {
    // `checkout(100)` hands 101 to `discount`, so the boundary input is not
    // the one the test pins.
    assert_not_noticed(
        "transformed argument",
        Case::audit().with(
            "app/src/lib.rs",
            "pub fn checkout(price: u32) -> u32 {\n    wscore::discount(price + 1)\n}\n",
        ),
        "1 found",
    )
}

#[test]
fn a_result_the_intermediate_function_changes_is_not_noticed() -> Result<(), String> {
    // The pin `== 91` is on `discount(..) + 1`, not on what `discount` returns.
    assert_not_noticed(
        "transformed result",
        Case::audit()
            .with(
                "app/src/lib.rs",
                "pub fn checkout(price: u32) -> u32 {\n    wscore::discount(price) + 1\n}\n",
            )
            .with(
                "app/tests/t.rs",
                "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(100), 91);\n}\n",
            ),
        "1 found",
    )
}

#[test]
fn a_loose_check_is_not_an_exact_pin() -> Result<(), String> {
    assert_not_noticed(
        "loose check",
        Case::audit().with(
            "app/tests/t.rs",
            "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert!(checkout(100) > 0);\n}\n",
        ),
        "1 found",
    )
}

#[test]
fn an_input_off_the_boundary_is_not_noticed() -> Result<(), String> {
    assert_not_noticed(
        "off the boundary",
        Case::audit().with(
            "app/tests/t.rs",
            "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(150), 140);\n}\n",
        ),
        "1 found",
    )
}

#[test]
fn a_renamed_dependency_is_noticed_by_check_and_repair() -> Result<(), String> {
    // `disc = { path = "../wscore", package = "wscore" }`: the call is spelled
    // through the key, `disc::discount(price)`.
    let repo = Repo::create(
        &Case::audit()
            .with("app/Cargo.toml", RENAMED_APP_TOML)
            .with("app/src/lib.rs", RENAMED_APP_LIB),
    )?;
    let check = repo.check(&[])?;
    assert_changed_subject("renamed dependency", &check)?;
    if !check.contains(NOTICED) || !check.contains("Static exposure: exposed") {
        return Err(format!("a renamed dependency must read noticed:\n{check}"));
    }
    assert_no_repair_start("renamed dependency", &repo, &check)?;
    assert_repair_says_noticed("renamed dependency", &repo)
}

#[test]
fn a_renamed_dependency_spelled_by_its_package_name_is_not_followed() -> Result<(), String> {
    // Same renamed manifest, but the call still says `wscore::`, which the
    // rename removed from the caller's namespace.
    assert_not_noticed(
        "package name after rename",
        Case::audit().with("app/Cargo.toml", RENAMED_APP_TOML),
        NO_PATH,
    )
}

#[test]
fn a_dependency_reachable_under_two_names_is_ambiguous() -> Result<(), String> {
    assert_not_noticed(
        "two names for one package",
        Case::audit()
            .with(
                "app/Cargo.toml",
                &format!("{APP_TOML}disc = {{ path = \"../wscore\", package = \"wscore\" }}\n"),
            )
            .with("app/src/lib.rs", RENAMED_APP_LIB),
        NO_PATH,
    )
}

#[test]
fn a_rename_that_points_at_another_package_is_not_followed() -> Result<(), String> {
    // `disc` is the other crate; `wscore` is not in the caller's namespace as
    // the changed package.
    assert_not_noticed(
        "rename to another package",
        Case::audit()
            .with(
                "Cargo.toml",
                "[workspace]\nmembers = [\"wscore\", \"app\", \"legacy\"]\nresolver = \"2\"\n",
            )
            .with(
                "legacy/Cargo.toml",
                "[package]\nname = \"legacy\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )
            .with("legacy/src/lib.rs", "pub fn other() {}\n")
            .with(
                "app/Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\ndisc = { path = \"../legacy\", package = \"legacy\" }\n",
            )
            .with("app/src/lib.rs", RENAMED_APP_LIB),
        NO_PATH,
    )
}

#[test]
fn a_dev_dependency_edge_keeps_the_earlier_no_path_answer() -> Result<(), String> {
    // Library code cannot see a dev-dependency, so the call is not an edge.
    assert_not_noticed(
        "dev dependency only",
        Case::audit().with(
            "app/Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\nwscore = { path = \"../wscore\" }\n",
        ),
        NO_PATH,
    )
}

#[test]
fn a_same_named_function_in_another_crate_keeps_the_earlier_no_path_answer() -> Result<(), String> {
    assert_not_noticed(
        "same name elsewhere",
        Case::audit()
            .with(
                "Cargo.toml",
                "[workspace]\nmembers = [\"wscore\", \"app\", \"legacy\"]\nresolver = \"2\"\n",
            )
            .with(
                "legacy/Cargo.toml",
                "[package]\nname = \"legacy\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )
            .with(
                "legacy/src/lib.rs",
                "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
            ),
        NO_PATH,
    )
}

#[test]
fn a_bare_call_after_a_use_by_name_is_noticed_by_check_and_repair() -> Result<(), String> {
    for (label, import) in [
        ("single use", "use wscore::discount;"),
        ("list use", "use wscore::{self, discount};"),
    ] {
        let repo = Repo::create(&Case::audit().with("app/src/lib.rs", &bare_lib(import)))?;
        let check = repo.check(&[])?;
        assert_changed_subject(label, &check)?;
        if !check.contains(NOTICED) || !check.contains("Static exposure: exposed") {
            return Err(format!(
                "{label}: the imported bare call must read noticed:\n{check}"
            ));
        }
        assert_no_repair_start(label, &repo, &check)?;
        assert_repair_says_noticed(label, &repo)?;
    }
    Ok(())
}

#[test]
fn a_bare_call_after_a_use_of_a_renamed_dependency_is_noticed() -> Result<(), String> {
    let repo = Repo::create(
        &Case::audit()
            .with("app/Cargo.toml", RENAMED_APP_TOML)
            .with("app/src/lib.rs", &bare_lib("use disc::discount;")),
    )?;
    let check = repo.check(&[])?;
    assert_changed_subject("renamed and imported", &check)?;
    if !check.contains(NOTICED) {
        return Err(format!("renamed + imported must read noticed:\n{check}"));
    }
    assert_repair_says_noticed("renamed and imported", &repo)
}

#[test]
fn an_imported_bare_call_keeps_the_argument_and_pin_rules() -> Result<(), String> {
    let lib = bare_lib("use wscore::discount;");
    let shifted = lib.replace("discount(price)\n", "discount(price + 1)\n");
    assert_ne!(lib, shifted, "the fixture must change the argument");
    assert_not_noticed(
        "imported, transformed argument",
        Case::audit().with("app/src/lib.rs", &shifted),
        "1 found",
    )?;
    assert_not_noticed(
        "imported, off the boundary",
        Case::audit().with("app/src/lib.rs", &lib).with(
            "app/tests/t.rs",
            "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(150), 140);\n}\n",
        ),
        "1 found",
    )
}

#[test]
fn a_glob_import_does_not_name_the_function() -> Result<(), String> {
    assert_not_noticed(
        "glob import",
        Case::audit().with("app/src/lib.rs", &bare_lib("use wscore::*;")),
        NO_PATH,
    )
}

#[test]
fn an_aliased_or_nested_import_does_not_name_the_function() -> Result<(), String> {
    for (label, lib) in [
        (
            "alias",
            "use wscore::discount as disc;\n\npub fn checkout(price: u32) -> u32 {\n    disc(price)\n}\n".to_string(),
        ),
        (
            "alias, original name called",
            bare_lib("use wscore::discount as disc;"),
        ),
        (
            "import inside the function",
            "pub fn checkout(price: u32) -> u32 {\n    use wscore::discount;\n    discount(price)\n}\n".to_string(),
        ),
        (
            "import under cfg",
            bare_lib("#[cfg(test)]\nuse wscore::discount;"),
        ),
    ] {
        assert_not_noticed(label, Case::audit().with("app/src/lib.rs", &lib), NO_PATH)?;
    }
    Ok(())
}

#[test]
fn a_name_that_rebinds_the_crate_segment_stops_the_imported_call() -> Result<(), String> {
    for (label, prefix) in [
        ("use as crate name", "use legacy as wscore;\n"),
        (
            "use crate path as crate name",
            "use crate::shim as wscore;\n",
        ),
        ("struct of the crate name", "struct wscore;\n"),
        ("enum of the crate name", "enum wscore {\n    One,\n}\n"),
    ] {
        let lib = bare_lib(&format!("{prefix}use wscore::discount;"));
        assert_not_noticed(label, Case::audit().with("app/src/lib.rs", &lib), NO_PATH)?;
    }
    Ok(())
}

#[test]
fn a_struct_field_named_like_the_function_does_not_stop_the_imported_call() -> Result<(), String> {
    let lib = format!(
        "{}\npub struct Rates {{\n    pub discount: u32,\n}}\n",
        bare_lib("use wscore::discount;")
    );
    let repo = Repo::create(&Case::audit().with("app/src/lib.rs", &lib))?;
    let check = repo.check(&[])?;
    assert_changed_subject("field named like the callee", &check)?;
    if !check.contains(NOTICED) {
        return Err(format!("a field is not a rebinding:\n{check}"));
    }
    assert_repair_says_noticed("field named like the callee", &repo)
}

#[test]
fn a_local_function_of_the_same_name_shadows_the_import() -> Result<(), String> {
    // The call may mean the local `discount`, which `price` never reaches
    // `wscore` through.
    assert_not_noticed(
        "local shadow",
        Case::audit().with(
            "app/src/lib.rs",
            &format!(
                "{}\nfn discount(price: u32) -> u32 {{\n    price\n}}\n",
                bare_lib("use wscore::discount;")
            ),
        ),
        NO_PATH,
    )?;
    // A local binding of the name inside the caller.
    assert_not_noticed(
        "local binding",
        Case::audit().with(
            "app/src/lib.rs",
            "use wscore::discount;\n\npub fn checkout(price: u32) -> u32 {\n    let discount = |p: u32| p;\n    discount(price)\n}\n",
        ),
        NO_PATH,
    )
}

#[test]
fn a_name_that_exists_in_two_crates_is_ambiguous_even_when_imported() -> Result<(), String> {
    assert_not_noticed(
        "same name elsewhere, imported",
        Case::audit()
            .with("app/src/lib.rs", &bare_lib("use wscore::discount;"))
            .with(
                "Cargo.toml",
                "[workspace]\nmembers = [\"wscore\", \"app\", \"legacy\"]\nresolver = \"2\"\n",
            )
            .with(
                "legacy/Cargo.toml",
                "[package]\nname = \"legacy\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )
            .with(
                "legacy/src/lib.rs",
                "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
            ),
        NO_PATH,
    )
}

#[test]
fn an_import_of_the_function_from_an_undeclared_dependency_is_not_followed() -> Result<(), String> {
    assert_not_noticed(
        "import without dependency edge",
        Case::audit()
            .with("app/src/lib.rs", &bare_lib("use wscore::discount;"))
            .with(
                "app/Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\nwscore = { path = \"../wscore\" }\n",
            ),
        NO_PATH,
    )
}

#[test]
fn a_local_module_named_like_the_dependency_keeps_the_earlier_no_path_answer() -> Result<(), String>
{
    assert_not_noticed(
        "local module shadow",
        Case::audit().with(
            "app/src/lib.rs",
            "mod wscore {\n    pub fn discount(price: u32) -> u32 {\n        price\n    }\n}\n\npub fn checkout(price: u32) -> u32 {\n    wscore::discount(price)\n}\n",
        ),
        NO_PATH,
    )
}

#[test]
fn a_call_that_is_not_the_whole_tail_is_not_followed_as_a_forward() -> Result<(), String> {
    // The call result is bound and then shifted: the pin is not on it.
    assert_not_noticed(
        "result bound and shifted",
        Case::audit()
            .with(
                "app/src/lib.rs",
                "pub fn checkout(price: u32) -> u32 {\n    let net = wscore::discount(price);\n    net + 1\n}\n",
            )
            .with(
                "app/tests/t.rs",
                "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(100), 91);\n}\n",
            ),
        "1 found",
    )
}

#[test]
fn a_wrapper_in_the_same_member_package_is_noticed_through_its_own_crate_name() -> Result<(), String>
{
    // The identity half of the fix without a crate edge: `checkout` and
    // `discount` both live in `wscore`, and its integration test imports
    // `wscore::checkout`. The virtual workspace root holds no package named
    // `wscore`, so this import read as foreign before.
    let repo = Repo::create(
        &Case::audit()
            .with(
                "Cargo.toml",
                "[workspace]\nmembers = [\"wscore\"]\nresolver = \"2\"\n",
            )
            .with(
                "wscore/src/lib.rs",
                &format!("{WSCORE_OLD}\npub fn checkout(price: u32) -> u32 {{\n    discount(price)\n}}\n"),
            )
            .without("app/Cargo.toml")
            .without("app/src/lib.rs")
            .without("app/tests/t.rs")
            .with(
                "wscore/tests/t.rs",
                "use wscore::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(100), 90);\n}\n",
            ),
    )?;
    // The change on `feature` rewrites the whole file, so rebuild it here.
    repo.write(
        "wscore/src/lib.rs",
        &format!("{WSCORE_NEW}\npub fn checkout(price: u32) -> u32 {{\n    discount(price)\n}}\n"),
    )?;
    repo.git(&["commit", "-qam", "same package"])?;
    let check = repo.check(&[])?;
    assert_changed_subject("same package", &check)?;
    if !check.contains(NOTICED) {
        return Err(format!(
            "a same-package wrapper pin must read noticed:\n{check}"
        ));
    }
    // The virtual workspace root is a manifest besides `wscore`'s own, and
    // `discount` is a top-level `pub fn` of `wscore/src/lib.rs`, so the
    // pre-test passes and repair agrees with check.
    assert_repair_says_noticed("same package", &repo)
}

// Slice 4: public submodule paths and chains of more than one crate.

const PRICING_LIB: &str = "pub mod pricing;\n";
const PRICING_FILE: &str = "wscore/src/pricing.rs";

fn pricing_case() -> Case {
    Case::in_file(PRICING_LIB, PRICING_FILE, "pricing")
}

/// The same callee with the caller spelling it differently: one change from
/// `pricing_case`, the app library text.
fn pricing_with_app(app_lib: &str) -> Case {
    pricing_case().with("app/src/lib.rs", app_lib)
}

#[test]
fn a_call_through_a_public_file_module_is_noticed_by_check_and_repair() -> Result<(), String> {
    assert_noticed("file module", pricing_case())?;
    // `pricing/mod.rs` is the same module.
    let mut nested_layout =
        Case::in_file(PRICING_LIB, "wscore/src/pricing/mod.rs", "pricing").without(PRICING_FILE);
    nested_layout.location = "./wscore/src/pricing/mod.rs:2";
    assert_noticed("mod.rs module", nested_layout)?;
    // Two levels, the second declared in `pricing/mod.rs`.
    let two_levels = Case::in_file(PRICING_LIB, "wscore/src/pricing/rules.rs", "pricing::rules")
        .with("wscore/src/pricing/mod.rs", "pub mod rules;\n");
    assert_noticed("two file modules", two_levels)
}

#[test]
fn a_call_through_an_inline_public_module_is_noticed() -> Result<(), String> {
    let indented = WSCORE_OLD
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    let mut case = Case::audit()
        .with(
            "wscore/src/lib.rs",
            &format!("pub mod pricing {{\n{indented}}}\n"),
        )
        .with(
            "app/src/lib.rs",
            "pub fn checkout(price: u32) -> u32 {\n    wscore::pricing::discount(price)\n}\n",
        );
    let changed = WSCORE_NEW
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    case.changed = (
        "wscore/src/lib.rs",
        format!("pub mod pricing {{\n{changed}}}\n"),
    );
    case.location = "./wscore/src/lib.rs:3";
    assert_noticed("inline module", case)
}

#[test]
fn a_bare_call_after_a_use_through_a_public_module_is_noticed() -> Result<(), String> {
    for (label, import) in [
        ("single use", "use wscore::pricing::discount;"),
        ("list use", "use wscore::pricing::{self, discount};"),
    ] {
        assert_noticed(label, pricing_with_app(&bare_lib(import)))?;
    }
    Ok(())
}

#[test]
fn a_renamed_dependency_reaches_through_a_public_module() -> Result<(), String> {
    assert_noticed(
        "renamed, qualified",
        pricing_with_app(
            "pub fn checkout(price: u32) -> u32 {\n    disc::pricing::discount(price)\n}\n",
        )
        .with("app/Cargo.toml", RENAMED_APP_TOML),
    )?;
    assert_noticed(
        "renamed, imported",
        pricing_with_app(&bare_lib("use disc::pricing::discount;"))
            .with("app/Cargo.toml", RENAMED_APP_TOML),
    )
}

#[test]
fn a_path_that_does_not_name_the_module_the_function_is_in_is_not_followed() -> Result<(), String> {
    for (label, app_lib) in [
        (
            "module left out",
            "pub fn checkout(price: u32) -> u32 {\n    wscore::discount(price)\n}\n".to_string(),
        ),
        (
            "another module",
            "pub fn checkout(price: u32) -> u32 {\n    wscore::other::discount(price)\n}\n".to_string(),
        ),
        (
            "module in the wrong place",
            "pub fn checkout(price: u32) -> u32 {\n    wscore::pricing::more::discount(price)\n}\n".to_string(),
        ),
        (
            "module path used without the crate name",
            "pub fn checkout(price: u32) -> u32 {\n    pricing::discount(price)\n}\n".to_string(),
        ),
        ("import without the module", bare_lib("use wscore::discount;")),
        (
            "import of the module only",
            "use wscore::pricing;\n\npub fn checkout(price: u32) -> u32 {\n    pricing::discount(price)\n}\n".to_string(),
        ),
        (
            "aliased import",
            "use wscore::pricing::discount as d;\n\npub fn checkout(price: u32) -> u32 {\n    d(price)\n}\n".to_string(),
        ),
        ("glob of the module", bare_lib("use wscore::pricing::*;")),
    ] {
        assert_not_noticed(label, pricing_with_app(&app_lib), NO_PATH)?;
    }
    Ok(())
}

#[test]
fn a_module_that_is_not_plainly_public_is_not_followed() -> Result<(), String> {
    // Each case changes the declaration of `pricing` and nothing else.
    for (label, lib) in [
        ("private module", "mod pricing;\n"),
        ("crate-visible module", "pub(crate) mod pricing;\n"),
        ("restricted-in module", "pub(in crate) mod pricing;\n"),
        ("cfg module", "#[cfg(feature = \"x\")]\npub mod pricing;\n"),
        (
            "remapped module",
            "#[path = \"pricing.rs\"]\npub mod pricing;\n",
        ),
        (
            "module declared twice",
            "pub mod pricing;\npub mod pricing;\n",
        ),
        (
            "macro that could declare modules",
            "macro_rules! m { () => {}; }\npub mod pricing;\n",
        ),
    ] {
        assert_not_noticed(label, Case::in_file(lib, PRICING_FILE, "pricing"), NO_PATH)?;
    }
    Ok(())
}

#[test]
fn a_module_with_two_files_or_a_restricted_function_is_not_followed() -> Result<(), String> {
    assert_not_noticed(
        "both module files",
        pricing_case().with("wscore/src/pricing/mod.rs", "pub fn other() {}\n"),
        NO_PATH,
    )?;
    let restricted = WSCORE_OLD.replacen("pub fn", "pub(crate) fn", 1);
    let mut case = pricing_case().with(PRICING_FILE, &restricted);
    case.changed = (
        PRICING_FILE,
        WSCORE_NEW.replacen("pub fn", "pub(crate) fn", 1),
    );
    assert_not_noticed("crate-visible function", case, NO_PATH)
}

#[test]
fn a_public_module_call_keeps_the_argument_and_pin_rules() -> Result<(), String> {
    assert_not_noticed(
        "module path, transformed argument",
        pricing_with_app(
            "pub fn checkout(price: u32) -> u32 {\n    wscore::pricing::discount(price + 1)\n}\n",
        ),
        "1 found",
    )?;
    assert_not_noticed(
        "module path, off the boundary",
        pricing_case().with(
            "app/tests/t.rs",
            "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(150), 140);\n}\n",
        ),
        "1 found",
    )?;
    assert_not_noticed(
        "module path, bound then shifted",
        pricing_with_app(
            "pub fn checkout(price: u32) -> u32 {\n    let net = wscore::pricing::discount(price);\n    net + 1\n}\n",
        )
        .with(
            "app/tests/t.rs",
            "use app::checkout;\n\n#[test]\nfn checkout_discounts() {\n    assert_eq!(checkout(100), 91);\n}\n",
        ),
        "1 found",
    )
}

#[test]
fn a_local_module_named_like_the_dependency_stops_the_module_path() -> Result<(), String> {
    assert_not_noticed(
        "local wscore module",
        pricing_with_app(
            "mod wscore {\n    pub mod pricing {\n        pub fn discount(price: u32) -> u32 {\n            price\n        }\n    }\n}\n\npub fn checkout(price: u32) -> u32 {\n    wscore::pricing::discount(price)\n}\n",
        ),
        NO_PATH,
    )
}

#[test]
fn an_import_group_that_rebinds_the_crate_name_stops_the_imported_call() -> Result<(), String> {
    assert_not_noticed(
        "in-group rebind",
        Case::audit().with(
            "app/src/lib.rs",
            &bare_lib("use wscore::{discount, inner as wscore};"),
        ),
        NO_PATH,
    )?;
    assert_not_noticed(
        "in-group rebind, module path",
        pricing_with_app(&bare_lib(
            "use wscore::pricing::{discount, inner as wscore};",
        )),
        NO_PATH,
    )?;
    assert_not_noticed(
        "sibling import ends in the crate name",
        Case::audit().with(
            "app/src/lib.rs",
            &bare_lib("use crate::shim::wscore;\nuse wscore::discount;"),
        ),
        NO_PATH,
    )
}

#[test]
fn another_plain_import_from_the_same_crate_does_not_stop_the_imported_call() -> Result<(), String>
{
    assert_noticed(
        "sibling import of the crate",
        Case::audit().with(
            "app/src/lib.rs",
            &bare_lib("use wscore::other;\nuse wscore::discount;"),
        ),
    )?;
    assert_noticed(
        "sibling import of the crate, module path",
        pricing_with_app(&bare_lib(
            "use wscore::more::{a, b};\nuse wscore::pricing::discount;",
        )),
    )
}

#[test]
fn a_call_chain_over_three_crates_is_noticed_by_check_and_repair() -> Result<(), String> {
    assert_noticed("app -> mid -> wscore", Case::chain())?;
    assert_noticed(
        "chain, middle crate imports by name",
        Case::chain().with("mid/src/lib.rs", &bare_lib("use wscore::discount;")),
    )?;
    assert_noticed(
        "chain, top crate imports by name",
        Case::chain().with(
            "app/src/lib.rs",
            "use mid::checkout;\n\npub fn run(price: u32) -> u32 {\n    checkout(price)\n}\n",
        ),
    )?;
    let mut through_module = Case::chain()
        .with("wscore/src/lib.rs", PRICING_LIB)
        .with(PRICING_FILE, WSCORE_OLD)
        .with(
            "mid/src/lib.rs",
            "pub fn checkout(price: u32) -> u32 {\n    wscore::pricing::discount(price)\n}\n",
        );
    through_module.changed = (PRICING_FILE, WSCORE_NEW.to_string());
    through_module.location = "./wscore/src/pricing.rs:2";
    assert_noticed("chain through a public module", through_module)
}

#[test]
fn a_call_chain_stops_at_the_first_hop_that_does_not_forward() -> Result<(), String> {
    for (label, case) in [
        (
            "middle transforms the argument",
            Case::chain().with(
                "mid/src/lib.rs",
                "pub fn checkout(price: u32) -> u32 {\n    wscore::discount(price + 1)\n}\n",
            ),
        ),
        (
            "top transforms the argument",
            Case::chain().with(
                "app/src/lib.rs",
                "pub fn run(price: u32) -> u32 {\n    mid::checkout(price + 1)\n}\n",
            ),
        ),
        (
            "top shifts the result",
            Case::chain()
                .with(
                    "app/src/lib.rs",
                    "pub fn run(price: u32) -> u32 {\n    mid::checkout(price) + 1\n}\n",
                )
                .with(
                    "app/tests/t.rs",
                    "use app::run;\n\n#[test]\nfn run_discounts() {\n    assert_eq!(run(100), 91);\n}\n",
                ),
        ),
        (
            "top has no dependency edge to the middle crate",
            Case::chain().with(
                "app/Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\nmid = { path = \"../mid\" }\n",
            ),
        ),
        (
            "middle has no dependency edge to the callee crate",
            Case::chain().with(
                "mid/Cargo.toml",
                "[package]\nname = \"mid\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\nwscore = { path = \"../wscore\" }\n",
            ),
        ),
    ] {
        let repo = Repo::create(&case)?;
        let check = repo.check(&[])?;
        assert_changed_subject_at(label, &check, case.location)?;
        if check.contains(NOTICED) {
            return Err(format!("{label}: must not read as noticed:\n{check}"));
        }
        assert_no_repair_start(label, &repo, &check)?;
    }
    Ok(())
}

#[test]
fn a_function_name_shared_along_the_chain_is_ambiguous() -> Result<(), String> {
    // A second `checkout` anywhere in the workspace makes the middle name
    // ambiguous; the chain must not pick one.
    let repo = Repo::create(&Case::chain().with("app/src/extra.rs", "pub fn checkout() {}\n"))?;
    let check = repo.check(&[])?;
    assert_changed_subject("ambiguous middle name", &check)?;
    if check.contains(NOTICED) {
        return Err(format!(
            "ambiguous middle name must not read noticed:\n{check}"
        ));
    }
    Ok(())
}

/// `pricing_case` with `prefix` lines added above the function in `pricing.rs`
/// (on the base and the changed commit alike), so the finding sits that many
/// lines lower.
fn pricing_with_prefix(prefix: &str, lines_added: usize, finding_line: usize) -> Case {
    let mut case = pricing_case().with(PRICING_FILE, &format!("{prefix}{WSCORE_OLD}"));
    case.changed = (PRICING_FILE, format!("{prefix}{WSCORE_NEW}"));
    assert_eq!(finding_line, 2 + lines_added);
    case.location = match finding_line {
        3 => "./wscore/src/pricing.rs:3",
        _ => "./wscore/src/pricing.rs:4",
    };
    case
}

#[test]
fn an_inner_attribute_on_a_module_file_stops_the_module_path() -> Result<(), String> {
    assert_not_noticed(
        "inner cfg on the module file",
        pricing_with_prefix("#![cfg(feature = \"x\")]\n", 1, 3),
        NO_PATH,
    )?;
    // The same shape without the gate is the noticed positive.
    assert_noticed("no inner attribute", pricing_with_prefix("\n", 1, 3))
}

#[test]
fn an_attribute_that_can_remove_the_function_stops_the_module_path() -> Result<(), String> {
    assert_not_noticed(
        "cfg on the function",
        pricing_with_prefix("#[cfg(feature = \"x\")]\n", 1, 3),
        NO_PATH,
    )?;
    assert_not_noticed(
        "cfg_attr that adds a cfg",
        pricing_with_prefix("#[cfg_attr(unix, cfg(feature = \"x\"))]\n", 1, 3),
        NO_PATH,
    )?;
    assert_not_noticed(
        "raw-identifier cfg",
        pricing_with_prefix("#[r#cfg(feature = \"x\")]\n", 1, 3),
        NO_PATH,
    )?;
    assert_not_noticed(
        "nested cfg_attr that adds a cfg",
        pricing_with_prefix(
            "#[cfg_attr(unix, cfg_attr(test, cfg(feature = \"x\")))]\n",
            1,
            3,
        ),
        NO_PATH,
    )?;
    // A `cfg_attr` that only documents does not change presence.
    assert_noticed(
        "cfg_attr that only documents",
        pricing_with_prefix("#[cfg_attr(docsrs, doc(hidden))]\n", 1, 3),
    )
}

#[test]
fn a_re_export_of_a_private_module_is_not_followed() -> Result<(), String> {
    // `wscore::discount` is a real public path through `pub use`, but the
    // declarations this reads name only the module path, which is private.
    assert_not_noticed(
        "re-export",
        Case::in_file(
            "mod pricing;\npub use pricing::discount;\n",
            PRICING_FILE,
            "pricing",
        )
        .with("app/src/lib.rs", APP_LIB),
        NO_PATH,
    )
}

/// The public check wire contract for an indexed test in a direct dependent,
/// a facade with a specific unresolved-path witness, and an independent crate.
fn dependent_host_evidence(
    dependency: &str,
    facade_lib: &str,
) -> Result<serde_json::Value, String> {
    let before = "pub fn bump_counter(buf: &mut Vec<u8>, byte: u8) -> usize {\n    buf.push(byte);\n    buf.len()\n}\n";
    let case = Case {
        files: vec![
            ("Cargo.toml", "[workspace]\nmembers = [\"inner\", \"facade\"]\nresolver = \"2\"\n".into()),
            ("inner/Cargo.toml", "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".into()),
            ("inner/src/lib.rs", before.into()),
            ("facade/Cargo.toml", format!("[package]\nname = \"facade\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{dependency}")),
            ("facade/src/lib.rs", facade_lib.into()),
            ("facade/tests/t.rs", "use facade::*;\n\n#[test]\nfn payload() {\n    let mut buf = Vec::new();\n    WRITE(&mut buf, 7);\n    assert_eq!(buf, [7]);\n}\n".into()),
        ],
        changed: ("inner/src/lib.rs", before.replace("push(byte)", "push(byte + 1)")),
        location: "./inner/src/lib.rs:2",
    };
    let repo = Repo::create(&case)?;
    let output = repo.ripr(&["check", "--base", "main", "--mode", "ready", "--json"])?;
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("check JSON: {e}\n{}", text(&output)))?;
    let finding = report["findings"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|row| {
                let probe = &row["probe"];
                probe["family"] == "call_deletion"
                    && probe["file"] == "./inner/src/lib.rs"
                    && probe["line"] == 2
                    && probe["expression"] == "buf.push(byte + 1)"
            })
        })
        .ok_or("missing rendered call-deletion finding")?;
    let evidence: Vec<_> = finding["evidence"]
        .as_array()
        .ok_or("missing rendered evidence")?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .filter(|line| {
            line.contains("hosts indexed tests")
                || line.starts_with("For example, the test `payload`")
        })
        .collect();
    Ok(serde_json::json!({
        "classification": finding["classification"],
        "static_limit_kind": finding["static_limit_kind"],
        "related_tests": finding["related_tests"],
        "has_canonical_gap": !finding["canonical_gap"].is_null(),
        "stop_reasons": finding["stop_reasons"],
        "host_evidence": evidence,
    }))
}

#[test]
fn dependent_test_host_hint_yields_to_the_facade_witness() -> Result<(), String> {
    let dependency = "\n[dependencies]\ninner = { path = \"../inner\" }\n";
    let pointer = "pub const WRITE: fn(&mut Vec<u8>, u8) -> usize = inner::bump_counter;\n";
    let dependent = dependent_host_evidence(dependency, pointer)?;
    let facade = dependent_host_evidence(dependency, &format!("pub use inner::*;\n{pointer}"))?;
    let independent = dependent_host_evidence(
        "",
        "pub const WRITE: fn(&mut Vec<u8>, u8) -> usize = |buf, byte| { buf.push(byte); buf.len() };\n",
    )?;
    let actual = serde_json::json!({
        "dependent": dependent,
        "facade": facade,
        "independent": independent,
    });
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/dependent-test-host.check.json"))
            .map_err(|e| e.to_string())?;
    assert_eq!(actual, expected);
    Ok(())
}

#[test]
fn direct_dependency_import_credits_only_the_exported_owner() -> Result<(), String> {
    // #17614: since the public 0.11 sync, the identity gate withholds
    // credit through an inline re-export module (the two rows below read
    // partly noticed); the file-backed module keeps it. Restoring the inline
    // rows to NOTICED is that issue's acceptance. No row may read noticed
    // where the import binds another item.
    for (module, expected) in [
        ("pub mod sub { pub use super::discount; }", INLINE_REEXPORT),
        ("pub mod sub { pub use super::*; }", INLINE_REEXPORT),
        ("pub mod sub;", NOTICED),
        (
            "pub mod sub { pub use super::*; pub use super::other as r#discount; }",
            NOT_NOTICED,
        ),
        (
            "#[cfg(feature = \"owner\")] pub mod sub;\n#[cfg(not(feature = \"owner\"))] pub mod sub { pub use super::other as discount; }",
            NOT_NOTICED,
        ),
        (
            "pub mod sub { pub use super::*; pub const discount: fn(u32) -> u32 = super::other; }",
            NOT_NOTICED,
        ),
        (
            "pub mod sub { pub use super::other as discount; }",
            NOT_NOTICED,
        ),
        (
            "pub mod sub {\n    #[cfg(feature = \"owner\")] pub use super::discount;\n    #[cfg(not(feature = \"owner\"))] pub use super::other as discount;\n}",
            NOT_NOTICED,
        ),
        (
            "#[cfg(feature = \"owner\")] pub mod sub { pub use super::discount; }\n#[cfg(not(feature = \"owner\"))] pub mod sub { pub use super::other as discount; }",
            NOT_NOTICED,
        ),
    ] {
        let core =
            |owner: &str| format!("{owner}pub fn other(price: u32) -> u32 {{ price }}\n{module}\n");
        let mut case = Case::audit()
            .with("wscore/src/lib.rs", &core(WSCORE_OLD))
            // The same file is live, conditional, or unused according to
            // the module declaration in this row.
            .with("wscore/src/sub.rs", "pub use super::discount;\n")
            .with("wscore/Cargo.toml", &format!("{WSCORE_TOML}\n[features]\nowner = []\n"))
            .with("app/src/lib.rs", "")
            .with("app/tests/t.rs", "use wscore::sub::discount;\n#[test]\nfn boundary() {\n    assert_eq!(discount(100), 100);\n}\n");
        case.changed.1 = core(WSCORE_NEW);
        let check = Repo::create(&case)?.check(&[])?;
        assert_changed_subject_at(module, &check, case.location)?;
        assert!(check.contains(expected), "{module}: {check}");
    }
    Ok(())
}

#[test]
fn direct_dependency_import_through_a_module_alias_names_the_owner() -> Result<(), String> {
    for alias in [
        "pub use internal as sub;",
        "pub use crate::internal::{self as sub};",
    ] {
        let core = |owner: &str| format!("pub mod internal {{ {owner}}}\n{alias}\n");
        let mut case = Case::audit()
        .with("wscore/src/lib.rs", &core(WSCORE_OLD))
        .with("app/src/lib.rs", "")
        .with("app/tests/t.rs", "use wscore::sub::discount;\n#[test]\nfn boundary() {\n    assert_eq!(discount(100), 100);\n}\n");
        case.changed.1 = core(WSCORE_NEW);
        let check = Repo::create(&case)?.check(&[])?;
        assert_changed_subject_at("module alias", &check, case.location)?;
        assert!(check.contains(NOTICED), "{check}");
    }
    Ok(())
}

#[test]
fn a_local_module_shadows_only_relative_dependency_imports() -> Result<(), String> {
    // #17614: the grouped import `::{wscore::sub::discount}` through the
    // inline re-export reads partly noticed under the merged identity gate;
    // restoring NOTICED is that issue's acceptance. The shadow rows must
    // still read not noticed.
    for (path, export, nested_import, expected) in [
        ("wscore::sub::discount", "discount", None, NOT_NOTICED),
        ("wscore::sub::discount", "discount", Some(""), NOTICED),
        (
            "wscore::sub::discount",
            "discount",
            Some("use super::wscore;"),
            NOT_NOTICED,
        ),
        ("::wscore::sub::discount", "discount", None, NOTICED),
        (
            "::{wscore::sub::discount}",
            "discount",
            None,
            INLINE_REEXPORT,
        ),
        ("wscore::{sub::discount}", "discount", None, NOT_NOTICED),
        (
            "::wscore::sub::discount",
            "other as discount",
            None,
            NOT_NOTICED,
        ),
    ] {
        let core = |owner: &str| {
            format!(
                "{owner}pub fn other(price: u32) -> u32 {{ price }}\npub mod sub {{ pub use super::{export}; }}\n"
            )
        };
        let test = format!(
            "use {path};\n#[test]\nfn boundary() {{\n    assert_eq!(discount(100), 100);\n}}\n"
        );
        let test = match nested_import {
            Some(import) => format!("mod nested {{\n{import}\n{test}}}\n"),
            None => test,
        };
        let test = format!(
            "mod wscore {{ pub mod sub {{ pub use ::wscore::other as discount; }} }}\n{test}"
        );
        let mut case = Case::audit()
            .with("wscore/src/lib.rs", &core(WSCORE_OLD))
            .with("app/src/lib.rs", "")
            .with("app/tests/t.rs", &test);
        case.changed.1 = core(WSCORE_NEW);
        let check = Repo::create(&case)?.check(&[])?;
        assert_changed_subject_at("consumer shadow", &check, case.location)?;
        assert!(check.contains(expected), "{path} with {export}: {check}");
    }
    Ok(())
}

/// #17527: a hand-written test tree named `tests/gen/` (as in
/// `regex-automata/tests/gen/`) is ordinary test code. The directory-name
/// convention for generated Rust applies only below `src`, so the pin still
/// notices the change.
#[test]
fn a_pin_under_a_tests_gen_directory_is_noticed() -> Result<(), String> {
    let case = Case::audit()
        .without("app/tests/t.rs")
        .with("app/tests/gen/main.rs", APP_TEST);
    assert_noticed("tests/gen pin", case)
}

/// #17527: a workspace member crate that sits in a directory named `gen`
/// (a tool crate at `tools/gen/`, say) is hand-written source: its change is
/// analyzed and noticed like any other member's, instead of being skipped as
/// generated and leaving the whole run incomplete.
#[test]
fn a_member_crate_in_a_gen_directory_is_analyzed() -> Result<(), String> {
    let mut case = Case::audit()
        .without("wscore/Cargo.toml")
        .without("wscore/src/lib.rs")
        .with(
            "Cargo.toml",
            "[workspace]\nmembers = [\"tools/gen\", \"app\"]\nresolver = \"2\"\n",
        )
        .with("tools/gen/Cargo.toml", WSCORE_TOML)
        .with("tools/gen/src/lib.rs", WSCORE_OLD)
        .with(
            "app/Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nwscore = { path = \"../tools/gen\" }\n",
        );
    case.changed = ("tools/gen/src/lib.rs", WSCORE_NEW.to_string());
    case.location = "./tools/gen/src/lib.rs:2";
    assert_noticed("member crate in tools/gen", case)
}

/// #17528: `mk` is a member of a virtual workspace at `crates/mk`; its
/// `is_event` comparison changes from `== 1` to `== 3`.
const MEMBER_ROOT_TOML: &str =
    "[workspace]\nresolver = \"2\"\nmembers = [\"crates/mk\", \"crates/other\"]\n";
const MEMBER_MK_TOML: &str = "[package]\nname = \"mk\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\nother = { path = \"../other\" }\n";
/// `mk`'s manifest with a dependency on `other` keyed by the library's own
/// name as well: the manifests alone then say `mk` is not the member's library
/// for the test crate (`MemberCrates::resolve` reads it as a shadow).
const MEMBER_MK_TOML_REBOUND: &str = "[package]\nname = \"mk\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\nother = { path = \"../other\" }\nmk = { path = \"../other\", package = \"other\" }\n";
const MEMBER_OTHER_TOML: &str =
    "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

fn member_meta_lib(kind: u8) -> String {
    format!(
        "pub struct Meta {{\n    kind: u8,\n}}\n\nimpl Meta {{\n    pub fn new(kind: u8) -> Self {{\n        Meta {{ kind }}\n    }}\n\n    pub fn is_event(&self) -> bool {{\n        self.kind == {kind}\n    }}\n}}\n"
    )
}

/// `other` declares `type_name` with its own `new` and `is_event`.
fn member_other_lib(type_name: &str) -> String {
    format!(
        "pub struct {type_name} {{\n    kind: u8,\n}}\n\nimpl {type_name} {{\n    pub fn new(kind: u8) -> Self {{\n        {type_name} {{ kind }}\n    }}\n\n    pub fn is_event(&self) -> bool {{\n        self.kind > 0\n    }}\n}}\n"
    )
}

fn member_method_case(other_lib: String, test: &str) -> Case {
    member_method_case_with_manifest(other_lib, test, MEMBER_MK_TOML)
}

fn member_method_case_with_manifest(other_lib: String, test: &str, mk_manifest: &str) -> Case {
    Case {
        files: vec![
            ("Cargo.toml", MEMBER_ROOT_TOML.to_string()),
            ("crates/mk/Cargo.toml", mk_manifest.to_string()),
            ("crates/mk/src/lib.rs", member_meta_lib(1)),
            ("crates/mk/tests/it.rs", test.to_string()),
            ("crates/other/Cargo.toml", MEMBER_OTHER_TOML.to_string()),
            ("crates/other/src/lib.rs", other_lib),
        ],
        changed: ("crates/mk/src/lib.rs", member_meta_lib(3)),
        location: "./crates/mk/src/lib.rs:11",
    }
}

/// The `is_event` finding's reach state and the relation reason of the test
/// named `test_name`, after asserting the fixture produced exactly that owner.
fn member_method_reach(case: &Case, test_name: &str) -> Result<(String, String), String> {
    let repo = Repo::create(case)?;
    let output = repo.ripr(&["check", "--base", "main", "--format", "json"])?;
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("{e}: {}", text(&output)))?;
    let findings = json["findings"].as_array().cloned().unwrap_or_default();
    let Some(finding) = findings.iter().find(|finding| {
        finding["canonical_gap"]["owner"] == "impl Meta::is_event"
            && finding["canonical_gap"]["file"] == "crates/mk/src/lib.rs"
            && finding["probe"]["expression"] == "self.kind == 3"
    }) else {
        return Err(format!(
            "the fixture must produce the changed `self.kind == 3` in mk:\n{}",
            text(&output)
        ));
    };
    let reach = finding["ripr"]["reach"]["state"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let reason = finding["related_tests"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|related| related["name"] == test_name)
        .and_then(|related| related["relation_reason"].as_str())
        .unwrap_or("unrelated")
        .to_string();
    Ok((reach, reason))
}

#[test]
fn a_member_integration_test_calling_a_method_on_its_own_crate_type_reaches_the_owner()
-> Result<(), String> {
    // The same test reaches `is_event` when the crate sits at the analysis
    // root; at `crates/mk` it must read the same.
    let case = member_method_case(
        member_other_lib("Flag"),
        "#[test]\nfn method_call() {\n    let m = mk::Meta::new(1);\n    assert!(m.is_event());\n    assert!(!mk::Meta::new(2).is_event());\n}\n",
    );
    let (reach, reason) = member_method_reach(&case, "method_call")?;
    assert_eq!(
        (reach.as_str(), reason.as_str()),
        ("yes", "direct_owner_call")
    );
    Ok(())
}

#[test]
fn a_member_integration_test_calling_another_crates_receiver_does_not_reach_the_owner()
-> Result<(), String> {
    // Each test calls `is_event` only on a value of `other`'s type: a
    // same-named `Meta`, a differently named `Flag`, and `mk::Meta` where the
    // test file rebinds `mk` to `other`, whose `Meta` is a renamed re-export
    // of `Flag` (no second `Meta` declaration, so only the crate-name
    // shadow reading refuses it). The last is the same rebinding written in
    // the member's own manifest, where the test file spells nothing unusual:
    // only the manifests say `mk` is not the member's library there.
    let renamed = format!(
        "{}\npub use self::Flag as Meta;\n",
        member_other_lib("Flag")
    );
    let rebound = "#[test]\nfn method_call() {\n    let m = mk::Meta::new(1);\n    assert!(m.is_event());\n}\n";
    for (other_lib, test, mk_manifest) in [
        (
            member_other_lib("Meta"),
            "#[test]\nfn method_call() {\n    let m = other::Meta::new(1);\n    assert!(m.is_event());\n}\n",
            MEMBER_MK_TOML,
        ),
        (
            member_other_lib("Flag"),
            "#[test]\nfn method_call() {\n    let m = other::Flag::new(1);\n    assert!(m.is_event());\n}\n",
            MEMBER_MK_TOML,
        ),
        (
            renamed.clone(),
            "use other as mk;\n\n#[test]\nfn method_call() {\n    let m = mk::Meta::new(1);\n    assert!(m.is_event());\n}\n",
            MEMBER_MK_TOML,
        ),
        (renamed, rebound, MEMBER_MK_TOML_REBOUND),
    ] {
        let case = member_method_case_with_manifest(other_lib, test, mk_manifest);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert!(
            reach != "yes" && reason != "direct_owner_call",
            "{test}: reach {reach}, relation {reason}"
        );
    }
    Ok(())
}

/// #17528 cross-package: the test lives in `crates/app`, a second member
/// whose manifest `app_toml` may or may not depend on `mk`.
fn cross_member_case(app_toml: &str, test: &str) -> Case {
    Case {
        files: vec![
            (
                "Cargo.toml",
                "[workspace]\nresolver = \"2\"\nmembers = [\"crates/mk\", \"crates/app\"]\n"
                    .to_string(),
            ),
            (
                "crates/mk/Cargo.toml",
                MEMBER_OTHER_TOML.replace("other", "mk"),
            ),
            ("crates/mk/src/lib.rs", member_meta_lib(1)),
            ("crates/app/Cargo.toml", app_toml.to_string()),
            ("crates/app/src/lib.rs", String::new()),
            ("crates/app/tests/it.rs", test.to_string()),
        ],
        changed: ("crates/mk/src/lib.rs", member_meta_lib(3)),
        location: "./crates/mk/src/lib.rs:11",
    }
}

const APP_HEADER: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const CROSS_METHOD_TEST: &str =
    "#[test]\nfn method_call() {\n    let m = mk::Meta::new(1);\n    assert!(m.is_event());\n}\n";

#[test]
fn another_members_integration_test_calling_a_method_on_a_dependency_type_reaches_the_owner()
-> Result<(), String> {
    for dependency in [
        "[dependencies]\nmk = { path = \"../mk\" }\n",
        "[dev-dependencies]\nmk = { path = \"../mk\" }\n",
    ] {
        let case = cross_member_case(&format!("{APP_HEADER}\n{dependency}"), CROSS_METHOD_TEST);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert_eq!(
            (reach.as_str(), reason.as_str()),
            ("yes", "direct_owner_call"),
            "{dependency}"
        );
    }
    Ok(())
}

#[test]
fn another_members_test_without_the_dependency_or_test_discovery_stays_name_only()
-> Result<(), String> {
    // No manifest edge to `mk`; `mk` renamed so the spelled name is not it;
    // and `autotests = false`, so `tests/it.rs` is no test crate root.
    for app_toml in [
        APP_HEADER.to_string(),
        format!(
            "{APP_HEADER}\n[dependencies]\nmeta_kit = {{ path = \"../mk\", package = \"mk\" }}\n"
        ),
        format!(
            "{}autotests = false\n\n[dependencies]\nmk = {{ path = \"../mk\" }}\n",
            APP_HEADER
        ),
    ] {
        let case = cross_member_case(&app_toml, CROSS_METHOD_TEST);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert!(
            reach != "yes" && reason != "direct_owner_call",
            "{app_toml}: reach {reach}, relation {reason}"
        );
    }
    Ok(())
}

/// #17528 facade: `crates/app` is a facade library over `mk`; its own
/// integration test spells the owner's type through the facade (`app::Meta`).
fn facade_case(app_toml: &str, app_lib: &str, mk_lib_extra: &str, test: &str) -> Case {
    let mut cross = cross_member_case(app_toml, test);
    for (path, text) in &mut cross.files {
        match *path {
            "crates/app/src/lib.rs" => *text = app_lib.to_string(),
            "crates/mk/src/lib.rs" => *text = format!("{}{mk_lib_extra}", member_meta_lib(1)),
            _ => {}
        }
    }
    cross.changed.1 = format!("{}{mk_lib_extra}", member_meta_lib(3));
    cross
}

const FACADE_METHOD_TEST: &str =
    "#[test]\nfn method_call() {\n    let m = app::Meta::new(1);\n    assert!(m.is_event());\n}\n";

#[test]
fn a_facade_reexport_of_the_owner_type_reaches_the_owner() -> Result<(), String> {
    for (app_toml, app_lib) in [
        (
            format!("{APP_HEADER}\n[dependencies]\nmk = {{ path = \"../mk\" }}\n"),
            "pub use mk::Meta;\n",
        ),
        (
            format!("{APP_HEADER}\n[dependencies]\nmk = {{ path = \"../mk\" }}\n"),
            "pub use ::mk::Meta;\n",
        ),
        (
            format!(
                "{APP_HEADER}\n[dependencies]\nmeta_kit = {{ path = \"../mk\", package = \"mk\" }}\n"
            ),
            "pub use meta_kit::Meta;\n",
        ),
    ] {
        let case = facade_case(&app_toml, app_lib, "", FACADE_METHOD_TEST);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert_eq!(
            (reach.as_str(), reason.as_str()),
            ("yes", "direct_owner_call"),
            "{app_lib}"
        );
    }
    Ok(())
}

#[test]
fn a_facade_name_that_is_not_the_owner_type_stays_name_only() -> Result<(), String> {
    let app_toml = format!("{APP_HEADER}\n[dependencies]\nmk = {{ path = \"../mk\" }}\n");
    let flag = "\npub struct Flag {\n    kind: u8,\n}\n\nimpl Flag {\n    pub fn new(kind: u8) -> Self {\n        Flag { kind }\n    }\n\n    pub fn is_event(&self) -> bool {\n        self.kind > 0\n    }\n}\n";
    // `app::Meta` is `mk::Flag` renamed; or a macro-generated `Meta` of the
    // facade's own while only a nested module re-exports `mk::Meta` (the
    // splice refusal is the only guard for this row).
    for (app_lib, mk_extra) in [
        ("pub use mk::Flag as Meta;\n", flag),
        (
            "macro_rules! define {\n    ($n:ident) => {\n        pub struct $n(u8);\n        impl $n {\n            pub fn new(k: u8) -> Self {\n                $n(k)\n            }\n            pub fn is_event(&self) -> bool {\n                self.0 > 0\n            }\n        }\n    };\n}\n\ndefine!(Meta);\n\npub mod inner {\n    pub use mk::Meta;\n}\n",
            "",
        ),
    ] {
        let case = facade_case(&app_toml, app_lib, mk_extra, FACADE_METHOD_TEST);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert!(
            reach != "yes" && reason != "direct_owner_call",
            "{app_lib}: reach {reach}, relation {reason}"
        );
    }
    Ok(())
}

/// #17528 closures: the call sits in a closure the test binds with `let` and
/// then invokes by name.
#[test]
fn a_method_call_in_a_closure_the_test_invokes_reaches_the_owner() -> Result<(), String> {
    for body in [
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert!(check());\n",
        "    let is_event = |kind| mk::Meta::new(kind).is_event();\n    assert!(is_event(1));\n",
        "    let check = || mk::Meta::new(1).is_event();\n    let got = check();\n    assert!(got);\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    let outer = || check();\n    assert!(outer());\n",
        // Either asserted operand of `assert_eq!`, before a failure message.
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!(true, check(), \"kind {}\", 1);\n",
        // Negation is not a nested macro.
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert!(!!check());\n",
    ] {
        let test = format!("#[test]\nfn method_call() {{\n{body}}}\n");
        let case = member_method_case(member_other_lib("Flag"), &test);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert_eq!(
            (reach.as_str(), reason.as_str()),
            ("yes", "direct_owner_call"),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_method_call_in_a_closure_the_test_never_invokes_or_cannot_type_stays_name_only()
-> Result<(), String> {
    for body in [
        // Declared, never called.
        "    let m = mk::Meta::new(1);\n    let _check = || m.is_event();\n    assert!(true);\n",
        // Handed to a callee: whether it runs is the callee's business.
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert!(run(check));\n",
        // `check` is rebound before the call, which runs the second closure.
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    let check = || true;\n    assert!(check());\n",
        // Called only from a closure that never runs.
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    let _outer = || check();\n    assert!(true);\n",
        // Inside the assertion, only in a lazy closure that never runs: the
        // edit leaves `cargo test` passing (over-credit audit case 1).
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!(Some(true).unwrap_or_else(|| check()), true);\n",
        // Behind a short-circuit or a branch the assertion may not take.
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert!(true || check());\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert!(false && check());\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert!(if true { true } else { check() });\n",
        // In a block, loop body, `async` block, cfg-gated statement or
        // zero-length repeat the operand never runs (over-credit audit, #18765).
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!({ while false { check(); } true }, true);\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!({ for _ in 0..0 { check(); } true }, true);\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!({ let _f = async { check() }; true }, true);\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!({ drop(async { check() }); true }, true);\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!({ #[cfg(any())] check(); true }, true);\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!({ let a: [bool; 0] = [check(); 0]; a.is_empty() }, true);\n",
        // Only as tokens of a nested macro that never runs them.
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!(stringify!(check()).len(), 7);\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!(concat!(stringify!(check())).len(), 7);\n",
        // Only in the failure message's format arguments.
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert!(true, \"{}\", check());\n",
        "    let m = mk::Meta::new(1);\n    let check = || m.is_event();\n    assert_eq!(1, 1, \"{:?}\", check());\n",
    ] {
        let test = format!(
            "fn run<F: Fn() -> bool>(_f: F) -> bool {{\n    true\n}}\n\n#[test]\nfn method_call() {{\n{body}}}\n"
        );
        let case = member_method_case(member_other_lib("Flag"), &test);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert!(
            reason != "direct_owner_call",
            "{body}: reach {reach}, relation {reason}"
        );
    }
    Ok(())
}

/// #17528 callee-bound closures: a `Runner` beside `Meta` in `mk`, whose
/// `check` calls the closure it is given and whose `keep` only stores it.
const CALLBACK_RUNNER: &str = "\npub struct Runner;\n\nimpl Runner {\n    pub fn new() -> Self {\n        Runner\n    }\n\n    pub fn check<F: Fn(&Meta) -> bool>(&self, kind: u8, f: F) -> bool {\n        f(&Meta::new(kind))\n    }\n\n    pub fn keep<F: Fn(&Meta) -> bool>(&self, _kind: u8, f: F) -> bool {\n        let _stored = f;\n        true\n    }\n}\n";

/// `other` beside `mk`: a `Flag` with its own `is_event`, a `Probe` whose
/// `probe` hands the closure a `Flag`, and `Check` and `Visit` traits doing
/// the same (`Check::check` shares its name with `mk::Runner::check`).
const CALLBACK_OTHER: &str = "pub struct Flag {\n    kind: u8,\n}\n\nimpl Flag {\n    pub fn new(kind: u8) -> Self {\n        Flag { kind }\n    }\n\n    pub fn is_event(&self) -> bool {\n        self.kind > 0\n    }\n}\n\npub struct Probe;\n\nimpl Probe {\n    pub fn new() -> Self {\n        Probe\n    }\n\n    pub fn probe<F: Fn(&Flag) -> bool>(&self, kind: u8, f: F) -> bool {\n        f(&Flag::new(kind))\n    }\n}\n\npub trait Check {\n    fn check<F: Fn(&Flag) -> bool>(&self, kind: u8, f: F) -> bool;\n}\n\nimpl Check for Flag {\n    fn check<F: Fn(&Flag) -> bool>(&self, _kind: u8, f: F) -> bool {\n        f(self)\n    }\n}\n\npub trait Visit {\n    fn visit<F: Fn(&Flag) -> bool>(&self, f: F) -> bool;\n}\n\nimpl Visit for Flag {\n    fn visit<F: Fn(&Flag) -> bool>(&self, f: F) -> bool {\n        f(self)\n    }\n}\n";

/// The helper most rows share: it hands the closure an `mk::Meta`.
const CALLBACK_WITH: &str =
    "fn with<F: Fn(&mk::Meta) -> bool>(kind: u8, f: F) -> bool {\n    f(&mk::Meta::new(kind))\n}\n";

/// `test_file` is the whole text of `crates/mk/tests/it.rs`.
fn callback_case(other_lib: String, test_file: String) -> Case {
    let lib = |kind| format!("{}{CALLBACK_RUNNER}", member_meta_lib(kind));
    Case {
        files: vec![
            ("Cargo.toml", MEMBER_ROOT_TOML.to_string()),
            ("crates/mk/Cargo.toml", MEMBER_MK_TOML.to_string()),
            ("crates/mk/src/lib.rs", lib(1)),
            ("crates/mk/tests/it.rs", test_file),
            ("crates/other/Cargo.toml", MEMBER_OTHER_TOML.to_string()),
            ("crates/other/src/lib.rs", other_lib),
        ],
        changed: ("crates/mk/src/lib.rs", lib(3)),
        location: "./crates/mk/src/lib.rs:11",
    }
}

/// The test file of one row: `items` before a `method_call` test of `body`.
fn callback_test(items: &str, body: &str) -> String {
    let gap = if items.is_empty() { "" } else { "\n" };
    format!("{items}{gap}#[test]\nfn method_call() {{\n{body}}}\n")
}

/// #17528 callee-bound closures: the closure is an inline argument of a
/// callee whose own signature says what it receives and whose body calls it.
/// `cargo test` fails on the seeded `== 3` in every row.
#[test]
fn a_closure_passed_to_a_callee_that_declares_and_calls_it_reaches_the_owner() -> Result<(), String>
{
    let with_imported = "use mk::Meta;\n\nfn with<F>(kind: u8, f: F) -> bool\nwhere\n    F: FnOnce(&Meta) -> bool,\n{\n    f(&Meta::new(kind))\n}\n";
    let with_impl = "fn with(kind: u8, mut f: impl FnMut(&mk::Meta) -> bool) -> bool {\n    f(&mk::Meta::new(kind))\n}\n";
    let with_second =
        "fn with<F: Fn(u8, &mk::Meta) -> bool>(f: F) -> bool {\n    f(0, &mk::Meta::new(1))\n}\n";
    let run = "fn run<F: Fn() -> bool>(f: F) -> bool {\n    f()\n}\n";
    for (items, body) in [
        // The bound spells the type through the crate.
        (CALLBACK_WITH, "    assert!(with(1, |m| m.is_event()));\n"),
        // A `where` bound on an imported name, `FnOnce`.
        (with_imported, "    assert!(with(1, |m| m.is_event()));\n"),
        // `impl FnMut(..)` in parameter position.
        (with_impl, "    assert!(with(1, |m| m.is_event()));\n"),
        // The owner's type is the bound's second argument.
        (with_second, "    assert!(with(|_, m| m.is_event()));\n"),
        // A captured receiver: only the callee's call of the closure matters.
        (
            run,
            "    let m = mk::Meta::new(1);\n    assert!(run(|| m.is_event()));\n",
        ),
        // Outside an assertion, block-bodied.
        (
            CALLBACK_WITH,
            "    let ok = with(1, |m| {\n        let got = m.is_event();\n        got\n    });\n    assert!(ok);\n",
        ),
        // The second evaluated operand of `assert_eq!`.
        (
            CALLBACK_WITH,
            "    assert_eq!(true, with(1, |m| m.is_event()), \"kind 1 is an event\");\n",
        ),
        // An inherent method of the owner's own file, typed by its receiver.
        (
            "",
            "    let runner = mk::Runner::new();\n    assert!(runner.check(1, |m| m.is_event()));\n",
        ),
        // An assertion operand that holds an unrelated closure is read in the
        // test's own scope, so the call beside the closure is typed.
        (
            "",
            "    let m = mk::Meta::new(1);\n    assert!([1u8].iter().any(|x| *x > 0) && m.is_event());\n",
        ),
    ] {
        let case = callback_case(CALLBACK_OTHER.to_string(), callback_test(items, body));
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert_eq!(
            (reach.as_str(), reason.as_str()),
            ("yes", "direct_owner_call"),
            "{items}{body}"
        );
    }
    Ok(())
}

/// The seeded `== 3` survives `cargo test` in every row: the closure
/// receives another type, never runs, or runs something else.
#[test]
fn a_closure_passed_to_a_callee_stays_name_only_without_a_bound_and_a_call_of_it()
-> Result<(), String> {
    let other_type = "fn with<F: Fn(&other::Flag) -> bool>(kind: u8, f: F) -> bool {\n    f(&other::Flag::new(kind))\n}\n";
    let two_callees = "mod a {\n    pub fn with<F: Fn(&mk::Meta) -> bool>(kind: u8, f: F) -> bool {\n        f(&mk::Meta::new(kind))\n    }\n}\n\nmod b {\n    pub fn with<F: Fn(&other::Flag) -> bool>(kind: u8, f: F) -> bool {\n        f(&other::Flag::new(kind))\n    }\n}\n\nuse b::with;\n\npub fn keep() -> bool {\n    a::with(0, |_| true)\n}\n";
    let other_position = "fn with<F: Fn(&other::Flag, &mk::Meta) -> bool>(f: F) -> bool {\n    f(&other::Flag::new(1), &mk::Meta::new(1))\n}\n";
    let never_called =
        "fn with<F: Fn(&mk::Meta) -> bool>(_kind: u8, _f: F) -> bool {\n    true\n}\n";
    let stored = "fn with<F: Fn(&mk::Meta) -> bool>(_kind: u8, f: F) -> bool {\n    let _stored = f;\n    true\n}\n";
    let type_parameter =
        "fn with<Meta, F: Fn(&Meta) -> bool>(value: Meta, f: F) -> bool {\n    f(&value)\n}\n";
    let renamed = "use other::Flag as Meta;\n\nfn with<F: Fn(&Meta) -> bool>(kind: u8, f: F) -> bool {\n    f(&Meta::new(kind))\n}\n";
    let rebound = "fn with<F: Fn(&mk::Meta) -> bool>(kind: u8, f: F) -> bool {\n    let _ = f;\n    let f = |_: &mk::Meta| true;\n    f(&mk::Meta::new(kind))\n}\n";
    let dead_call = "fn with<F: Fn(&mk::Meta) -> bool>(kind: u8, f: F) -> bool {\n    let _dead = || f(&mk::Meta::new(kind));\n    true\n}\n";
    let by_name = "fn with<F: Fn(&mk::Meta) -> bool>(kind: u8, f: F) -> bool {\n    f(&mk::Meta::new(kind))\n}\n\nfn flag() -> other::Flag {\n    other::Flag::new(1)\n}\n";
    let other_argument = "fn with<F: Fn(&mk::Meta) -> bool, G: Fn(&other::Flag) -> bool>(_f: F, g: G) -> bool {\n    g(&other::Flag::new(1))\n}\n";
    let with_call = "    assert!(with(1, |m| m.is_event()));\n";
    for (items, body) in [
        // The bound hands the closure another type with the same method.
        (other_type, with_call),
        // Two `with` in the file; the import picks the other one.
        (two_callees, with_call),
        // The owner's type is at the other argument position.
        (other_position, "    assert!(with(|m, _| m.is_event()));\n"),
        // The closure rebinds its parameter to another type.
        (
            CALLBACK_WITH,
            "    assert!(with(1, |m| {\n        let _ = m;\n        let m = other::Flag::new(1);\n        m.is_event()\n    }));\n",
        ),
        // The callee never calls the closure, or only stores it.
        (never_called, with_call),
        (stored, with_call),
        (
            "",
            "    let runner = mk::Runner::new();\n    assert!(runner.keep(1, |m| m.is_event()));\n",
        ),
        // A trait method and a standard-library method have no one declaration.
        (
            "use other::Visit;\n",
            "    let flag = other::Flag::new(1);\n    assert!(flag.visit(|m| m.is_event()));\n",
        ),
        (
            "",
            "    let all = vec![other::Flag::new(1)];\n    assert!(all.iter().all(|m| m.is_event()));\n",
        ),
        // A type parameter of the callee is spelled like the owner's type.
        (
            type_parameter,
            "    assert!(with(other::Flag::new(1), |m| m.is_event()));\n",
        ),
        // An import renames another type to the owner's name.
        (renamed, with_call),
        // The callee rebinds the parameter, or calls it only in a closure
        // that never runs.
        (rebound, with_call),
        (dead_call, with_call),
        // The call sits in a closure the passed closure never invokes.
        (
            CALLBACK_WITH,
            "    assert!(with(1, |m| {\n        let _dead = || m.is_event();\n        true\n    }));\n",
        ),
        // An inherent method of another type, whose bound names that type.
        (
            "",
            "    let probe = other::Probe::new();\n    assert!(probe.probe(1, |m| m.is_event()));\n",
        ),
        // A closure handed over by name is not read.
        (
            by_name,
            "    let m = flag();\n    let check = |_: &mk::Meta| m.is_event();\n    assert!(with(1, check));\n",
        ),
        // A format argument of a passing assertion is never evaluated.
        (
            CALLBACK_WITH,
            "    assert!(true, \"{}\", with(1, |m| m.is_event()));\n",
        ),
        // The call beside an operand's closure is on another type.
        (
            "",
            "    let m = other::Flag::new(1);\n    assert!([1u8].iter().any(|x| *x > 0) && m.is_event());\n",
        ),
        // The test's `check` is a trait method on another type; only a
        // helper's call is `mk::Runner::check`.
        (
            "use other::Check;\n\nfn helper() -> bool {\n    mk::Runner::new().check(0, |_| true)\n}\n",
            "    assert!(helper());\n    let flag = other::Flag::new(1);\n    assert!(flag.check(1, |m| m.is_event()));\n",
        ),
        // Only the other closure argument runs.
        (
            other_argument,
            "    assert!(with(|m| m.is_event(), |_| true));\n",
        ),
    ] {
        let case = callback_case(CALLBACK_OTHER.to_string(), callback_test(items, body));
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert!(
            reason != "direct_owner_call",
            "{items}{body}: reach {reach}, relation {reason}"
        );
    }
    // A nested module's glob import shadows nothing, but the test there is
    // in another item scope than the root `with`, which a glob could feed.
    let glob = "mod b {\n    pub fn with<F: Fn(&other::Flag) -> bool>(kind: u8, f: F) -> bool {\n        f(&other::Flag::new(kind))\n    }\n}\n\nmod inner {\n    use super::b::*;\n\n    #[test]\n    fn method_call() {\n        assert!(with(1, |m| m.is_event()));\n    }\n}\n\npub fn with<F: Fn(&mk::Meta) -> bool>(kind: u8, f: F) -> bool {\n    f(&mk::Meta::new(kind))\n}\n\n#[test]\nfn keep() {\n    assert!(with(0, |_| true));\n}\n";
    // `other` declares a second `Meta`, which the import names.
    let second_meta = callback_test(
        "use other::Meta;\n\nfn with<F: Fn(&Meta) -> bool>(kind: u8, f: F) -> bool {\n    f(&Meta::new(kind))\n}\n",
        with_call,
    );
    for (other_lib, test_file) in [
        (CALLBACK_OTHER.to_string(), glob.to_string()),
        (member_other_lib("Meta"), second_meta),
    ] {
        let case = callback_case(other_lib, test_file.clone());
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert!(
            reason != "direct_owner_call",
            "{test_file}: reach {reach}, relation {reason}"
        );
    }
    Ok(())
}

/// The callee sits in another module of the owner's library and imports the
/// bound's type by a `crate` path: the owner's module credits, a module
/// declaring its own `Meta` does not. A unit test's helper beside the owner
/// spells the type bare.
#[test]
fn a_callee_bound_names_the_owner_type_only_by_its_own_crate_path() -> Result<(), String> {
    let decoy = "pub struct Meta {\n    kind: u8,\n}\n\nimpl Meta {\n    pub fn new(kind: u8) -> Self {\n        Meta { kind }\n    }\n\n    pub fn is_event(&self) -> bool {\n        self.kind > 0\n    }\n}\n";
    let test = "#[test]\nfn method_call() {\n    let runner = mk::Runner::new();\n    assert!(runner.check(1, |m| m.is_event()));\n}\n";
    for (module, credited) in [("meta", true), ("decoy", false)] {
        let runner = format!(
            "use crate::{module}::Meta;\n\npub struct Runner;\n\nimpl Runner {{\n    pub fn new() -> Self {{\n        Runner\n    }}\n\n    pub fn check<F: Fn(&Meta) -> bool>(&self, kind: u8, f: F) -> bool {{\n        f(&Meta::new(kind))\n    }}\n}}\n"
        );
        let case = Case {
            files: vec![
                ("Cargo.toml", MEMBER_ROOT_TOML.to_string()),
                ("crates/mk/Cargo.toml", MEMBER_MK_TOML.to_string()),
                (
                    "crates/mk/src/lib.rs",
                    "pub mod decoy;\npub mod meta;\npub mod runner;\n\npub use meta::Meta;\npub use runner::Runner;\n"
                        .to_string(),
                ),
                ("crates/mk/src/meta.rs", member_meta_lib(1)),
                ("crates/mk/src/decoy.rs", decoy.to_string()),
                ("crates/mk/src/runner.rs", runner),
                ("crates/mk/tests/it.rs", test.to_string()),
                ("crates/other/Cargo.toml", MEMBER_OTHER_TOML.to_string()),
                ("crates/other/src/lib.rs", member_other_lib("Flag")),
            ],
            changed: ("crates/mk/src/meta.rs", member_meta_lib(3)),
            location: "./crates/mk/src/meta.rs:11",
        };
        let (reach, reason) = callback_reach(&case, "crates/mk/src/meta.rs")?;
        assert_eq!(
            reason == "direct_owner_call",
            credited,
            "crate::{module}::Meta: reach {reach}, relation {reason}"
        );
    }
    let unit = |kind| {
        format!(
            "{}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    fn with<F: Fn(&Meta) -> bool>(kind: u8, f: F) -> bool {{\n        f(&Meta::new(kind))\n    }}\n\n    #[test]\n    fn method_call() {{\n        assert!(with(1, |m| m.is_event()));\n    }}\n}}\n",
            member_meta_lib(kind)
        )
    };
    let case = Case {
        files: vec![
            ("Cargo.toml", MEMBER_ROOT_TOML.to_string()),
            ("crates/mk/Cargo.toml", MEMBER_MK_TOML.to_string()),
            ("crates/mk/src/lib.rs", unit(1)),
            ("crates/other/Cargo.toml", MEMBER_OTHER_TOML.to_string()),
            ("crates/other/src/lib.rs", member_other_lib("Flag")),
        ],
        changed: ("crates/mk/src/lib.rs", unit(3)),
        location: "./crates/mk/src/lib.rs:11",
    };
    let (reach, reason) = callback_reach(&case, "crates/mk/src/lib.rs")?;
    assert_eq!(
        (reach.as_str(), reason.as_str()),
        ("yes", "direct_owner_call"),
        "unit-test helper"
    );
    Ok(())
}

/// [`member_method_reach`] for an owner in `owner_file`, for the test named
/// `method_call`.
fn callback_reach(case: &Case, owner_file: &str) -> Result<(String, String), String> {
    let repo = Repo::create(case)?;
    let output = repo.ripr(&["check", "--base", "main", "--format", "json"])?;
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("{e}: {}", text(&output)))?;
    let findings = json["findings"].as_array().cloned().unwrap_or_default();
    let Some(finding) = findings.iter().find(|finding| {
        finding["canonical_gap"]["owner"] == "impl Meta::is_event"
            && finding["canonical_gap"]["file"] == owner_file
            && finding["probe"]["expression"] == "self.kind == 3"
    }) else {
        return Err(format!(
            "the fixture must produce the changed `self.kind == 3` in {owner_file}:\n{}",
            text(&output)
        ));
    };
    let reach = finding["ripr"]["reach"]["state"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let reason = finding["related_tests"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|related| related["name"] == "method_call")
        .and_then(|related| related["relation_reason"].as_str())
        .unwrap_or("unrelated")
        .to_string();
    Ok((reach, reason))
}

/// #17528, shared method name: `mk` declares a second type `Flag` with its
/// own `is_event`, so the changed `Meta::is_event` is no longer the only
/// function of that name in the workspace. The test lives in `crates/app`.
/// `extra` adds or replaces files (a third member, another `app` library).
fn shared_method_name_case(app_toml: &str, extra: &[(&'static str, String)], test: &str) -> Case {
    let mk_lib = |kind: u8| format!("{}\n{}", member_meta_lib(kind), member_other_lib("Flag"));
    let mut case = Case {
        files: vec![
            (
                "Cargo.toml",
                "[workspace]\nresolver = \"2\"\nmembers = [\"crates/mk\", \"crates/app\"]\n"
                    .to_string(),
            ),
            (
                "crates/mk/Cargo.toml",
                MEMBER_OTHER_TOML.replace("other", "mk"),
            ),
            ("crates/mk/src/lib.rs", mk_lib(1)),
            ("crates/app/Cargo.toml", app_toml.to_string()),
            ("crates/app/src/lib.rs", String::new()),
            ("crates/app/tests/it.rs", test.to_string()),
        ],
        changed: ("crates/mk/src/lib.rs", mk_lib(3)),
        location: "./crates/mk/src/lib.rs:11",
    };
    for (path, text) in extra {
        case = case.with(path, text);
    }
    case
}

const APP_DEPENDS_ON_MK: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nmk = { path = \"../mk\" }\n";
const THREE_MEMBERS_TOML: &str =
    "[workspace]\nresolver = \"2\"\nmembers = [\"crates/mk\", \"crates/app\", \"crates/other\"]\n";

#[test]
fn a_dependent_members_typed_receiver_call_reaches_the_owner_when_the_method_name_is_shared()
-> Result<(), String> {
    // The same tests #17742 reads with a workspace-unique `is_event`; a
    // `Flag::is_event` beside the owner changes nothing about these calls.
    for test in [
        CROSS_METHOD_TEST,
        "#[test]\nfn method_call() {\n    assert!(mk::Meta::new(1).is_event());\n}\n",
        "use mk::Meta;\n\n#[test]\nfn method_call() {\n    let m = Meta::new(1);\n    assert!(m.is_event());\n}\n",
    ] {
        for dependency in [
            "[dependencies]\nmk = { path = \"../mk\" }\n",
            "[dev-dependencies]\nmk = { path = \"../mk\" }\n",
        ] {
            let case = shared_method_name_case(&format!("{APP_HEADER}\n{dependency}"), &[], test);
            let (reach, reason) = member_method_reach(&case, "method_call")?;
            assert_eq!(
                (reach.as_str(), reason.as_str()),
                ("yes", "direct_owner_call"),
                "{dependency}{test}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_dependent_members_call_on_the_other_type_of_a_shared_method_name_does_not_reach_the_owner()
-> Result<(), String> {
    // Each test changes one thing from the credited call: the receiver is
    // the other type, is rebound to it, or only a closure nobody runs calls
    // the owner. All of them pass before and after the `Meta::is_event`
    // change, so none may read as reaching it.
    for test in [
        "#[test]\nfn method_call() {\n    let m = mk::Flag::new(1);\n    assert!(m.is_event());\n}\n",
        "#[test]\nfn method_call() {\n    let m = mk::Meta::new(1);\n    let _ = &m;\n    let m = mk::Flag::new(1);\n    assert!(m.is_event());\n}\n",
        "#[test]\nfn method_call() {\n    let m = mk::Flag::new(1);\n    {\n        let m = mk::Meta::new(1);\n        let _ = &m;\n    }\n    assert!(m.is_event());\n}\n",
        "use mk::Flag as Meta;\n\n#[test]\nfn method_call() {\n    let m = Meta::new(1);\n    assert!(m.is_event());\n}\n",
        "#[test]\nfn method_call() {\n    let m = mk::Meta::new(1);\n    let _unused = || m.is_event();\n    assert!(mk::Flag::new(1).is_event());\n}\n",
    ] {
        let case = shared_method_name_case(APP_DEPENDS_ON_MK, &[], test);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert!(
            reach != "yes" && reason != "direct_owner_call",
            "{test}: reach {reach}, relation {reason}"
        );
    }
    Ok(())
}

#[test]
fn a_shared_method_name_is_not_reached_through_a_same_named_type_of_another_crate()
-> Result<(), String> {
    // `Meta` here is another crate's type: a third member's, the test
    // package's own, or one the test file declares. `mk::Meta::is_event`
    // never runs.
    let other_meta = member_other_lib("Meta");
    let both = format!("{APP_DEPENDS_ON_MK}other = {{ path = \"../other\" }}\n");
    let third_member = [
        ("Cargo.toml", THREE_MEMBERS_TOML.to_string()),
        ("crates/other/Cargo.toml", MEMBER_OTHER_TOML.to_string()),
        ("crates/other/src/lib.rs", other_meta.clone()),
    ];
    let renamed = format!(
        "{APP_HEADER}\n[dependencies]\nmk = {{ path = \"../other\", package = \"other\" }}\nreal = {{ path = \"../mk\", package = \"mk\" }}\n"
    );
    let cases = [
        shared_method_name_case(
            &both,
            &third_member,
            "use other::Meta;\n\n#[test]\nfn method_call() {\n    let m = Meta::new(1);\n    assert!(m.is_event());\n}\n",
        ),
        shared_method_name_case(
            &both,
            &third_member,
            "#[test]\nfn method_call() {\n    assert!(other::Meta::new(1).is_event());\n}\n",
        ),
        // `mk` is the manifest's name for `other` here.
        shared_method_name_case(&renamed, &third_member, CROSS_METHOD_TEST),
        shared_method_name_case(
            APP_DEPENDS_ON_MK,
            &[("crates/app/src/lib.rs", other_meta.clone())],
            "use app::Meta;\n\n#[test]\nfn method_call() {\n    let m = Meta::new(1);\n    assert!(m.is_event());\n}\n",
        ),
        shared_method_name_case(
            APP_DEPENDS_ON_MK,
            &[],
            &format!(
                "{other_meta}\n#[test]\nfn method_call() {{\n    let m = Meta::new(1);\n    assert!(m.is_event());\n}}\n"
            ),
        ),
        shared_method_name_case(
            APP_DEPENDS_ON_MK,
            &[],
            &format!(
                "mod mk {{\n{other_meta}}}\n\n#[test]\nfn method_call() {{\n    assert!(mk::Meta::new(1).is_event());\n}}\n"
            ),
        ),
    ];
    for case in &cases {
        let (reach, reason) = member_method_reach(case, "method_call")?;
        assert!(
            reach != "yes" && reason != "direct_owner_call",
            "{:?}: reach {reach}, relation {reason}",
            case.files
        );
    }
    Ok(())
}

#[test]
fn a_shared_method_name_needs_a_callable_manifest_edge_to_the_owners_package() -> Result<(), String>
{
    // No edge, a build-only edge, and a test file Cargo does not discover.
    for app_toml in [
        APP_HEADER.to_string(),
        format!("{APP_HEADER}\n[build-dependencies]\nmk = {{ path = \"../mk\" }}\n"),
        format!(
            "{}autotests = false\n\n[dependencies]\nmk = {{ path = \"../mk\" }}\n",
            APP_HEADER
        ),
    ] {
        let case = shared_method_name_case(&app_toml, &[], CROSS_METHOD_TEST);
        let (reach, reason) = member_method_reach(&case, "method_call")?;
        assert!(
            reach != "yes" && reason != "direct_owner_call",
            "{app_toml}: reach {reach}, relation {reason}"
        );
    }
    Ok(())
}
