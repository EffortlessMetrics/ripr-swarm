//! Task-first repair façade (#6305): `ripr repair`, `ripr continue`, and
//! `ripr status` over the RepairAttempt authority (#2927) and the #6304
//! canonical next action.
//!
//! Each test pins one Required Control from the issue. The façade delegates to
//! the same application services as `ripr agent repair` / `ripr agent status`
//! (control 10); control 11 is demonstrated by a removal experiment during
//! review, not by a committed test.

use fixture_temp::fixture_temp_dir;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/fixture_temp.rs"]
mod fixture_temp;
#[path = "task_first_facade/gate_receipt.rs"]
mod gate_receipt;

#[path = "common/printed_words.rs"]
mod printed_words;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_workspace(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    fixture_temp_dir().join(format!("ripr-{label}-{stamp}-{pid}-{counter}"))
}

fn run_ripr(current_dir: &Path, args: &[&str]) -> Result<Output, String> {
    run_ripr_env(current_dir, args, &[])
}

fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn git {args:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_commit(root: &Path, message: &str) -> Result<(), String> {
    run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            message,
        ],
    )?;
    Ok(())
}

fn init_repo(root: &Path) -> Result<(), String> {
    run_git(root, &["init"])?;
    // Ordinary Rust repair fixtures meet the build-output precondition
    // without adding another tracked analysis input.
    std::fs::write(root.join(".git/info/exclude"), "/target/\n")
        .map_err(|error| format!("write git exclude: {error}"))?;
    // Keep checkouts byte-identical to what was committed: the edit cage
    // digests raw bytes, so a CRLF rewrite would read as a new edit.
    run_git(root, &["config", "core.autocrlf", "false"])?;
    Ok(())
}

const FIXTURE_CARGO_TOML: &str = "[package]\nname = \"boundary_gap_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"boundary_gap_fixture\"\npath = \"src/lib.rs\"\n";
const FIXTURE_LIB: &str = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";
const FIXTURE_WEAK_TEST: &str = "use boundary_gap_fixture::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n";
const FIXTURE_SEAM: &str = "67fc764ba37d77bd";
const FIXTURE_GAP: &str = "gap:4b5fdc1a2a157b0d";
const SECOND_SEAM: &str = "59fe960b7be4b8d6";
const FIXTURE_BOUNDARY_TEST: &str = "\n#[test]\nfn at_threshold_discounts() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";

/// Populate a committed single-seam workspace ready for `ripr repair`.
/// Takes the root instead of minting it so the [`Fixture`] guard owns
/// the directory before any fallible step can leak it.
fn populate_boundary_fixture(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(root.join("tests/pricing.rs"), FIXTURE_WEAK_TEST).map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src", "tests"])?;
    git_commit(root, "fixture source")?;
    Ok(())
}

/// Populate a committed workspace with two actionable boundary seams.
/// Takes the root instead of minting it so the [`Fixture`] guard owns
/// the directory before any fallible step can leak it.
fn populate_two_seam_fixture(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n\npub fn shipping_fee(items: u32, free_threshold: u32) -> u32 {\n    if items >= free_threshold {\n        0\n    } else {\n        499\n    }\n}\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        "use boundary_gap_fixture::{discounted_total, shipping_fee};\n\n#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n\n#[test]\nfn small_order_pays_shipping() {\n    assert_eq!(shipping_fee(1, 10), 499);\n}\n\n#[test]\nfn huge_order_ships_free() {\n    assert_eq!(shipping_fee(10_000, 10), 0);\n}\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src", "tests"])?;
    git_commit(root, "two-seam fixture source")?;
    Ok(())
}

/// Populate a committed workspace whose one function holds two boundary
/// seams with the same file, owner, kind and expression, so the producer gap
/// ID cannot tell them apart.
fn populate_duplicate_expression_fixture(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn tiered(amount: i32, threshold: i32) -> i32 {\n    let base = if amount >= threshold {\n        10\n    } else {\n        0\n    };\n    let bonus = if amount >= threshold {\n        5\n    } else {\n        0\n    };\n    base + bonus\n}\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        "use boundary_gap_fixture::tiered;\n\n#[test]\nfn below_threshold_pays_nothing() {\n    assert_eq!(tiered(50, 100), 0);\n}\n\n#[test]\nfn far_above_threshold_pays() {\n    assert_eq!(tiered(10_000, 100), 15);\n}\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src", "tests"])?;
    git_commit(root, "duplicate-expression fixture source")?;
    Ok(())
}

const TRIPLE_LIB: &str = "pub fn tiered(amount: i32, threshold: i32) -> i32 {\n    let base = if amount >= threshold {\n        10\n    } else {\n        0\n    };\n    let bonus = if amount >= threshold {\n        5\n    } else {\n        0\n    };\n    let extra = if amount >= threshold {\n        2\n    } else {\n        0\n    };\n    base + bonus + extra\n}\n";
/// The triple fixture after weakening only occurrences 1 and 3
/// (`>=` -> `>` on lines 2 and 12; line 7 is unchanged).
const TRIPLE_LIB_WEAKENED_1_AND_3: &str = "pub fn tiered(amount: i32, threshold: i32) -> i32 {\n    let base = if amount > threshold {\n        10\n    } else {\n        0\n    };\n    let bonus = if amount >= threshold {\n        5\n    } else {\n        0\n    };\n    let extra = if amount > threshold {\n        2\n    } else {\n        0\n    };\n    base + bonus + extra\n}\n";

/// Populate a committed workspace whose one function holds three boundary
/// seams with the same file, owner, kind and expression (lines 2, 7, 12).
fn populate_triple_expression_fixture(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), TRIPLE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        "use boundary_gap_fixture::tiered;\n\n#[test]\nfn below_threshold_pays_nothing() {\n    assert_eq!(tiered(50, 100), 0);\n}\n\n#[test]\nfn far_above_threshold_pays() {\n    assert_eq!(tiered(10_000, 100), 17);\n}\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src", "tests"])?;
    git_commit(root, "triple-expression fixture source")?;
    Ok(())
}

/// Populate a committed workspace with no actionable seam: an empty
/// library. Takes the root instead of minting it so the [`Fixture`]
/// guard owns the directory before any fallible step can leak it.
fn populate_empty_fixture(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "// no public behavior yet\n")
        .map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src"])?;
    git_commit(root, "empty fixture source")?;
    Ok(())
}

/// A self-cleaning fixture workspace: dropping it removes the directory, so
/// tests cannot leak temp checkouts on failure.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn boundary(label: &str) -> Result<Self, String> {
        let fixture = Self {
            root: unique_temp_workspace(label),
        };
        populate_boundary_fixture(&fixture.root)?;
        Ok(fixture)
    }

    fn two_seam(label: &str) -> Result<Self, String> {
        let fixture = Self {
            root: unique_temp_workspace(label),
        };
        populate_two_seam_fixture(&fixture.root)?;
        Ok(fixture)
    }

    fn empty(label: &str) -> Result<Self, String> {
        let fixture = Self {
            root: unique_temp_workspace(label),
        };
        populate_empty_fixture(&fixture.root)?;
        Ok(fixture)
    }

    fn dir(label: &str) -> Result<Self, String> {
        let fixture = Self {
            root: unique_temp_workspace(label),
        };
        std::fs::create_dir_all(&fixture.root).map_err(|error| format!("cwd: {error}"))?;
        Ok(fixture)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A fresh directory under a temp base that no workspace, package or Git top
/// level encloses, for the #12417 discovery-gate controls. `TMPDIR` can sit
/// inside a checkout (an anchored root, where the gate is silent), so fall
/// back to the process temp dir and `/tmp`, and fail loudly if none is free
/// of markers: a silent early return would leave the refusal unchecked.
#[cfg(unix)]
fn marker_free_dir(label: &str) -> Result<PathBuf, String> {
    let anchored = |dir: &Path| {
        dir.ancestors().any(|ancestor| {
            [
                "Cargo.toml",
                ".git",
                "package.json",
                "pyproject.toml",
                "setup.py",
                "setup.cfg",
            ]
            .iter()
            .any(|name| ancestor.join(name).exists())
        })
    };
    let candidates = [
        std::env::var_os("TMPDIR").map(PathBuf::from),
        Some(std::env::temp_dir()),
        Some(PathBuf::from("/tmp")),
    ];
    let base = candidates
        .into_iter()
        .flatten()
        .filter_map(|dir| dir.canonicalize().ok())
        .find(|dir| !anchored(dir))
        .ok_or("no temp directory outside every project was found for the unanchored control")?;
    // Claim a new leaf atomically, so an old fixture or a directory link
    // can never introduce a Git anchor below the checked ancestors.
    tempfile::Builder::new()
        .prefix(&format!("ripr-{label}-"))
        .tempdir_in(base)
        .map(|dir| dir.keep())
        .map_err(|error| error.to_string())
}

fn attempt_ids(root: &Path) -> Vec<String> {
    let dir = root.join("target/ripr/repair-attempts");
    let mut ids = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return ids;
    };
    for entry in entries.flatten() {
        if entry.path().join("attempt.json").is_file() {
            ids.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    ids.sort();
    ids
}

fn read_manifest(root: &Path, attempt_id: &str) -> Result<serde_json::Value, String> {
    let bytes = manifest_bytes(root, attempt_id)?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("manifest for {attempt_id} is not JSON: {error}"))
}

fn manifest_bytes(root: &Path, attempt_id: &str) -> Result<Vec<u8>, String> {
    std::fs::read(
        root.join("target/ripr/repair-attempts")
            .join(attempt_id)
            .join("attempt.json"),
    )
    .map_err(|error| format!("read manifest bytes for {attempt_id}: {error}"))
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_exit(output: &Output, expected: i32, label: &str) {
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{label}: expected exit {expected}\nstdout:\n{}\nstderr:\n{}",
        stdout_text(output),
        stderr_text(output)
    );
}

/// #11597: a refusal prints exactly one typed `refusal code=` stderr line,
/// beside its unchanged prose, and no other code line.
fn assert_refusal_code(output: &Output, code: &str, disposition: &str, label: &str) {
    let stderr = stderr_text(output);
    let expected = format!("ripr: refusal code={code} disposition={disposition}");
    let lines: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains("refusal code="))
        .collect();
    assert_eq!(
        lines,
        vec![expected.as_str()],
        "{label}: expected exactly the code line `{expected}`\nstderr:\n{stderr}"
    );
    // #12193: the machine line follows the prose; stderr never opens with it.
    assert!(
        !stderr.starts_with("ripr: refusal code="),
        "{label}: the first stderr line must be plain words, not the code line\nstderr:\n{stderr}"
    );
}

/// The one next command a successful before phase printed (#13803): the
/// stdout `Next, after the test edit:` line of a human start, or the stderr
/// `ripr: attempt next command:` line that `--json` and an ambiguous
/// baseline keep.
fn printed_before_next_command(output: &Output) -> Result<String, String> {
    let stdout = stdout_text(output);
    let stderr = stderr_text(output);
    let from_stdout = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Next, after the test edit: "));
    // A rendered human summary owns the next command: it may not move back
    // to stderr. Only `--json` or an ambiguous-baseline start, which keep
    // the stderr protocol line, read it there.
    let human_summary = stdout.contains("Repair prepared for seam")
        && !stdout.contains("baseline records `ambiguous: true`");
    from_stdout
        .or_else(|| {
            (!human_summary)
                .then(|| {
                    stderr
                        .lines()
                        .find_map(|line| line.strip_prefix("ripr: attempt next command: "))
                })
                .flatten()
        })
        .map(str::to_string)
        .ok_or_else(|| {
            format!("before phase printed no next command:\nstdout:\n{stdout}\nstderr:\n{stderr}")
        })
}

fn attempt_id_from_before(output: &Output) -> Result<String, String> {
    let command = printed_before_next_command(output)?;
    command
        .split_whitespace()
        .skip_while(|word| *word != "--attempt")
        .nth(1)
        .map(|id| id.trim_matches('\'').to_string())
        .ok_or_else(|| format!("before phase next command names no attempt:\n{command}"))
}

/// Control 1: no current actionable item — `ripr repair` emits an honest
/// inspect/setup/limitation action and creates no attempt.
#[test]
fn repair_without_actionable_item_creates_no_attempt() -> Result<(), String> {
    let fixture = Fixture::empty("facade-empty")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    // A deliberate named outcome, not a failure: exit 3, stdout empty.
    assert_exit(&repair, 3, "repair with no actionable item");
    assert_refusal_code(
        &repair,
        "no_eligible_seam",
        "not_started",
        "no_eligible_seam",
    );
    let stdout = stdout_text(&repair);
    assert!(
        stdout.is_empty(),
        "refusal must leave stdout empty:\n{stdout}"
    );
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains("no gaps visible"),
        "must report the honest setup outcome:\n{stderr}"
    );
    assert!(
        stderr.contains("ripr pilot --root"),
        "must name the inspect route:\n{stderr}"
    );
    assert!(
        !stderr.contains("next action: run_command"),
        "must not decide executable with no actionable item:\n{stderr}"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "no attempt may be created without an actionable item"
    );
    assert!(
        !root.join("target/ripr/repair-attempts").exists(),
        "no attempt store may be created without an actionable item"
    );
    // #20589: with no spots at all the reason is the whole answer, so
    // `continue` prints it instead of pointing at `ripr repair`.
    let reason = "the search for repairable spots is not narrowed";
    assert!(
        stderr.contains(reason),
        "precondition: repair gives it:\n{stderr}"
    );
    let cont = stderr_text(&run_ripr(root, &["continue", "--root", &root_arg])?);
    assert!(
        cont.contains(reason) && !cont.contains("lists the reasons"),
        "continue must keep the only reason:\n{cont}"
    );
    assert_eq!(cont.matches(" not narrowed to ").count(), 1, "{cont}");
    Ok(())
}

/// An explicit check base is not retained by bare repair. A clean main branch
/// can therefore have a real diff gap even when the seam inventory is empty.
/// The gap sits two commits back, behind a docs-only commit, so the range
/// bare `ripr check` and bare repair read on this clean branch (the last
/// commit, #16082) is not the explicit check's range.
#[cfg(feature = "lang-python")]
#[test]
fn repair_after_explicit_base_check_points_back_to_its_gap_start() -> Result<(), String> {
    let fixture = Fixture::dir("repair-explicit-check-base")?;
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("pricing.py"),
        "def price(amount):\n    return amount - 10 if amount >= 100 else amount\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join("tests/test_pricing.py"), "from pricing import price\n\ndef test_below():\n    assert price(99) == 99\n\ndef test_above():\n    assert price(101) == 91\n").map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["branch", "-M", "main"])?;
    run_git(root, &["add", "."])?;
    git_commit(root, "base")?;
    std::fs::write(
        root.join("pricing.py"),
        "def price(amount):\n    return amount - 10 if amount > 100 else amount\n",
    )
    .map_err(|e| e.to_string())?;
    run_git(root, &["add", "pricing.py"])?;
    git_commit(root, "change")?;
    std::fs::write(root.join("README.md"), "pricing\n").map_err(|e| e.to_string())?;
    run_git(root, &["add", "README.md"])?;
    git_commit(root, "docs")?;

    let check = run_ripr(root, &["check", "--base", "HEAD~2"])?;
    assert_exit(&check, 0, "explicit-base check");
    let check_out = stdout_text(&check);
    let gap = "gap:python:pricing.py:price:predicate_boundary:predicate:amount-10_if_amount>100_else_amount";
    assert!(
        check_out.contains("amount == 100"),
        "check must name the missing boundary:\n{check_out}"
    );
    let start_line = check_out
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("ripr agent repair --gap-id "))
        .ok_or_else(|| format!("check printed no gap-bound start:\n{check_out}"))?;
    assert!(
        start_line.contains(gap)
            && start_line.contains("--base")
            && start_line.contains("HEAD~2")
            && start_line.contains("--phase before"),
        "start must bind the selected gap and base: {start_line}"
    );
    let repair = run_ripr(root, &["repair"])?;
    assert_exit(&repair, 3, "bare repair");
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains("does not reuse the diff or base")
            && stderr.contains("start printed by that check")
            && stderr.contains("original --base"),
        "repair must preserve the original diff route:\n{stderr}"
    );
    assert!(
        !stderr.contains("analyze the workspace before starting"),
        "must not claim analysis is missing:\n{stderr}"
    );
    assert!(
        stdout_text(&repair).is_empty() && attempt_ids(root).is_empty(),
        "bare repair must not start an inferred gap"
    );

    let start = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--gap-id",
            gap,
            "--base",
            "HEAD~2",
            "--root",
            &root.to_string_lossy(),
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&start, 0, "printed gap start");
    assert_eq!(
        attempt_ids(root).len(),
        1,
        "the exact check subject must start"
    );
    Ok(())
}

/// Switches the Python and TypeScript preview adapters on for a fixture, so a
/// test of the enabled-language repair guidance does not depend on zero-config
/// marker detection (#13571).
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn enable_preview_languages(root: &Path) -> Result<(), String> {
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\", \"python\", \"typescript\"]\n",
    )
    .map_err(|e| e.to_string())
}

/// #13571: a Python change in a repo with no project marker and no
/// `ripr.toml` is not analyzed, so `ripr repair` says that and names the
/// `ripr.toml` line, instead of pointing at a `ripr check` that analyzes
/// nothing.
#[test]
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn repair_with_python_not_enabled_says_it_was_not_analyzed() -> Result<(), String> {
    let fixture = Fixture::empty("facade-python-not-enabled")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::create_dir_all(root.join("lib")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("lib/pricing.py"),
        "def limit(x):\n    return x > 3\n",
    )
    .map_err(|e| e.to_string())?;
    run_git(root, &["add", "lib"])?;
    git_commit(root, "add flat python")?;
    std::fs::write(
        root.join("lib/pricing.py"),
        "def limit(x):\n    return x >= 3\n",
    )
    .map_err(|e| e.to_string())?;
    let stderr = nonrust_repair_stderr(root, &root_arg)?;
    assert!(
        stderr.contains("is Python, and ripr did not analyze it")
            && stderr.contains("not enabled here")
            && stderr.contains("enabled = [\"rust\", \"python\"]"),
        "must say Python was not analyzed and how to enable it:\n{stderr}"
    );
    assert!(
        !stderr.contains("seam flow is Rust only") && !stderr.contains("verify command"),
        "must not promise a by-hand route that check cannot back:\n{stderr}"
    );
    // Control: enabling the adapter restores the enabled-language guidance.
    enable_preview_languages(root)?;
    let enabled = nonrust_repair_stderr(root, &root_arg)?;
    assert!(
        enabled.contains("is Python.\nThe `ripr repair` seam flow is Rust only."),
        "enabled Python keeps the gap-bound guidance:\n{enabled}"
    );
    Ok(())
}

#[test]
fn flat_python_names_a_missing_build_before_the_config_step()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::dir("flat-python-build-step")?;
    let root = &fixture.root;
    run_git(root, &["init", "-q", "-b", "main"])?;
    std::fs::create_dir(root.join("lib"))?;
    let source = root.join("lib/pricing.py");
    std::fs::write(&source, "def fee(amount):\n    return amount * 3\n")?;
    run_git(root, &["add", "lib/pricing.py"])?;
    git_commit(root, "add flat Python source")?;
    std::fs::write(source, "def fee(amount):\n    return amount * 4\n")?;

    let brief = run_ripr(
        root,
        &[
            "agent",
            "brief",
            "--root",
            ".",
            "--files",
            "lib/pricing.py",
            "--json",
        ],
    )?;
    assert_exit(&brief, 0, "flat Python brief");
    let json: serde_json::Value = serde_json::from_slice(&brief.stdout)?;
    let warning = json["warnings"]
        .as_array()
        .ok_or("brief warnings")?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .find(|warning| warning.contains("the changed code is Python"))
        .ok_or("missing Python warning")?;
    let repair = nonrust_repair_stderr(root, ".")?;
    for (message, config_step) in [
        (warning, "add \"python\""),
        (repair.as_str(), "[languages]\nenabled"),
    ] {
        let (before_config, _) = message
            .split_once(config_step)
            .ok_or_else(|| format!("missing config step in {message}"))?;
        assert!(before_config.contains("did not analyze it"), "{message}");
        assert_eq!(
            before_config.contains("rebuild ripr with Cargo feature `lang-python`"),
            !cfg!(feature = "lang-python"),
            "{message}"
        );
    }
    Ok(())
}

/// #13571: the printed `ripr.toml` line still names `rust` when the root has a
/// space in it (the message quotes the root; the Rust marker probe must use
/// the real path), and a second disabled language is named too.
#[test]
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn repair_not_enabled_line_keeps_rust_for_a_spaced_root_and_names_every_language()
-> Result<(), String> {
    let fixture = Fixture::empty("facade python off spaced")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    assert!(
        root_arg.contains(' '),
        "fixture root must contain a space: {root_arg}"
    );
    std::fs::create_dir_all(root.join("lib")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("lib/pricing.py"), "T = 10\n").map_err(|e| e.to_string())?;
    std::fs::write(root.join("lib/pricing.ts"), "export const t = 10;\n")
        .map_err(|e| e.to_string())?;
    run_git(root, &["add", "lib"])?;
    git_commit(root, "add flat sources")?;
    std::fs::write(root.join("lib/pricing.py"), "T = 11\n").map_err(|e| e.to_string())?;
    std::fs::write(root.join("lib/pricing.ts"), "export const t = 11;\n")
        .map_err(|e| e.to_string())?;
    let stderr = nonrust_repair_stderr(root, &root_arg)?;
    assert!(
        stderr.contains("is Python and TypeScript, and ripr did not analyze it")
            && stderr.contains("enabled = [\"rust\", \"python\", \"typescript\"]"),
        "must keep rust and name both languages for a spaced root:\n{stderr}"
    );
    Ok(())
}

/// #10682: when the changed code is Python or TypeScript, `ripr repair` says
/// repair start covers Rust only and points at `ripr check`'s manual route
/// instead of looping through `ripr pilot`.
#[test]
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn repair_with_changed_non_rust_code_says_rust_only() -> Result<(), String> {
    let fixture = Fixture::empty("facade-nonrust")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    enable_preview_languages(root)?;
    std::fs::write(root.join("pricing.ts"), "export const t = 10;\n").map_err(|e| e.to_string())?;
    std::fs::write(root.join("pricing.py"), "T = 10\n").map_err(|e| e.to_string())?;
    run_git(root, &["add", "pricing.ts", "pricing.py"])?;
    git_commit(root, "add non-rust sources")?;
    std::fs::write(root.join("pricing.ts"), "export const t = 11;\n").map_err(|e| e.to_string())?;
    std::fs::write(root.join("pricing.py"), "T = 11\n").map_err(|e| e.to_string())?;
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with changed non-Rust code");
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains("is Python and TypeScript.\nThe `ripr repair` seam flow is Rust only."),
        "must say plainly that the seam flow is Rust only:\n{stderr}"
    );
    // #13790: the gap-bound start is named as the one `ripr check` prints
    // when a gap is ready, never composed here, and the by-hand route stays.
    assert!(
        stderr.contains(
            "Python and TypeScript preview gaps start with the `ripr agent repair --gap-id ...` command that `ripr check --root .` prints when one is ready."
        ) && stderr.contains(
            "Otherwise, follow the finding's safe next action in `ripr check --root .`. Run the focused test when one is named."
        ),
        "must point at the check finding's start and manual route:\n{stderr}"
    );
    // #13790: short lines with a root relative to the working directory, not
    // the old run-on sentence with the absolute path.
    assert!(
        !stderr.contains(&root_arg)
            && !stderr.contains("works from Rust gaps only")
            && !stderr.contains("repair packet is complete"),
        "must not repeat the old run-on wording or the absolute root:\n{stderr}"
    );
    assert!(
        !stderr.contains("analyze the workspace") && !stderr.contains("ripr pilot"),
        "must not loop back through pilot:\n{stderr}"
    );
    Ok(())
}

/// A JavaScript-only change keeps its own output label in the same repair
/// guidance and still carries the TypeScript-family gap-bound start (#17224).
/// The positive text is mutation-sensitive: path routing alone would say
/// TypeScript, while dropping the JavaScript start arm would omit the start.
#[test]
#[cfg(feature = "lang-typescript")]
fn repair_with_changed_javascript_names_javascript_gap_start() -> Result<(), String> {
    let fixture = Fixture::empty("facade-javascript-repair-guidance")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join("pricing.js"), "export const t = 10;\n").map_err(|e| e.to_string())?;
    run_git(root, &["add", "ripr.toml", "pricing.js"])?;
    git_commit(root, "add javascript source")?;
    std::fs::write(root.join("pricing.js"), "export const t = 11;\n").map_err(|e| e.to_string())?;
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with changed JavaScript");
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains("is JavaScript.\nThe `ripr repair` seam flow is Rust only.")
            && stderr.contains(
                "JavaScript preview gaps start with the `ripr agent repair --gap-id ...` command"
            )
            && !stderr.contains("is TypeScript."),
        "must name JavaScript and keep the family start route:\n{stderr}"
    );
    Ok(())
}

/// A strong existing assertion can detect a boundary the Python adapter cannot
/// evaluate. Keep the diagnostic, test placement and packet authority independent.
#[test]
#[cfg(feature = "lang-python")]
fn computed_python_boundary_guidance_preserves_missing_and_witnessed_controls() -> Result<(), String>
{
    for (name, operand, call, class) in [
        (
            "computed",
            "len(value)",
            r#"budget(os.environ.get("RIPR_TEST_WORD", "abc"), 3)"#,
            "weakly_exposed",
        ),
        // `len("abc")` is 3: the old comparison returns 0 and fails the test.
        ("counted", "len(value)", r#"budget("abc", 3)"#, "exposed"),
        ("missing", "value", "budget(1, 3)", "weakly_exposed"),
        ("witnessed", "value", "budget(3, 3)", "exposed"),
    ] {
        let fixture = Fixture::dir(name)?;
        let root = &fixture.root;
        init_repo(root)?;
        std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("pyproject.toml"),
            "[project]\nname = 'budget'\nversion = '0.1.0'\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("tests/test_budget.py"),
            format!("import os\n\nfrom pricing import budget\n\ndef test_budget():\n    assert {call} == 1\n"),
        )
        .map_err(|e| e.to_string())?;
        for operator in ["<", "<="] {
            std::fs::write(root.join("pricing.py"), format!("def budget(value, maximum):\n    if {operand} {operator} maximum:\n        return 1\n    return 0\n"))
                .map_err(|e| e.to_string())?;
            run_git(root, &["add", "-A"])?;
            git_commit(root, operator)?;
        }
        let output = run_ripr(
            root,
            &[
                "check",
                "--base",
                "HEAD~1",
                "--committed",
                "--format",
                "json",
            ],
        )?;
        let report: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
        let finding = &report["findings"][0];
        assert_eq!(finding["classification"], class, "{name}: {finding}");
        let cap = "boundary_input_not_established";
        assert_eq!(
            finding["confidence_basis"].to_string().contains(cap),
            name == "computed"
        );
        let node = "tests/test_budget.py::test_budget";
        if name == "missing" {
            assert_eq!(
                finding["missing_discriminators"][0]["value"],
                "value == maximum"
            );
            assert!(finding.get("python_repair_card").is_some(), "{finding}");
            let gap = finding["canonical_gap_id"]
                .as_str()
                .ok_or("missing gap id")?;
            let human = stdout_text(&run_ripr(
                root,
                &["check", "--base", "HEAD~1", "--committed"],
            )?);
            assert!(human.contains("Missing check:"), "{human}");
            assert!(
                human
                    .lines()
                    .any(|line| line.contains("ripr agent repair --gap-id") && line.contains(gap)),
                "{human}"
            );
        } else if name == "computed" {
            assert!(finding.get("python_repair_card").is_none());
            assert!(
                finding["missing_discriminators"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
            );
            assert_eq!(finding["repair_placement"]["suggested_test_node_id"], node);
            assert!(
                finding["recommended_next_step"]
                    .as_str()
                    .is_some_and(|step| step.contains("run the focused test")),
                "{finding}"
            );
            let human = stdout_text(&run_ripr(
                root,
                &["check", "--base", "HEAD~1", "--committed"],
            )?);
            assert!(
                human.contains("Analyzer limit:") && !human.contains("Missing check:"),
                "{human}"
            );
            assert!(
                human.contains("Why weak: static evidence cannot tell whether"),
                "{human}"
            );
            assert!(
                human.contains(node) && human.contains("inspect the related test inputs"),
                "{human}"
            );
            assert!(
                !human.contains("add the missing check") && !human.contains("add or strengthen"),
                "{human}"
            );
            let id = finding["id"].as_str().ok_or("missing finding id")?;
            let context = run_ripr(root, &["context", "--base", "HEAD~1", "--at", id, "--json"])?;
            let packet: serde_json::Value =
                serde_json::from_slice(&context.stdout).map_err(|e| e.to_string())?;
            assert_eq!(packet["confidence_basis"], finding["confidence_basis"]);
        }
    }
    Ok(())
}

/// #13790: a Python project whose committed change edits a two-comparison
/// predicate (`rate < 0 or rate >= 1`) and a single-boundary one
/// (`amount >= 100`) in the same function.
#[cfg(feature = "lang-python")]
fn python_two_boundary_fixture(label: &str) -> Result<Fixture, String> {
    let fixture = Fixture::dir(label)?;
    let root = &fixture.root;
    init_repo(root)?;
    std::fs::create_dir_all(root.join("shop")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("pyproject.toml"),
        "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join("shop/__init__.py"), "").map_err(|e| e.to_string())?;
    let source = |rate: &str, amount: &str| {
        format!(
            "def discount(amount, rate):\n    if rate < 0 or rate {rate} 1:\n        raise ValueError(\"bad rate\")\n    if amount {amount} 100:\n        return amount * (1 - rate)\n    return amount\n"
        )
    };
    std::fs::write(root.join("shop/pricing.py"), source(">", ">")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("tests/test_pricing.py"),
        "from shop.pricing import discount\n\n\ndef test_discount_large():\n    assert discount(200, 0.5) == 100\n\n\ndef test_discount_small():\n    assert discount(50, 0.5) == 50\n",
    )
    .map_err(|e| e.to_string())?;
    run_git(root, &["add", "-A"])?;
    git_commit(root, "base")?;
    std::fs::write(root.join("shop/pricing.py"), source(">=", ">=")).map_err(|e| e.to_string())?;
    run_git(root, &["add", "-A"])?;
    git_commit(root, "change both boundaries")?;
    Ok(fixture)
}

/// #13790/#14345: when the shared readiness owner refuses a Python gap whose
/// predicate holds several comparisons, the refusal names that reason and the
/// conditional inspect-and-run step, and `ripr check` still offers no
/// start for it (fail-closed). Control: the single-boundary gap in the same
/// file keeps its start and its refusal-free check route.
#[test]
#[cfg(feature = "lang-python")]
fn agent_repair_refusal_names_a_multi_comparison_predicate() -> Result<(), String> {
    let fixture = python_two_boundary_fixture("facade-python-two-boundary")?;
    let root = &fixture.root;
    let multi =
        "gap:python:shop/pricing.py:discount:predicate_boundary:predicate:rate<0_or_rate>=1";
    let single = "gap:python:shop/pricing.py:discount:predicate_boundary:predicate:amount>=100";

    let check = run_ripr(root, &["check", "--quiet", "--base", "HEAD~1"])?;
    let human = stdout_text(&check);
    let starts = |gap: &str| {
        human
            .lines()
            .any(|line| line.contains("ripr agent repair --gap-id") && line.contains(gap))
    };
    assert!(
        starts(single),
        "control: the single-boundary gap keeps its start:\n{human}"
    );
    assert!(
        !starts(multi),
        "the multi-comparison gap must get no start:\n{human}"
    );

    let refused = run_ripr(
        root,
        &[
            "agent", "repair", "--gap-id", multi, "--base", "HEAD~1", "--phase", "before",
        ],
    )?;
    assert_exit(&refused, 3, "agent repair on a multi-comparison gap");
    assert!(
        stdout_text(&refused).is_empty(),
        "without --json the refusal writes nothing on stdout:\n{}",
        stdout_text(&refused)
    );
    let stderr = stderr_text(&refused);
    // #14345: the producer cannot tell which comparison a test call places,
    // so the refusal names the compound predicate and the conditional
    // inspect-and-run step, and no longer proposes a row per boundary (that
    // shape named the unchanged arm too, e.g. `mask == 32`).
    assert!(
        !stderr.contains("not_repairable")
            && !stderr.contains("agent-packet eligible")
            && stderr.contains("ripr has no bounded repair route and verify command for this gap")
            && stderr.contains(
                "The changed predicate `rate < 0 or rate >= 1` holds 2 relational comparisons; static evidence cannot establish which boundary a related test call pins"
            )
            && stderr.contains("By hand: inspect the related test inputs and run the focused test.")
            && !stderr.contains("row per boundary")
            && stderr.contains("no repair attempt was started"),
        "the refusal must name the reason and the conditional by-hand step:\n{stderr}"
    );
    Ok(())
}

/// #19533: the gap-bound start refused because the gap's packet is not ready
/// is a typed not-started refusal like `ripr repair`: exit 3, and under
/// `--json` one `cli_refusal` document on stdout with the code and
/// disposition. The stderr prose says why in plain words and keeps the manual
/// route. Controls: a malformed gap id is still a usage error (exit 2, no
/// typed document), and a stale gap id keeps its own exit-2 refusal.
#[test]
#[cfg(feature = "lang-python")]
fn agent_repair_gap_not_ready_is_a_typed_refusal_under_json() -> Result<(), String> {
    let fixture = python_two_boundary_fixture("facade-python-gap-not-ready-json")?;
    let root = &fixture.root;
    let multi =
        "gap:python:shop/pricing.py:discount:predicate_boundary:predicate:rate<0_or_rate>=1";

    let refused = run_ripr(
        root,
        &[
            "agent", "repair", "--gap-id", multi, "--base", "HEAD~1", "--phase", "before", "--json",
        ],
    )?;
    assert_exit(&refused, 3, "agent repair --json on a not-ready gap");
    let document: serde_json::Value = serde_json::from_str(&stdout_text(&refused))
        .map_err(|error| format!("stdout must be one cli_refusal document: {error}"))?;
    assert_eq!(document["error"]["code"], "seam_not_repair_eligible");
    assert_eq!(document["error"]["disposition"], "not_started");
    assert_eq!(document["status"], "refused");
    assert!(
        document["error"]["next"].is_null(),
        "a not-ready gap has no next command to offer: {document}"
    );
    let stderr = stderr_text(&refused);
    assert!(
        !stderr.contains("not_repairable")
            && !stderr.contains("agent-packet eligible")
            && stderr.contains("the repair packet is not ready: ripr has no bounded repair route")
            && stderr.contains("remain the manual route")
            && stderr.contains("refusal code=seam_not_repair_eligible disposition=not_started"),
        "the refusal must say why in plain words and keep the manual route:\n{stderr}"
    );

    // Negative control: a malformed gap id is an invocation error, not a
    // typed refusal.
    let malformed = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--gap-id",
            "not-a-gap-id",
            "--base",
            "HEAD~1",
            "--phase",
            "before",
            "--json",
        ],
    )?;
    assert_exit(&malformed, 2, "agent repair --json on a malformed gap id");
    assert!(
        !stderr_text(&malformed).contains("refusal code=seam_not_repair_eligible"),
        "a malformed gap id must not be the typed not-ready refusal:\n{}",
        stderr_text(&malformed)
    );

    // Negative control at the same boundary: a well-formed gap id the
    // analysis does not hold reaches the gap-bound start and keeps its own
    // exit-2 refusal, with no typed code.
    let stale = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--gap-id",
            "gap:python:shop/pricing.py:discount:predicate_boundary:predicate:amount>=999",
            "--base",
            "HEAD~1",
            "--phase",
            "before",
            "--json",
        ],
    )?;
    assert_exit(&stale, 2, "agent repair --json on a stale gap id");
    let stale_stderr = stderr_text(&stale);
    assert!(
        stale_stderr.contains("names no current Python gap")
            && !stale_stderr.contains("refusal code=seam_not_repair_eligible"),
        "a stale gap id must keep its own unknown-gap refusal, not the typed not-ready one:\n{stale_stderr}"
    );
    Ok(())
}

/// #13790 negative (CLI): an unknown-gap refusal in a repo that holds a
/// multi-comparison gap keeps its own reason and gains no multi-comparison
/// wording. The not-ready decline for a non-multi-comparison record is pinned
/// by the unit test `other_declines_keep_the_owner_reason_unchanged`.
#[test]
#[cfg(feature = "lang-python")]
fn agent_repair_refusal_for_an_unknown_python_gap_keeps_its_own_reason() -> Result<(), String> {
    let fixture = python_two_boundary_fixture("facade-python-unknown-gap")?;
    let root = &fixture.root;
    let refused = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--gap-id",
            "gap:python:shop/pricing.py:discount:predicate_boundary:predicate:amount>=999",
            "--base",
            "HEAD~1",
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&refused, 2, "agent repair on an unknown Python gap");
    let stderr = stderr_text(&refused);
    assert!(
        stderr.contains("names no current Python gap")
            && !stderr.contains("comparisons")
            && !stderr.contains("one test row per boundary"),
        "an unrelated refusal must keep its own reason:\n{stderr}"
    );
    Ok(())
}

/// Shared setup for the #10682 non-Rust guidance tests: a base branch, then a
/// feature branch the test commits to.
fn nonrust_repair_stderr(root: &Path, root_arg: &str) -> Result<String, String> {
    let repair = run_ripr(root, &["repair", "--root", root_arg])?;
    assert_exit(&repair, 3, "repair with non-Rust change");
    Ok(stderr_text(&repair))
}

/// #10682: a clean branch whose change is committed (no dirty tree) reads the
/// same committed diff `ripr check` analyzes, not just `git diff HEAD`.
#[test]
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn repair_with_committed_only_non_rust_change_says_rust_only() -> Result<(), String> {
    let fixture = Fixture::empty("facade-nonrust-committed")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    enable_preview_languages(root)?;
    std::fs::write(root.join("pricing.ts"), "export const t = 10;\n").map_err(|e| e.to_string())?;
    run_git(root, &["add", "pricing.ts"])?;
    git_commit(root, "add ts")?;
    run_git(root, &["branch", "base-for-10682"])?;
    run_git(root, &["checkout", "-q", "-b", "feature"])?;
    std::fs::write(root.join("pricing.ts"), "export const t = 11;\n").map_err(|e| e.to_string())?;
    run_git(root, &["add", "pricing.ts"])?;
    git_commit(root, "change ts")?;
    let stderr = nonrust_repair_stderr(root, &root_arg)?;
    assert!(
        stderr.contains("is TypeScript.\nThe `ripr repair` seam flow is Rust only."),
        "committed-only change must be named:\n{stderr}"
    );
    assert!(!stderr.contains("ripr pilot"), "no pilot loop:\n{stderr}");
    Ok(())
}

/// #10682: a C-quoted (non-ASCII) filename is still recognised by extension.
#[test]
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn repair_with_quoted_non_rust_filename_says_rust_only() -> Result<(), String> {
    let fixture = Fixture::empty("facade-nonrust-quoted")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    enable_preview_languages(root)?;
    std::fs::write(root.join("café.ts"), "export const t = 10;\n").map_err(|e| e.to_string())?;
    run_git(root, &["add", "."])?;
    git_commit(root, "add quoted ts")?;
    std::fs::write(root.join("café.ts"), "export const t = 11;\n").map_err(|e| e.to_string())?;
    let stderr = nonrust_repair_stderr(root, &root_arg)?;
    assert!(
        stderr.contains("is TypeScript.\nThe `ripr repair` seam flow is Rust only."),
        "quoted filename must still be recognised:\n{stderr}"
    );
    Ok(())
}

/// #10682: a sibling package's edit is not this root's change.
#[test]
fn repair_ignores_non_rust_change_in_a_sibling_package() -> Result<(), String> {
    let fixture = Fixture::empty("facade-nonrust-sibling")?;
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("sibling")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("sibling/pricing.ts"), "export const t = 10;\n")
        .map_err(|e| e.to_string())?;
    run_git(root, &["add", "."])?;
    git_commit(root, "add sibling ts")?;
    std::fs::write(root.join("sibling/pricing.ts"), "export const t = 11;\n")
        .map_err(|e| e.to_string())?;
    let package_root = root.to_string_lossy().into_owned();
    // Explicit root is the Rust package dir; the ts edit lives outside it.
    std::fs::create_dir_all(root.join("pkg/src")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("pkg/Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(root.join("pkg/src/lib.rs"), "// none\n").map_err(|e| e.to_string())?;
    run_git(root, &["add", "pkg"])?;
    git_commit(root, "add pkg")?;
    std::fs::write(root.join("sibling/pricing.ts"), "export const t = 12;\n")
        .map_err(|e| e.to_string())?;
    let pkg = format!("{package_root}/pkg");
    let stderr = nonrust_repair_stderr(root, &pkg)?;
    assert!(
        !stderr.contains("TypeScript"),
        "sibling package edit must not be attributed to this root:\n{stderr}"
    );
    Ok(())
}

/// #10682: a deletion-only change gets no `check` finding, so the message
/// does not promise one.
#[test]
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn repair_with_deletion_only_non_rust_change_does_not_promise_a_finding() -> Result<(), String> {
    let fixture = Fixture::empty("facade-nonrust-deletion")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    enable_preview_languages(root)?;
    std::fs::write(
        root.join("pricing.ts"),
        "export const a = 1;\nexport const b = 2;\n",
    )
    .map_err(|e| e.to_string())?;
    run_git(root, &["add", "pricing.ts"])?;
    git_commit(root, "add ts")?;
    std::fs::write(root.join("pricing.ts"), "export const a = 1;\n").map_err(|e| e.to_string())?;
    let stderr = nonrust_repair_stderr(root, &root_arg)?;
    assert!(
        stderr.contains("only removes code") && !stderr.contains("verify command"),
        "deletion-only must not promise a finding:\n{stderr}"
    );
    Ok(())
}

/// #10682 negative control: a Rust-only change keeps the generic message.
#[test]
fn repair_with_rust_only_change_keeps_the_generic_message() -> Result<(), String> {
    let fixture = Fixture::empty("facade-rust-only")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::write(root.join("src/lib.rs"), "// still no public behavior\n")
        .map_err(|e| e.to_string())?;
    let stderr = nonrust_repair_stderr(root, &root_arg)?;
    assert!(
        stderr.contains("no gaps visible")
            && !stderr.contains("seam flow is Rust only")
            && !stderr.contains("preview gaps start with"),
        "Rust-only change must keep the generic message:\n{stderr}"
    );
    Ok(())
}

/// Control 2: exactly one current actionable item — `ripr repair` creates
/// exactly one attempt and returns the same card as the canonical route.
#[test]
fn repair_single_item_matches_advanced_card() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-single")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 0, "repair with one actionable item");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    let manifest = read_manifest(root, &ids[0])?;
    assert_eq!(manifest["seam_id"], FIXTURE_SEAM);
    assert_eq!(manifest["state"], "awaiting_edit");
    let persisted = manifest["next_command"]
        .as_str()
        .ok_or("manifest next_command missing")?;
    assert!(
        persisted.contains("ripr agent repair") && persisted.contains("--phase after"),
        "persisted next_command stays the advanced after spelling:\n{persisted}"
    );
    let printed = printed_before_next_command(&repair)?;
    // #13803: a human start prints the next command once, on stdout.
    assert!(
        !stderr_text(&repair).contains("ripr: attempt next command: "),
        "a human start must not repeat the next command on stderr:\n{}",
        stderr_text(&repair)
    );
    assert!(
        printed.starts_with("ripr continue --root ")
            && printed.contains(&format!("--attempt {}", ids[0])),
        "human next command must name `ripr continue`:\n{printed}"
    );
    assert!(
        !printed.contains("--phase after"),
        "human next command must not teach `--phase after`:\n{printed}"
    );
    // The compact RepairCard renders on stdout after the start, and every
    // line of the canonical `agent card` rendering appears in order.
    let card = run_ripr(
        root,
        &[
            "agent",
            "card",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
        ],
    )?;
    assert_exit(&card, 0, "agent card for the started seam");
    let facade_stdout = stdout_text(&repair);
    assert!(
        facade_stdout.contains(&format!("Next, after the test edit: {printed}")),
        "stdout trailer must name the same ordinary continue route:\n{facade_stdout}"
    );
    let facade_lines: Vec<&str> = facade_stdout.lines().collect();
    let card_stdout = stdout_text(&card);
    let mut cursor = 0usize;
    // The facade prints the start summary and then the card. Five card lines
    // would only repeat facts the summary just printed, so the facade card
    // omits them (token budget, `agent_output_budget`); each omitted line's
    // payload must still be present in the start summary.
    let omitted_prefixes = [
        "  Changed behavior: ",
        "  Suggested assertion: ",
        "  Next: write the test, then run `",
        "  Repair attempt: ",
        "  Machine-readable details (JSON): ",
    ];
    for line in card_stdout.lines() {
        if let Some(prefix) = omitted_prefixes
            .iter()
            .find(|prefix| line.starts_with(**prefix))
        {
            assert!(
                !facade_lines.contains(&line),
                "facade must not repeat the summary line {line:?}:\n{facade_stdout}"
            );
            let payload = line
                .trim_start_matches(*prefix)
                .trim_end_matches('`')
                .split(" (")
                .next()
                .unwrap_or_default();
            // Compare on the stable core of each payload: the continue
            // command and attempt id, the assertion text, the behavior text.
            let core = match *prefix {
                "  Next: write the test, then run `" => ids[0].as_str(),
                "  Repair attempt: " => ids[0].as_str(),
                "  Machine-readable details (JSON): " => "agent-packet.json",
                _ => payload,
            };
            assert!(
                facade_stdout.contains(core),
                "start summary lost the fact behind {line:?} (looked for {core:?}):\n{facade_stdout}"
            );
            continue;
        }
        let Some(offset) = facade_lines[cursor..].iter().position(|c| *c == line) else {
            return Err(format!(
                "card line {line:?} missing from facade output:\n{facade_stdout}"
            ));
        };
        cursor += offset + 1;
    }
    // The started attempt resolves under the advanced routes.
    let status = run_ripr(
        root,
        &[
            "agent",
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &ids[0],
            "--json",
        ],
    )?;
    assert_exit(&status, 0, "advanced status resolves the facade attempt");
    let report: serde_json::Value =
        serde_json::from_slice(&status.stdout).map_err(|error| format!("status JSON: {error}"))?;
    assert_eq!(report["attempt"]["attempt_id"], ids[0].as_str());
    assert_eq!(report["attempt"]["status_class"], "awaiting_edit");
    let status_command = report
        .pointer("/next_action/command")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("status JSON missing next_action.command:\n{report:#}"))?;
    assert_eq!(
        status_command, printed,
        "status must name the same ordinary continue route the before phase printed"
    );
    Ok(())
}

fn assert_no_repair_attempt_side_effects(root: &Path) {
    assert!(
        attempt_ids(root).is_empty(),
        "an ineligible explicit subject must create no repair attempt"
    );
    assert!(
        !root
            .join("target/ripr/repair-attempts/.before.lock")
            .exists(),
        "an ineligible explicit subject must not create the before-phase lock"
    );
    assert!(
        !root.join("target/ripr/repair-attempts").exists(),
        "an ineligible explicit subject must not create the repair-attempt store"
    );
}

/// #8166 Slice A (positive control): an explicit eligible seam still
/// starts exactly one before-phase attempt through the façade.
#[test]
fn repair_explicit_eligible_seam_starts_one_attempt() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-eligible-explicit")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&repair, 0, "repair with an explicit eligible seam");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], FIXTURE_SEAM);
    Ok(())
}

/// #17670: on a branch named `trunk` with no `origin/HEAD`, no default
/// base resolves. The facade's handoff card must still render (without a
/// changed-line witness) instead of exiting 3 after the attempt started.
#[test]
fn repair_explicit_seam_without_a_default_base_still_prints_its_card() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-no-default-base")?;
    let root = &fixture.root;
    run_git(root, &["branch", "-M", "trunk"])?;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&repair, 0, "repair with no resolvable default base");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], FIXTURE_SEAM);
    let stdout = stdout_text(&repair);
    assert!(
        stdout.contains(FIXTURE_SEAM),
        "the handoff card must still name the seam:\n{stdout}"
    );
    Ok(())
}

/// A topic branch whose production edit is two commits back and whose tip
/// commit only adds a README, with `main` before the production edit. Against
/// `main` the boundary seam is on changed lines; against `HEAD~1` nothing in
/// Rust changed.
fn populate_docs_tip_topic_fixture(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        FIXTURE_LIB.replace(
            "amount >= discount_threshold",
            "amount > discount_threshold",
        ),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join("tests/pricing.rs"), FIXTURE_WEAK_TEST).map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src", "tests"])?;
    git_commit(root, "fixture base")?;
    run_git(root, &["branch", "-M", "main"])?;
    run_git(root, &["checkout", "-q", "-b", "topic"])?;
    std::fs::write(root.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "production edit")?;
    std::fs::write(root.join("README.md"), "docs\n").map_err(|e| e.to_string())?;
    run_git(root, &["add", "README.md"])?;
    git_commit(root, "docs only")?;
    Ok(())
}

/// The card line only a changed-line witness adds (its limits).
const WITNESS_LIMITS_LINE: &str =
    "Limits: ripr does not know which line the related test's assertion is on";

/// #17681 review: the handoff card compares against the base `ripr repair`
/// was given, never silently against the default base. With `--base HEAD~1`
/// (a docs-only change) the card binds no witness, on the first start and on
/// the retry that resumes the same attempt; without `--base` the default
/// base (`main`, which sees the production edit) gives the card its witness.
#[test]
fn repair_card_compares_against_the_requested_base_on_start_and_retry() -> Result<(), String> {
    let requested = Fixture::dir("facade-card-requested-base")?;
    populate_docs_tip_topic_fixture(&requested.root)?;
    let root = &requested.root;
    let root_arg = root.to_string_lossy().into_owned();
    let args = ["repair", "--root", root_arg.as_str(), "--base", "HEAD~1"];
    for label in ["first start", "retry"] {
        let repair = run_ripr(root, &args)?;
        assert_exit(&repair, 0, label);
        let stdout = stdout_text(&repair);
        assert!(
            stdout.contains(FIXTURE_SEAM),
            "{label}: the card must name the seam:\n{stdout}"
        );
        assert!(
            !stdout.contains(WITNESS_LIMITS_LINE),
            "{label}: a witness from a base other than HEAD~1 was shown:\n{stdout}"
        );
    }
    assert_eq!(attempt_ids(root).len(), 1, "the retry resumes the attempt");

    let default_base = Fixture::dir("facade-card-default-base")?;
    populate_docs_tip_topic_fixture(&default_base.root)?;
    let root = &default_base.root;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 0, "control: default base");
    let stdout = stdout_text(&repair);
    assert!(
        stdout.contains(WITNESS_LIMITS_LINE),
        "control: against main the card must carry the witness:\n{stdout}"
    );
    Ok(())
}

/// #17681 review: the card's detail routes replay the comparison its witness
/// came from. On a repository with no default base (`trunk`, no
/// `origin/HEAD`), `ripr repair --base trunk` binds a witness, and the
/// verbose card's `ripr explain` and `ripr check` routes carry `--base trunk`
/// on the first start and on the retry; without it they could not run.
#[test]
fn repair_card_detail_routes_keep_the_requested_base() -> Result<(), String> {
    let fixture = Fixture::dir("facade-card-routes-base")?;
    populate_docs_tip_topic_fixture(&fixture.root)?;
    let root = &fixture.root;
    run_git(root, &["branch", "-m", "main", "trunk"])?;
    let root_arg = root.to_string_lossy().into_owned();
    let args = [
        "repair",
        "--root",
        root_arg.as_str(),
        "--base",
        "trunk",
        "--verbose",
    ];
    for label in ["first start", "retry"] {
        let repair = run_ripr(root, &args)?;
        assert_exit(&repair, 0, label);
        let stdout = stdout_text(&repair);
        assert!(
            stdout.contains("(finding probe:"),
            "{label}: against trunk the card must bind a finding:\n{stdout}"
        );
        let routes: Vec<&str> = stdout
            .lines()
            .filter(|line| line.contains("detail [") && line.contains("ripr "))
            .collect();
        for needle in [
            "ripr explain --base trunk ",
            "ripr check --base trunk --json",
        ] {
            assert!(
                routes.iter().any(|line| line.contains(needle)),
                "{label}: no detail route has `{needle}`:\n{stdout}"
            );
        }
        assert!(
            !routes
                .iter()
                .any(|line| line.contains("ripr explain probe:")
                    || line.ends_with("ripr check --json")),
            "{label}: a detail route dropped the requested base:\n{stdout}"
        );
    }
    assert_eq!(attempt_ids(root).len(), 1, "the retry resumes the attempt");
    Ok(())
}

/// #8166 Slice A: an explicit seam that is no longer repair-eligible
/// (its boundary is already gripped, so it is not a headline repair
/// target) must refuse as a Decision (exit 3) naming the ineligibility
/// reason, before any attempt or before-phase lock side effect.
#[test]
fn repair_explicit_ineligible_seam_refuses_without_attempt_or_lock() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-ineligible-seam")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{FIXTURE_WEAK_TEST}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|e| e.to_string())?;
    run_git(root, &["add", "tests/pricing.rs"])?;
    git_commit(root, "grip the boundary")?;
    let repair = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with an explicit ineligible seam");
    assert_refusal_code(
        &repair,
        "seam_not_repair_eligible",
        "not_started",
        "seam_not_repair_eligible",
    );
    assert!(
        stdout_text(&repair).is_empty(),
        "ineligibility refusal must leave stdout empty:\n{}",
        stdout_text(&repair)
    );
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains(FIXTURE_SEAM),
        "refusal must name the seam:\n{stderr}"
    );
    assert!(
        stderr.contains("existing tests already check it"),
        "refusal must name the ineligibility reason:\n{stderr}"
    );
    assert_no_repair_attempt_side_effects(root);
    Ok(())
}

/// #8166 Slice A: a canonical gap ID (and its seam ID) whose class is
/// configured off must refuse as a Decision (exit 3) naming the policy
/// reason, before any attempt or before-phase lock side effect.
#[test]
fn repair_explicit_policy_omitted_gap_and_seam_refuse_without_attempt_or_lock() -> Result<(), String>
{
    let fixture = Fixture::boundary("facade-ineligible-gap")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::write(
        root.join("ripr.toml"),
        "[severity.seams]\nweakly_gripped = \"off\"\n",
    )
    .map_err(|e| e.to_string())?;
    run_git(root, &["add", "ripr.toml"])?;
    git_commit(root, "configure weakly_gripped off")?;
    for item in [FIXTURE_GAP, FIXTURE_SEAM] {
        let repair = run_ripr(root, &["repair", item, "--root", &root_arg])?;
        assert_exit(&repair, 3, "repair with a policy-omitted explicit item");
        assert!(
            stdout_text(&repair).is_empty(),
            "policy refusal must leave stdout empty:\n{}",
            stdout_text(&repair)
        );
        let stderr = stderr_text(&repair);
        assert!(
            stderr.contains(item),
            "refusal must name the item {item}:\n{stderr}"
        );
        assert!(
            stderr.contains("configured off"),
            "refusal must name the policy ineligibility reason:\n{stderr}"
        );
        assert_no_repair_attempt_side_effects(root);
    }
    Ok(())
}

/// #8767: from a workspace member directory `repair`, `status`, `continue`
/// and `agent stub` use the resolved workspace root (attempt store under the
/// workspace `target/ripr`, never the member), and `pilot` keeps `--root .`
/// and an explicit `--out` as typed. Unix-only like the other implicit-root
/// smoke tests: the disclosure compares canonicalized temp paths.
#[cfg(unix)]
#[test]
fn member_directory_commands_use_the_resolved_workspace_root() -> Result<(), String> {
    let fixture = Fixture::dir("facade-member-root")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("pkg");
    std::fs::create_dir_all(member.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(member.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(member.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(member.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(member.join("tests/pricing.rs"), FIXTURE_WEAK_TEST)
        .map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "pkg"])?;
    git_commit(&outer, "member fixture source")?;
    let disclosure = format!("ripr: resolved workspace root to {} ", outer.display());

    let repair = run_ripr(&member, &["repair"])?;
    assert_exit(&repair, 0, "repair from a member directory");
    assert!(
        stderr_text(&repair).contains(&disclosure),
        "{}",
        stderr_text(&repair)
    );
    let ids = attempt_ids(&outer);
    assert_eq!(ids.len(), 1, "attempt store must live under the workspace");
    assert!(
        !member.join("target/ripr").exists(),
        "no member-local target/ripr"
    );

    for args in [&["status"][..], &["continue"][..]] {
        let output = run_ripr(&member, args)?;
        let all = format!("{}{}", stdout_text(&output), stderr_text(&output));
        assert!(all.contains(&disclosure), "{args:?}:\n{all}");
        assert!(
            all.contains(&ids[0]),
            "{args:?} must read the attempt `repair` wrote:\n{all}"
        );
    }

    let stub = run_ripr(&member, &["agent", "stub", "--at", "pkg/src/lib.rs:2"])?;
    assert_exit(&stub, 0, "agent stub resolves against the workspace");
    assert!(stderr_text(&stub).contains(&disclosure));

    let pinned = run_ripr(&member, &["pilot", "--root", ".", "--quiet"])?;
    assert!(!stderr_text(&pinned).contains("resolved workspace root"));
    assert!(
        member.join("target/ripr").exists() && !outer.join("target/ripr/pilot").exists(),
        "`--root .` pilot artifacts stay in the member"
    );

    let custom = outer.join("custom-out");
    let custom_arg = custom.to_string_lossy().into_owned();
    let typed_out = run_ripr(&member, &["pilot", "--out", &custom_arg, "--quiet"])?;
    assert!(stderr_text(&typed_out).contains(&disclosure));
    assert!(custom.exists(), "explicit --out stays as typed");
    assert!(
        !outer.join("target/ripr/pilot").exists(),
        "explicit --out must not also write the default packet directory"
    );
    Ok(())
}

/// #12417: `continue` with no attempt, run from a directory that no
/// workspace, package or Git top level encloses, must say so and stop at the
/// discovery gate — not answer "no current attempt to continue" about a tree
/// that is not a project. The repair selector it used to consult reads the
/// whole current directory, which on a large tree ran for minutes with no
/// output. Unix-only like the other implicit-root smoke tests (the temp
/// parent must hold no manifest or repo).
#[cfg(unix)]
#[test]
fn continue_outside_any_workspace_refuses_without_scanning() -> Result<(), String> {
    let outer = marker_free_dir("facade-unanchored")?;
    let _cleanup = Fixture {
        root: outer.clone(),
    };
    std::fs::write(outer.join("loose.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    let output = run_ripr(&outer, &["continue"])?;
    assert_exit(&output, 3, "continue outside any workspace");
    let all = stderr_text(&output);
    assert!(
        all.contains("no workspace, package or Git repository was found"),
        "must name the cause:\n{all}"
    );
    assert!(
        all.contains("refusal code=unanchored_root disposition=not_started"),
        "must carry the discovery gate code:\n{all}"
    );
    assert!(
        !all.contains("no current attempt to continue"),
        "a marker-less directory is a discovery refusal, not an attempt answer:\n{all}"
    );
    assert!(
        !all.contains("starts nothing right now"),
        "must not consult the repair selector:\n{all}"
    );
    assert!(
        stdout_text(&output).is_empty(),
        "typed refusal keeps stdout empty"
    );

    // A plain package manifest is a project even without a workspace marker:
    // it keeps the ordinary explanation.
    std::fs::write(outer.join("package.json"), "{\"name\":\"shop\"}").map_err(|e| e.to_string())?;
    let packaged = run_ripr(&outer, &["continue"])?;
    assert_exit(&packaged, 3, "continue in a plain package");
    let packaged_all = stderr_text(&packaged);
    assert!(
        !packaged_all.contains("no workspace, package or Git repository was found"),
        "a plain package must not be called unanchored:\n{}",
        packaged_all
    );
    assert!(
        packaged_all.contains("no current attempt to continue"),
        "a plain package keeps the ordinary attempt answer:\n{}",
        packaged_all
    );
    Ok(())
}

/// #12417: the shared discovery gate refuses `repair` and `status` too, with
/// the same typed code: a directory no project anchors has no repair start to
/// pick and no repair state to report. `status --root` pins the directory and
/// skips the gate. Unix-only like the other implicit-root smoke tests.
#[cfg(unix)]
#[test]
fn repair_and_status_outside_any_workspace_refuse_with_the_discovery_gate() -> Result<(), String> {
    let outer = marker_free_dir("facade-gate-repair-status")?;
    let _cleanup = Fixture {
        root: outer.clone(),
    };
    std::fs::write(outer.join("loose.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    for command in ["repair", "status"] {
        let output = run_ripr(&outer, &[command])?;
        assert_exit(&output, 3, &format!("{command} outside any workspace"));
        let all = stderr_text(&output);
        assert!(
            all.contains("no workspace, package or Git repository was found"),
            "{command} must name the cause:\n{all}"
        );
        assert!(
            all.contains("refusal code=unanchored_root disposition=not_started"),
            "{command} must carry the discovery gate code:\n{all}"
        );
        assert!(
            stdout_text(&output).is_empty(),
            "{command} typed refusal keeps stdout empty"
        );
    }
    // An explicit --root skips the gate: status answers about the named
    // directory instead of refusing it.
    let pinned = outer.to_string_lossy().into_owned();
    let explicit = run_ripr(&outer, &["status", "--root", &pinned])?;
    assert!(
        explicit.status.code() != Some(3),
        "an explicit --root must skip the gate, got exit {:?}: {}",
        explicit.status.code(),
        stderr_text(&explicit)
    );
    assert!(
        !stderr_text(&explicit).contains("no workspace, package or Git repository was found"),
        "an explicit --root must not be called unanchored:\n{}",
        stderr_text(&explicit)
    );
    Ok(())
}

/// #12417: `agent status` spells the same typed refusal as `ripr status`,
/// while `agent repair` keeps the root-resolution convention (exit 2, the
/// plain cause on stderr, no code line). Unix-only like the other
/// implicit-root smoke tests.
#[cfg(unix)]
#[test]
fn agent_status_and_repair_spell_the_discovery_gate_like_the_facade() -> Result<(), String> {
    let outer = marker_free_dir("facade-gate-agent")?;
    let _cleanup = Fixture {
        root: outer.clone(),
    };
    std::fs::write(outer.join("loose.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;

    let status = run_ripr(&outer, &["agent", "status"])?;
    assert_exit(&status, 3, "agent status outside any workspace");
    let status_all = stderr_text(&status);
    assert!(
        status_all.contains("no workspace, package or Git repository was found")
            && status_all.contains("refusal code=unanchored_root disposition=not_started"),
        "agent status must spell the typed refusal:\n{status_all}"
    );
    assert!(
        stdout_text(&status).is_empty(),
        "agent status typed refusal keeps stdout empty"
    );

    // A missing --seam-id is a usage refusal before any root resolution, so
    // the gate control names a subject: the gate fires before it is used.
    let repair = run_ripr(
        &outer,
        &["agent", "repair", "--seam-id", "probe:gate-control"],
    )?;
    assert_exit(&repair, 2, "agent repair outside any workspace");
    let repair_all = stderr_text(&repair);
    assert!(
        repair_all.contains("no workspace, package or Git repository was found"),
        "agent repair must name the cause:\n{repair_all}"
    );
    assert!(
        !repair_all.contains("refusal code="),
        "the agent repair root error keeps the prose-only convention:\n{repair_all}"
    );
    assert!(
        stdout_text(&repair).is_empty(),
        "agent repair refusal keeps stdout empty"
    );
    Ok(())
}

/// #8872: from a workspace member directory `diff` uses the resolved
/// workspace root (same stderr disclosure as `check`), and `--root .` keeps
/// the member. Unix-only like the other implicit-root smoke tests: the
/// disclosure compares canonicalized temp paths.
#[cfg(unix)]
#[test]
fn member_directory_diff_uses_the_resolved_workspace_root() -> Result<(), String> {
    let fixture = Fixture::dir("facade-member-diff-root")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("pkg");
    std::fs::create_dir_all(member.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(member.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(member.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(member.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(member.join("tests/pricing.rs"), FIXTURE_WEAK_TEST)
        .map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "pkg"])?;
    git_commit(&outer, "member fixture source")?;
    let disclosure = format!("ripr: resolved workspace root to {} ", outer.display());

    let implicit = run_ripr(&member, &["diff", "--base", "HEAD"])?;
    assert!(
        stderr_text(&implicit).contains(&disclosure),
        "{}",
        stderr_text(&implicit)
    );

    let pinned = run_ripr(&member, &["diff", "--root", ".", "--base", "HEAD"])?;
    assert!(
        !stderr_text(&pinned).contains("resolved workspace root"),
        "`--root .` must keep the member:\n{}",
        stderr_text(&pinned)
    );
    Ok(())
}

/// #8872: the remaining agent subcommands (`agent start/repair/card/status/
/// verify`), `rerun`, `diff` and `explain` resolve the implicit workspace root
/// from a member directory exactly as `check` and the #8767 commands do:
/// stderr disclosure, workspace-rooted artifacts, member-relative file
/// selectors bound to the invocation directory, and `--root .` as the opt-out.
#[cfg(unix)]
#[test]
fn member_directory_agent_rerun_diff_explain_use_the_resolved_workspace_root() -> Result<(), String>
{
    let fixture = Fixture::dir("facade-member-agent-root")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("pkg");
    std::fs::create_dir_all(member.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(member.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(member.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(member.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(member.join("tests/pricing.rs"), FIXTURE_WEAK_TEST)
        .map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "pkg"])?;
    git_commit(&outer, "member fixture source")?;
    let disclosure = format!("ripr: resolved workspace root to {} ", outer.display());

    // Seed one attempt from the member; it lands in the workspace store.
    let repair = run_ripr(&member, &["repair"])?;
    assert_exit(&repair, 0, "repair from a member directory");
    let ids = attempt_ids(&outer);
    assert_eq!(ids.len(), 1, "attempt store must live under the workspace");
    let seam_id = read_manifest(&outer, &ids[0])?["seam_id"]
        .as_str()
        .ok_or("attempt manifest has no seam_id")?
        .to_string();
    std::fs::write(member.join("snap.json"), "{}\n").map_err(|e| e.to_string())?;

    let commands: Vec<(&str, Vec<&str>)> = vec![
        ("agent start", vec!["agent", "start", "--seam-id", &seam_id]),
        ("agent card", vec!["agent", "card", "--seam-id", &seam_id]),
        ("agent status", vec!["agent", "status"]),
        (
            "agent repair",
            vec![
                "agent",
                "repair",
                "--phase",
                "before",
                "--seam-id",
                &seam_id,
            ],
        ),
        (
            "agent verify",
            vec![
                "agent",
                "verify",
                "--before",
                "snap.json",
                "--after",
                "snap.json",
                "--json",
            ],
        ),
        ("rerun", vec!["rerun", "--changed-test", "tests/pricing.rs"]),
        ("diff", vec!["diff", "--base", "HEAD", "--head", "HEAD"]),
        ("explain", vec!["explain", "src/lib.rs:2"]),
    ];
    for (label, args) in &commands {
        let output = run_ripr(&member, args)?;
        assert!(
            stderr_text(&output).contains(&disclosure),
            "{label} must disclose the resolved root:\nstdout:\n{}\nstderr:\n{}",
            stdout_text(&output),
            stderr_text(&output)
        );
        assert!(
            !member.join("target/ripr").exists(),
            "{label} must not create a member-local target/ripr"
        );
    }
    assert!(
        outer.join("target/ripr/workflow").exists(),
        "agent start artifacts belong under the workspace target/ripr"
    );

    // Positive bindings: member-relative selectors reach the member's files.
    let status = run_ripr(&member, &["agent", "status"])?;
    assert!(
        stdout_text(&status).contains(&ids[0]),
        "agent status must read the workspace attempt store:\n{}",
        stdout_text(&status)
    );
    let rerun = run_ripr(
        &member,
        &["rerun", "--changed-test", "tests/pricing.rs", "--json"],
    )?;
    assert!(
        stdout_text(&rerun).contains("pkg/tests/pricing.rs"),
        "rerun must bind the member-relative test file:\n{}\n{}",
        stdout_text(&rerun),
        stderr_text(&rerun)
    );
    let verify = run_ripr(
        &member,
        &[
            "agent",
            "verify",
            "--before",
            "snap.json",
            "--after",
            "snap.json",
            "--json",
        ],
    )?;
    assert!(
        stderr_text(&verify).contains("not a canonical repo-exposure artifact"),
        "an existing member-relative snapshot must bind and reach content validation:\n{}",
        stderr_text(&verify)
    );
    // RIPR-SPEC-0123: a changed test that resolves to nothing is a named
    // limitation (exit 0), never a binding refusal.
    let missing = run_ripr(&member, &["rerun", "--changed-test", "tests/nope.rs"])?;
    assert_exit(&missing, 0, "rerun of an unresolved changed test");
    assert!(
        stdout_text(&missing).contains("State: limited")
            && stdout_text(&missing).contains("changed_test_unresolved"),
        "{}",
        stdout_text(&missing)
    );

    // Negative control: a selector naming no file is refused, never suffix-matched.
    for args in [
        &["explain", "src/nope.rs:2"][..],
        &[
            "agent",
            "verify",
            "--before",
            "nope.json",
            "--after",
            "nope.json",
            "--json",
        ][..],
    ] {
        let output = run_ripr(&member, args)?;
        assert_ne!(output.status.code(), Some(0), "{args:?}");
        assert!(
            stderr_text(&output).contains("names no file under the invocation directory"),
            "{args:?}:\n{}",
            stderr_text(&output)
        );
    }

    // Negative control: `--root .` keeps the member directory for every command.
    for (label, args) in &commands {
        let mut pinned = args.clone();
        pinned.extend(["--root", "."]);
        let output = run_ripr(&member, &pinned)?;
        assert!(
            !stderr_text(&output).contains("resolved workspace root"),
            "{label} --root . must keep the member directory:\n{}",
            stderr_text(&output)
        );
    }
    assert!(
        member.join("target/ripr").exists(),
        "`--root .` runs write their artifacts under the member's target/ripr"
    );

    // Positive binding with a colliding sibling: both members carry a changed
    // `src/lib.rs`, so only the invocation-directory binding selects pkg's.
    let other = outer.join("other");
    std::fs::create_dir_all(other.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\", \"other\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        other.join("Cargo.toml"),
        "[package]\nname = \"other_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(other.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    weaken_boundary_predicate(&member)?;
    weaken_boundary_predicate(&other)?;
    let explain = run_ripr(&member, &["explain", "--worktree", "src/lib.rs:2"])?;
    assert_exit(&explain, 0, "explain of a member-relative selector");
    assert!(
        stdout_text(&explain).contains("pkg/src/lib.rs:2")
            && !stdout_text(&explain).contains("other/src/lib.rs"),
        "explain must bind to the invocation directory's file:\n{}",
        stdout_text(&explain)
    );
    Ok(())
}

/// #8872: a root-resolution failure of `diff --json` / `rerun --json` is a
/// post-argv failure, so it still writes the #7331 refusal envelope on stdout.
#[cfg(unix)]
#[test]
fn member_directory_root_resolution_failure_keeps_the_json_refusal_envelope() -> Result<(), String>
{
    let fixture = Fixture::dir("facade-root-envelope")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let project = outer.join("proj");
    std::fs::create_dir_all(&project).map_err(|e| e.to_string())?;
    std::fs::write(outer.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|e| e.to_string())?;
    init_repo(&project)?;
    let programs = outer.join("programs");
    std::fs::create_dir_all(&programs).map_err(|e| e.to_string())?;
    // A present, non-executable program is a launch failure, not missing Git.
    std::fs::write(programs.join("git"), "not executable\n").map_err(|e| e.to_string())?;
    let path = programs.to_str().ok_or("fixture PATH is not UTF-8")?;
    for args in [
        &["diff", "--json"][..],
        &["rerun", "--json", "--changed-test", "tests/x.rs"][..],
    ] {
        let output = run_ripr_env(&project, args, &[("PATH", path), ("RIPR_CACHE_DIR", "")])?;
        assert_exit(&output, 2, &format!("{args:?} root resolution failure"));
        let document: serde_json::Value = serde_json::from_str(&stdout_text(&output))
            .map_err(|e| format!("{args:?} stdout must be the refusal envelope: {e}"))?;
        assert!(
            document
                .to_string()
                .contains("cannot verify implicit Git root"),
            "{args:?}: {document}"
        );
    }
    Ok(())
}

fn tree_snapshot(dir: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push((
                    path.clone(),
                    std::fs::read(&path).map_err(|e| e.to_string())?,
                ));
            }
        }
    }
    files.sort();
    Ok(files)
}

/// #8767 review: a member-relative `src/lib.rs:2` typed in a member with no
/// gap must bind to that member's file, never to a sibling member's colliding
/// `src/lib.rs` that has the gap. `agent stub --write` and repair admission
/// both leave the sibling untouched; from the sibling the same selector works.
#[cfg(unix)]
#[test]
fn member_relative_selector_never_reaches_a_sibling_members_file() -> Result<(), String> {
    let fixture = Fixture::dir("facade-member-selector")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let quiet = outer.join("quiet");
    let gap = outer.join("gap");
    for member in [&quiet, &gap] {
        std::fs::create_dir_all(member.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(member.join("tests")).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"quiet\", \"gap\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(gap.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(gap.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(gap.join("src/only_in_gap.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(gap.join("tests/pricing.rs"), FIXTURE_WEAK_TEST).map_err(|e| e.to_string())?;
    std::fs::write(
        quiet.join("Cargo.toml"),
        "[package]\nname = \"quiet_member\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        quiet.join("src/lib.rs"),
        "pub const NAME: &str = \"quiet\";\n\n\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "quiet", "gap"])?;
    git_commit(&outer, "two member fixture")?;
    let before = tree_snapshot(&gap)?;

    let stub = run_ripr(
        &quiet,
        &["agent", "stub", "--at", "src/lib.rs:2", "--write"],
    )?;
    assert_ne!(stub.status.code(), Some(0), "{}", stderr_text(&stub));
    assert_eq!(
        tree_snapshot(&gap)?,
        before,
        "stub must not touch the sibling"
    );

    let repair = run_ripr(&quiet, &["repair", "src/lib.rs:2"])?;
    assert_ne!(repair.status.code(), Some(0), "{}", stderr_text(&repair));
    assert!(attempt_ids(&outer).is_empty(), "no attempt on the sibling");
    assert_eq!(tree_snapshot(&gap)?, before);

    // A file that exists only in the sibling must be refused, not suffix-matched.
    let stub = run_ripr(
        &quiet,
        &["agent", "stub", "--at", "src/only_in_gap.rs:2", "--write"],
    )?;
    assert_ne!(stub.status.code(), Some(0), "{}", stderr_text(&stub));
    assert!(
        stderr_text(&stub).contains("--root ."),
        "{}",
        stderr_text(&stub)
    );
    let repair = run_ripr(&quiet, &["repair", "src/only_in_gap.rs:2"])?;
    assert_ne!(repair.status.code(), Some(0), "{}", stderr_text(&repair));
    assert!(
        stderr_text(&repair).contains("--root ."),
        "{}",
        stderr_text(&repair)
    );
    assert!(attempt_ids(&outer).is_empty(), "no attempt on the sibling");
    assert_eq!(tree_snapshot(&gap)?, before);

    // Structured ids ending in digits are not file selectors: they must reach
    // the id resolvers, never the member-selector refusal.
    for id in [
        "repo-probe:src/lib.rs:predicate:12345678",
        "probe:src/lib.rs:predicate:12345678",
        "gap:rust:src/lib.rs:price:predicate:3",
    ] {
        let output = run_ripr(&quiet, &["repair", id])?;
        assert!(
            !stderr_text(&output).contains("names no file under the invocation directory"),
            "{id} must not be refused as a file selector:\n{}",
            stderr_text(&output)
        );
    }
    assert!(attempt_ids(&outer).is_empty());

    // Positive control: the same selector typed from the member that owns the gap.
    let owned = run_ripr(&gap, &["repair", "src/lib.rs:2"])?;
    assert_exit(&owned, 0, "repair from the member that owns the gap");
    assert_eq!(attempt_ids(&outer).len(), 1);
    Ok(())
}

fn run_ripr_env(
    current_dir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Result<Output, String> {
    let mut command = ripr_command(current_dir);
    command.args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    command
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

/// The worktree-built CLI binary, run from `current_dir`.
fn ripr_command(current_dir: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"));
    command.current_dir(current_dir);
    command
}

/// Weaken the boundary predicate (`>=` becomes `>`) as an uncommitted
/// worktree edit, so `ripr check --worktree` reports the seam's gap.
fn weaken_boundary_predicate(root: &Path) -> Result<(), String> {
    let lib = root.join("src/lib.rs");
    let source = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
    assert!(
        source.contains("amount >= discount_threshold"),
        "fixture predicate must be present before weakening:\n{source}"
    );
    std::fs::write(
        &lib,
        source.replace(
            "amount >= discount_threshold",
            "amount > discount_threshold",
        ),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// The seam identity a printed `ripr repair <identity>` drill-down line
/// names, when the bounded check output offers one.
fn printed_repair_identity(check_stdout: &str) -> Option<String> {
    check_stdout.lines().find_map(|line| {
        line.trim()
            .strip_prefix("ripr repair ")
            .and_then(|tail| tail.split_whitespace().next())
            .map(str::to_string)
    })
}

fn run_worktree_check(root: &Path, root_arg: &str) -> Result<Output, String> {
    run_ripr(
        root,
        &["check", "--root", root_arg, "--base", "HEAD", "--worktree"],
    )
}

/// The `finding_routes` array of a `check --format json` document.
fn finding_routes(json_text: &str) -> Result<Vec<serde_json::Value>, String> {
    let document: serde_json::Value =
        serde_json::from_str(json_text).map_err(|error| format!("check JSON: {error}"))?;
    document["finding_routes"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("check JSON must carry finding_routes:\n{json_text}"))
}

/// #11976 (real CLI): a committed, repair-eligible finding makes
/// `check --format json` emit a ready `repair` with a runnable command, and the
/// same command and stub the human screen prints for that finding.
#[test]
fn check_json_finding_routes_carry_the_ready_repair_and_stub_the_screen_prints()
-> Result<(), String> {
    let fixture = Fixture::boundary("facade-check-json-routes")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken the boundary predicate")?;
    let committed = ["check", "--root", root_arg.as_str(), "--base", "HEAD~1"];
    let human = stdout_text(&run_ripr(root, &committed)?);
    let identity = printed_repair_identity(&human)
        .ok_or_else(|| format!("premise: the screen must print a repair start:\n{human}"))?;
    let json = run_ripr(root, &[&committed[..], &["--format", "json"][..]].concat())?;
    let json_text = stdout_text(&json);
    let routes = finding_routes(&json_text)?;
    let repair = routes
        .iter()
        .find_map(|route| route.get("repair"))
        .ok_or_else(|| format!("a real JSON check must emit repair:\n{json_text}"))?;
    assert_eq!(repair["status"], "ready");
    assert_eq!(repair["seam_id"], identity);
    let command = repair["command"]
        .as_str()
        .ok_or_else(|| format!("ready repair must carry a command: {repair}"))?;
    assert!(
        human.lines().any(|line| line.trim() == command),
        "the JSON command must be the line the screen prints: {command}\n{human}"
    );
    // The stub route: wherever the screen prints a stub for a finding, the
    // JSON route for that finding names the identical command.
    let printed_stub = human
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("ripr agent stub "));
    let json_stub = routes
        .iter()
        .find_map(|route| route["stub_command"].as_str());
    assert_eq!(
        printed_stub, json_stub,
        "stub parity:\n{human}\n{json_text}"
    );
    // json-compact is the same document shape.
    let compact = run_ripr(
        root,
        &[&committed[..], &["--format", "json-compact"][..]].concat(),
    )?;
    let compact_routes = finding_routes(&stdout_text(&compact))?;
    assert_eq!(compact_routes, routes);
    Ok(())
}

/// #8166 Slice C (positive control): the bounded human check drill-down for
/// a repair-eligible top finding prints a `ripr repair` line naming the seam
/// identity the repair resolver accepts, and running that exact identity
/// starts the before phase for the same seam. The printed identity is never
/// the `probe:` finding ID the resolver refuses.
#[test]
fn check_drill_down_prints_repair_identity_that_starts_the_same_seam() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-check-drilldown-eligible")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    let check = run_worktree_check(root, &root_arg)?;
    let stdout = stdout_text(&check);
    assert!(
        stdout.contains("Next: drill into the top finding:"),
        "check must print the drill-down block:\n{stdout}\nstderr:\n{}",
        stderr_text(&check)
    );
    assert!(
        stdout.contains("ripr explain"),
        "check must keep the explain next step:\n{stdout}"
    );
    let identity = printed_repair_identity(&stdout).ok_or_else(|| {
        format!("eligible top finding must print a `ripr repair` next step:\n{stdout}")
    })?;
    assert!(
        !identity.starts_with("probe:"),
        "the repair line must not name the refused finding ID: {identity}"
    );
    assert!(
        !stdout.contains("ripr repair probe:"),
        "no repair line may name a `probe:` identity:\n{stdout}"
    );
    // The other formats carry no new repair next step: human-full keeps its
    // per-finding explain/context drill-in only, and JSON is unchanged.
    let full = run_ripr(
        root,
        &[
            "check",
            "--root",
            &root_arg,
            "--base",
            "HEAD",
            "--worktree",
            "--format",
            "human-full",
        ],
    )?;
    assert!(
        !stdout_text(&full).contains("ripr repair"),
        "human-full must not gain the bounded repair line:\n{}",
        stdout_text(&full)
    );
    let json = run_ripr(
        root,
        &[
            "check",
            "--root",
            &root_arg,
            "--base",
            "HEAD",
            "--worktree",
            "--format",
            "json",
        ],
    )?;
    // #11976: JSON gains only the additive `finding_routes` projection.
    // #13636: the weakened predicate is still uncommitted, so the start
    // would refuse; JSON reports the same seam as blocked on that file with
    // no runnable command, and the screen names the commit step first.
    let json_text = stdout_text(&json);
    let routes = finding_routes(&json_text)?;
    let repair = routes
        .iter()
        .find_map(|route| route.get("repair"))
        .ok_or_else(|| format!("JSON must carry the repair route:\n{json_text}"))?;
    assert_eq!(repair["status"], "blocked_uncommitted", "{json_text}");
    assert_eq!(repair["seam_id"], identity);
    assert_eq!(
        repair["uncommitted_files"],
        serde_json::json!(["src/lib.rs"]),
        "{json_text}"
    );
    assert!(
        repair.get("command").is_none(),
        "a blocked start must carry no runnable command:\n{json_text}"
    );
    assert!(
        stdout.contains("Commit your production change first"),
        "the screen must name the commit step before the repair start:\n{stdout}"
    );
    // Round-trip: the printed identity resolves through `ripr repair` to
    // the same seam and starts exactly one before-phase attempt for it.
    // The before phase pins the repository at HEAD, so the worktree edit
    // is committed first (the recovery `ripr repair` itself names for a
    // dirty production file); committing identical bytes keeps the seam
    // identity the check printed.
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken the boundary predicate")?;
    let repair = run_ripr(root, &["repair", &identity, "--root", &root_arg])?;
    assert_exit(&repair, 0, "repair with the check-printed identity");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], identity);
    Ok(())
}

/// #8166 Slice C (negative control): when the top finding's seam is no
/// longer repair-eligible (its boundary is already gripped, so it is not a
/// headline repair target), the drill-down prints no runnable `ripr repair`
/// line. #8729: the omission is not silent — one advisory line names the
/// ineligibility and the full-gate route.
#[test]
fn check_drill_down_omits_repair_when_top_seam_is_not_eligible() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-check-drilldown-ineligible")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{FIXTURE_WEAK_TEST}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|e| e.to_string())?;
    run_git(root, &["add", "tests/pricing.rs"])?;
    git_commit(root, "grip the boundary")?;
    // A semantics-preserving predicate edit keeps the seam gripped (the
    // Slice A ineligible state) while still producing its check finding:
    // parenthesizing the comparison changes the changed line, not the
    // behavior the boundary test discriminates.
    let lib = root.join("src/lib.rs");
    let source = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
    std::fs::write(
        &lib,
        source.replace(
            "amount >= discount_threshold",
            "(amount) >= discount_threshold",
        ),
    )
    .map_err(|e| e.to_string())?;
    let check = run_worktree_check(root, &root_arg)?;
    let stdout = stdout_text(&check);
    assert!(
        stdout.contains("Next: drill into the top finding:"),
        "the gripped finding must still drill down to explain/context:\n{stdout}"
    );
    assert!(
        printed_repair_identity(&stdout).is_none(),
        "an ineligible seam must print no runnable repair line:\n{stdout}"
    );
    assert!(
        stdout.contains("no repair start offered:"),
        "an ineligible seam must name the omission's state:\n{stdout}"
    );
    assert!(
        !stdout
            .lines()
            .any(|line| line.trim_start().starts_with("ripr repair ")),
        "no line may be a runnable repair start:\n{stdout}"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "check must never start a repair attempt"
    );
    Ok(())
}

/// #8166 Slice C (negative control): a truncated seam inventory cannot
/// establish eligibility, so the drill-down prints no `ripr repair` line
/// even though the seam itself is eligible in a complete inventory.
#[test]
fn check_drill_down_omits_repair_when_seam_inventory_is_truncated() -> Result<(), String> {
    let fixture = Fixture::two_seam("facade-check-drilldown-truncated")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    let check = run_ripr_env(
        root,
        &["check", "--root", &root_arg, "--base", "HEAD", "--worktree"],
        &[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")],
    )?;
    let stdout = stdout_text(&check);
    assert!(
        stdout.contains("Next: drill into the top finding:"),
        "check must print the drill-down block:\n{stdout}\nstderr:\n{}",
        stderr_text(&check)
    );
    assert!(
        printed_repair_identity(&stdout).is_none() && !stdout.contains("ripr repair"),
        "a truncated inventory must print no repair line:\n{stdout}"
    );
    Ok(())
}

/// #8689: a seam-shaped selector whose reverse lookup hits a
/// budget-truncated seam inventory must refuse as undecidable — naming the
/// truncation, the wider-budget recovery, and the listing route — instead
/// of rendering a clean "no finding matched" miss the lookup did not
/// establish.
#[test]
fn explain_names_truncation_when_seam_reverse_cannot_check() -> Result<(), String> {
    let fixture = Fixture::two_seam("facade-explain-truncated")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    let check = run_worktree_check(root, &root_arg)?;
    let seam_id = printed_repair_identity(&stdout_text(&check)).ok_or_else(|| {
        format!(
            "eligible top finding must print a repair line:\n{}",
            stdout_text(&check)
        )
    })?;
    let explained = run_ripr_env(
        root,
        &[
            "explain",
            "--root",
            &root_arg,
            "--base",
            "HEAD",
            "--worktree",
            &seam_id,
        ],
        &[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")],
    )?;
    assert_exit(&explained, 2, "explain under a truncated seam inventory");
    let stderr = stderr_text(&explained);
    assert!(
        stderr.contains("could not resolve") && stderr.contains("truncated"),
        "a truncated inventory must be named, not a clean miss:\n{stderr}"
    );
    assert!(
        stderr.contains("wider gap budget"),
        "the refusal must name the wider-budget recovery:\n{stderr}"
    );
    assert!(
        !stderr.contains("no finding matched"),
        "an undecided lookup must not render a clean miss:\n{stderr}"
    );
    Ok(())
}

/// #15269 / RIPR-SPEC-0370: use the real diff and replay its scoped navigation.
/// The loop-header range is modeled as a `return_value` probe; the return on
/// line six must never become a repair for the loop on line three.
#[test]
fn static_unknown_range_id_routes_to_inspection() -> Result<(), String> {
    let fixture = Fixture::empty("static-unknown-range")?;
    let root = &fixture.root;
    let lib = root.join("src/lib.rs");
    let base = "pub fn sum_to(n: u32) -> u32 {\n    let mut total = 0;\n    for i in 0..n {\n        total += i;\n    }\n    total\n}\n";
    std::fs::write(&lib, base).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "base with an exclusive range")?;
    std::fs::write(&lib, base.replace("0..n", "0..=n")).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "include the upper bound")?;
    let check = run_ripr(
        root,
        &["check", "--quiet", "--base", "HEAD~1", "--format", "agent"],
    )?;
    assert_exit(&check, 0, "check the committed range change");
    let report = stdout_text(&check);
    let header = report.lines().next().ok_or("missing check header")?;
    assert!(
        header.split_whitespace().any(|field| field == "gaps=1"),
        "{header}"
    );
    let row = report
        .lines()
        .find(|line| line.starts_with("no_static_path|src/lib.rs:3|"))
        .ok_or_else(|| format!("missing changed range row:\n{report}"))?;
    let (_, id) = row.rsplit_once("|id=").ok_or("missing range id")?;
    assert_eq!(id, "probe:src_lib.rs:return_value:6ce4b3e6");
    assert!(
        !report.contains("ripr repair ") && !report.contains("repairable=1"),
        "{report}"
    );
    let next = report
        .lines()
        .find_map(|line| line.strip_prefix("next="))
        .ok_or("missing inspection command")?;
    let words = printed_words::printed_words(next)?;
    let args: Vec<_> = words.iter().map(String::as_str).collect();
    assert!(
        args.starts_with(&["ripr", "explain"]) && args.last() == Some(&id),
        "{next}"
    );
    let explain = run_ripr(root, &args[1..])?;
    assert_exit(&explain, 0, "replay the exact command check printed");
    assert!(
        stdout_text(&explain)
            .lines()
            .any(|line| line.contains("|src/lib.rs:3|0..=n|") && line.ends_with(id)),
        "{}",
        stdout_text(&explain)
    );

    for args in [
        vec!["repair", id],
        vec!["agent", "repair", "--seam-id", id, "--phase", "before"],
    ] {
        let refused = run_ripr(root, &args)?;
        assert_exit(
            &refused,
            3,
            "unready return_value gap cannot start a repair",
        );
        let message = stderr_text(&refused);
        assert!(
            message.contains("not repair-eligible")
                || message.contains("not ready for an automatic repair"),
            "{message}"
        );
        assert!(
            !message.contains("stale"),
            "refusal must not call the current ID stale:\n{message}"
        );
    }
    // #17156: the canonical gap ID `ripr check` prints for the same finding
    // carries the return_value family too. Every surface names the terminal
    // state and a recovery route instead of calling the current ID stale.
    let json = run_ripr(
        root,
        &["check", "--quiet", "--base", "HEAD~1", "--format", "json"],
    )?;
    assert_exit(&json, 0, "check the committed range change as JSON");
    let json: serde_json::Value =
        serde_json::from_str(&stdout_text(&json)).map_err(|e| e.to_string())?;
    let gap = json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|finding| finding["id"] == id)
        .and_then(|finding| finding["canonical_gap_id"].as_str())
        .ok_or_else(|| format!("missing canonical gap ID: {json}"))?
        .to_string();
    assert!(
        gap.starts_with("gap:rust:src/lib.rs:sum_to:return_value:return_value:"),
        "{gap}"
    );
    for args in [
        vec!["repair", gap.as_str()],
        vec!["agent", "repair", "--seam-id", &gap, "--phase", "before"],
        vec!["agent", "card", "--seam-id", &gap, "--json"],
        vec!["agent", "packet", "--seam-id", &gap, "--json"],
    ] {
        let refused = run_ripr(root, &args)?;
        let message = stderr_text(&refused);
        assert!(
            !refused.status.success()
                && (message.contains("not repair-eligible")
                    || message.contains("not ready for an automatic repair"))
                && message.contains("ripr pilot")
                && !message.contains("stale"),
            "{args:?}: {message}"
        );
        // Structured JSON refusals route this gap to the stub, since the
        // crate has no tests layout and `ripr agent stub` adds the inline
        // module (#15279); the pilot listing stays an alternative.
        if args.contains(&"--json") {
            let document: serde_json::Value =
                serde_json::from_str(&stdout_text(&refused)).map_err(|e| e.to_string())?;
            let remedy = document["error"]["remedy"]
                .as_object()
                .or_else(|| document["run_limitations"][0]["remedy"].as_object())
                .ok_or_else(|| format!("{args:?}: missing remedy: {document}"))?;
            let command = remedy["command"]
                .as_str()
                .ok_or_else(|| format!("{args:?}: missing remedy command: {document}"))?;
            assert!(
                command.starts_with("ripr agent stub --root ")
                    && command.ends_with("--at src/lib.rs:3 --kind return_value"),
                "{args:?}: {document}"
            );
            assert!(
                remedy["alternatives"]
                    .as_array()
                    .is_some_and(|alternatives| {
                        alternatives.iter().any(|alternative| {
                            alternative
                                .as_str()
                                .is_some_and(|text| text.starts_with("ripr pilot --root "))
                        })
                    }),
                "{args:?}: {document}"
            );
        }
    }
    assert!(
        attempt_ids(root).is_empty(),
        "no attempt for the nearby return"
    );
    Ok(())
}

#[test]
fn startable_predicate_routes_to_the_printed_repair() -> Result<(), String> {
    let fixture = Fixture::boundary("startable-predicate")?;
    let root = &fixture.root;
    weaken_boundary_predicate(root)?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken the boundary predicate")?;
    let check = run_ripr(root, &["check", "--quiet", "--base", "HEAD~1"])?;
    assert_exit(&check, 0, "check the committed predicate");
    let report = stdout_text(&check);
    let start = report
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("ripr repair "))
        .ok_or_else(|| format!("missing predicate repair command:\n{report}"))?;
    let words = printed_words::printed_words(start)?;
    let args: Vec<_> = words.iter().skip(1).map(String::as_str).collect();
    let repair = run_ripr(root, &args)?;
    assert_exit(&repair, 0, "run the repair command check printed");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1);
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], FIXTURE_SEAM);
    Ok(())
}

/// #7882: display narration must never feed stable text back into identity.
/// #8166: the `Gap ID (for scripts):` line `ripr check` prints for a Rust finding is
/// the producer gap ID, not the seam-derived `gap:<hash>`. It must start the
/// same attempt as the seam ID, and only for the seam it names.
#[test]
fn repair_accepts_the_producer_gap_id_check_prints() -> Result<(), String> {
    let fixture = Fixture::two_seam("facade-producer-gap")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    // Wrong discriminator: names no gap, starts nothing.
    let wrong = run_ripr(
        root,
        &[
            "repair",
            "gap:rust:src/lib.rs:shipping_fee:predicate_boundary:predicate:items==other",
            "--root",
            &root_arg,
        ],
    )?;
    assert_exit(&wrong, 3, "repair with a producer gap naming no seam");
    assert_refusal_code(
        &wrong,
        "item_names_no_seam",
        "not_started",
        "item_names_no_seam",
    );
    assert!(
        attempt_ids(root).is_empty(),
        "an unmatched producer gap must create no attempt"
    );
    // The second function's producer gap selects the second seam, not the
    // first match.
    let repair = run_ripr(
        root,
        &[
            "repair",
            "gap:rust:src/lib.rs:shipping_fee:predicate_boundary:predicate:items==free_threshold",
            "--root",
            &root_arg,
        ],
    )?;
    assert_exit(&repair, 0, "repair with a producer gap ID");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], SECOND_SEAM);
    Ok(())
}

/// #8166: two seams that share file, owner, kind and expression make the
/// producer gap ID ambiguous. It must refuse with the bounded list and start
/// nothing, never pick the first match.
#[test]
fn repair_refuses_a_producer_gap_id_that_names_several_seams() -> Result<(), String> {
    let fixture = Fixture::dir("facade-producer-gap-ambiguous")?;
    let root = &fixture.root;
    populate_duplicate_expression_fixture(root)?;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(
        root,
        &[
            "repair",
            "gap:rust:src/lib.rs:tiered:predicate_boundary:predicate:amount==threshold",
            "--root",
            &root_arg,
        ],
    )?;
    assert_exit(&repair, 3, "repair with an ambiguous producer gap ID");
    assert_refusal_code(
        &repair,
        "item_names_several_seams",
        "needs_selection",
        "item_names_several_seams",
    );
    let stderr = String::from_utf8_lossy(&repair.stderr);
    assert!(
        stderr.contains("names 2 gaps; select one explicitly"),
        "expected the ambiguous refusal, got: {stderr}"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "an ambiguous producer gap must create no attempt"
    );
    Ok(())
}

/// #8688: the seam-derived hash-form canonical gap ID (`gap:<16hex>`) that
/// `ripr rerun --json` carries must resolve in `ripr explain` and
/// `ripr context` to the same finding `ripr check` prints, exactly like the
/// producer form, so one gap identity works across check → explain →
/// context → repair.
#[test]
fn explain_and_context_accept_the_hash_form_gap_id_rerun_emits() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-gap-hash-rerun")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    let rerun = run_ripr(
        root,
        &[
            "rerun",
            "--root",
            &root_arg,
            "--changed-test",
            "tests/pricing.rs",
            "--json",
        ],
    )?;
    assert_exit(&rerun, 0, "changed-test rerun for the hash-form gap id");
    let rerun_json: serde_json::Value =
        serde_json::from_slice(&rerun.stdout).map_err(|err| format!("parse rerun JSON: {err}"))?;
    let gap_hash = rerun_json["seams"]
        .as_array()
        .and_then(|seams| {
            seams
                .iter()
                .find_map(|seam| seam["canonical_gap_id"].as_str().map(str::to_string))
        })
        .ok_or_else(|| "rerun seam rows must carry canonical_gap_id".to_string())?;
    assert!(
        gap_hash.starts_with("gap:"),
        "rerun emits the hash form the explain/context surfaces must accept: {gap_hash}"
    );
    // The producer's `probe:` ID names the finding both drill-ins must hit.
    let check = run_worktree_check(root, &root_arg)?;
    let probe_id = printed_probe_identity(&stdout_text(&check))
        .ok_or_else(|| "check must print a probe finding ID".to_string())?;
    let explained = run_ripr(
        root,
        &[
            "explain",
            "--root",
            &root_arg,
            "--base",
            "HEAD",
            "--worktree",
            &gap_hash,
        ],
    )?;
    assert_exit(&explained, 0, "explain with the hash-form gap ID");
    assert!(
        stdout_text(&explained).contains(&probe_id),
        "explain by hash-form gap ID must render the same finding check printed:\n{}",
        stdout_text(&explained)
    );
    let context = run_ripr(
        root,
        &[
            "context",
            "--root",
            &root_arg,
            "--base",
            "HEAD",
            "--worktree",
            "--at",
            &gap_hash,
        ],
    )?;
    assert_exit(&context, 0, "context with the hash-form gap ID");
    let packet: serde_json::Value = serde_json::from_slice(&context.stdout)
        .map_err(|err| format!("parse context packet: {err}"))?;
    assert_eq!(
        packet["probe"]["id"].as_str(),
        Some(probe_id.as_str()),
        "context by hash-form gap ID must select the same finding"
    );
    Ok(())
}

/// The `probe:` finding ID a printed check drill-down line names, when the
/// bounded check output offers one.
fn printed_probe_identity(check_stdout: &str) -> Option<String> {
    check_stdout.split_whitespace().find_map(|word| {
        word.starts_with("probe:")
            .then(|| word.trim_matches(|c| c == '"' || c == '\'').to_string())
    })
}

/// #8166 residual (F1/F2): the three IDs one check screen prints for one
/// finding must each work in the surface that names them — the `probe:`
/// finding ID in `ripr repair` and `ripr agent repair`, and the seam ID in
/// `ripr explain`. Stale cross-namespace IDs refuse with no attempt, and a
/// truly unknown agent `--seam-id` keeps its wrong-namespace hint.
#[test]
fn cross_namespace_ids_round_trip_between_check_explain_and_repair() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-cross-namespace")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    let check = run_worktree_check(root, &root_arg)?;
    let stdout = stdout_text(&check);
    let seam_id = printed_repair_identity(&stdout)
        .ok_or_else(|| format!("eligible top finding must print a repair line:\n{stdout}"))?;
    let probe_id = printed_probe_identity(&stdout)
        .ok_or_else(|| format!("check must print a probe finding ID:\n{stdout}"))?;

    // Reverse direction: the seam ID explains the same finding.
    let explained = run_ripr(
        root,
        &[
            "explain",
            "--root",
            &root_arg,
            "--base",
            "HEAD",
            "--worktree",
            &seam_id,
        ],
    )?;
    assert_exit(&explained, 0, "explain with the seam ID check printed");
    assert!(
        stdout_text(&explained).contains(&probe_id),
        "explain by seam ID must render the same finding:\n{}",
        stdout_text(&explained)
    );

    // Stale probe ID: no seam carries its fingerprint, so both repair
    // surfaces refuse and start nothing.
    let stale = "probe:src_lib.rs:predicate:00000000";
    let repair_stale = run_ripr(root, &["repair", stale, "--root", &root_arg])?;
    assert_exit(&repair_stale, 3, "repair with a stale probe ID");
    let stale_stderr = stderr_text(&repair_stale);
    assert!(
        stale_stderr.contains("names no gap") && stale_stderr.contains("stale"),
        "stale probe refusal must name the stale mapping:\n{stale_stderr}"
    );
    assert!(
        !stale_stderr.contains("not a repair subject"),
        "stale probe refusal must not use the legacy blanket rejection:\n{stale_stderr}"
    );
    let agent_stale = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            stale,
            "--phase",
            "before",
        ],
    )?;
    // docs/EXIT_CODES.md: an unknown `--seam-id` is one typed refusal with
    // one exit, `3`, as `ripr repair` gives above (#15311).
    assert_exit(&agent_stale, 3, "agent repair with a stale probe ID");
    let agent_stale_stderr = stderr_text(&agent_stale);
    assert!(
        agent_stale_stderr.contains("agent repair --seam-id")
            && agent_stale_stderr.contains("stale"),
        "stale probe refusal must name this command and the stale mapping:\n{agent_stale_stderr}"
    );
    assert!(
        !agent_stale_stderr.contains("agent packet seam_id"),
        "the translating surface must not name the packet surface the user did not run:\n{agent_stale_stderr}"
    );
    assert!(
        !agent_stale_stderr.contains("resolves it to its repair seam"),
        "the translating surface must not promise the resolution that just failed:\n{agent_stale_stderr}"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "stale cross-namespace IDs must create no attempt"
    );

    // Forward direction: commit the weakened predicate (the before phase
    // pins HEAD), then the probe ID starts the same seam check printed.
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken the boundary predicate")?;
    let repair = run_ripr(root, &["repair", &probe_id, "--root", &root_arg])?;
    assert_exit(&repair, 0, "repair with the probe ID check printed");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], seam_id);
    Ok(())
}

fn run_agent_card_or_packet(
    root: &Path,
    surface: &str,
    id: &str,
    json: bool,
) -> Result<Output, String> {
    let root_arg = root.to_string_lossy().into_owned();
    let mut args = vec!["agent", surface, "--root", &root_arg, "--seam-id", id];
    if json || surface == "packet" {
        args.push("--json");
    }
    run_ripr(root, &args)
}

/// #12420: any id `ripr check` or `ripr pilot` prints works in `agent card`
/// and `agent packet`. A real `probe:` finding id, a real hash-form `gap:` id
/// and a `file:line` each produce exactly the bytes the exact seam id does;
/// the exact seam id keeps working; a stale id refuses as a typed
/// `seam_not_found` in the surface's own terms and an unknown exact-shaped id
/// keeps today's wording.
#[test]
fn agent_card_and_packet_accept_any_id_check_prints() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-any-id-card-packet")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    let check = run_worktree_check(root, &root_arg)?;
    let stdout = stdout_text(&check);
    let seam_id = printed_repair_identity(&stdout)
        .ok_or_else(|| format!("check must print a repair line:\n{stdout}"))?;
    let probe_id = printed_probe_identity(&stdout)
        .ok_or_else(|| format!("check must print a probe finding ID:\n{stdout}"))?;
    let rerun = run_ripr(
        root,
        &[
            "rerun",
            "--root",
            &root_arg,
            "--changed-test",
            "tests/pricing.rs",
            "--json",
        ],
    )?;
    let rerun_json: serde_json::Value =
        serde_json::from_slice(&rerun.stdout).map_err(|err| format!("parse rerun JSON: {err}"))?;
    let gap_id = rerun_json["seams"]
        .as_array()
        .and_then(|seams| {
            seams
                .iter()
                .find_map(|seam| seam["canonical_gap_id"].as_str().map(str::to_string))
        })
        .ok_or_else(|| "rerun must carry a canonical_gap_id".to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken the boundary predicate")?;

    for surface in ["card", "packet"] {
        let exact = run_agent_card_or_packet(root, surface, &seam_id, true)?;
        assert_exit(&exact, 0, "exact seam id keeps working");
        for (label, id) in [
            ("probe finding id", probe_id.as_str()),
            ("gap id", gap_id.as_str()),
            ("file:line", "src/lib.rs:2"),
        ] {
            let translated = run_agent_card_or_packet(root, surface, id, true)?;
            assert_exit(&translated, 0, &format!("agent {surface} with a {label}"));
            assert_eq!(
                stdout_text(&translated),
                stdout_text(&exact),
                "agent {surface} with a {label} must print the exact-id bytes"
            );
        }
        // Stale: a finding id no current seam carries.
        let stale =
            run_agent_card_or_packet(root, surface, "probe:src_lib.rs:predicate:00000000", true)?;
        assert_exit(&stale, 3, &format!("agent {surface} with a stale id"));
        let stale_stderr = stderr_text(&stale);
        assert!(
            stale_stderr.contains(&format!("agent {surface} --seam-id"))
                && stale_stderr.contains("stale"),
            "stale refusal must name this command and the stale id:\n{stale_stderr}"
        );
        assert!(
            !stale_stderr.contains("agent repair"),
            "stale refusal must not name a command the user did not run:\n{stale_stderr}"
        );
        // Unknown exact-shaped id: today's flow, today's wording.
        let unknown = run_agent_card_or_packet(root, surface, "0000000000000000", true)?;
        assert_exit(&unknown, 3, &format!("agent {surface} with an unknown id"));
        assert!(
            stderr_text(&unknown).contains(&format!(
                "agent {surface} seam_id 0000000000000000 was not found"
            )),
            "{}",
            stderr_text(&unknown)
        );
    }
    let stale_card =
        run_agent_card_or_packet(root, "card", "probe:src_lib.rs:predicate:00000000", true)?;
    // A colon alone does not make an id a location: it goes to normal seam
    // lookup and gets the exact-id not-found wording, not a stale-id refusal.
    for surface in ["card", "packet"] {
        for odd in ["seam:sample", "src/lib.rs:", "src/lib.rs:0", "src/lib.rs:x"] {
            let output = run_agent_card_or_packet(root, surface, odd, true)?;
            assert_exit(&output, 3, &format!("agent {surface} with {odd}"));
            let stderr = stderr_text(&output);
            assert!(
                stderr.contains(&format!("agent {surface} seam_id {odd} was not found"))
                    && !stderr.contains("stale")
                    && !stderr.contains("names no current seam"),
                "{odd} must take the normal lookup path:\n{stderr}"
            );
        }
    }
    let envelope: serde_json::Value = serde_json::from_slice(&stale_card.stdout)
        .map_err(|err| format!("stale card must print the typed envelope: {err}"))?;
    assert_eq!(envelope["error"]["kind"], "seam_not_found");
    assert_eq!(
        envelope["error"]["seam_id"],
        "probe:src_lib.rs:predicate:00000000"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "card and packet never start an attempt"
    );
    Ok(())
}

/// #12420: an id naming several gaps is refused by `agent card` and
/// `agent packet` exactly as `ripr repair` refuses it: no pick, a bounded
/// list, and the equivalent retry for the surface that was run.
#[test]
fn agent_card_and_packet_refuse_an_ambiguous_gap_id() -> Result<(), String> {
    let fixture = Fixture::dir("facade-any-id-ambiguous")?;
    let root = &fixture.root;
    populate_duplicate_expression_fixture(root)?;
    let gap = "gap:rust:src/lib.rs:tiered:predicate_boundary:predicate:amount==threshold";
    for surface in ["card", "packet"] {
        let output = run_agent_card_or_packet(root, surface, gap, false)?;
        assert_exit(
            &output,
            3,
            &format!("agent {surface} with an ambiguous gap id"),
        );
        let stderr = stderr_text(&output);
        assert!(
            stderr.contains("names 2 gaps; select one explicitly")
                && stderr.contains(&format!("Retry: `ripr agent {surface} --seam-id <seam-id>")),
            "ambiguous refusal must list the gaps and name this command's retry:\n{stderr}"
        );
        // The printed retry must itself parse and run: paste it with a listed
        // seam id in place of the placeholder.
        let retry = stderr
            .split("Retry: `")
            .nth(1)
            .and_then(|rest| rest.split('`').next())
            .ok_or_else(|| format!("no retry command in:\n{stderr}"))?;
        let listed = stderr
            .split("select one explicitly: ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .ok_or_else(|| format!("no listed seam in:\n{stderr}"))?;
        let words: Vec<String> = retry
            .replace("<seam-id>", listed)
            .split_whitespace()
            .map(str::to_string)
            .collect();
        assert_eq!(words.first().map(String::as_str), Some("ripr"), "{retry}");
        let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
        let pasted = run_ripr(root, &args)?;
        assert_exit(
            &pasted,
            0,
            &format!("pasted agent {surface} retry `{retry}`"),
        );
    }
    Ok(())
}

/// #12420 review: a translated id is as strict as `agent repair`. A changed
/// guard covered only by a `#[should_panic]` test is a policy-admitted seam
/// that is not repair-eligible (a named limitation): the exact seam id is
/// still served, while the `file:line` that resolves to it is refused in the
/// command's own terms with the limitation, not served.
#[test]
fn agent_card_and_packet_refuse_an_ineligible_location_but_serve_the_exact_seam()
-> Result<(), String> {
    let fixture = Fixture::dir("facade-any-id-ineligible")?;
    let root = &fixture.root;
    populate_should_panic_fixture(root, "")?;
    let should_panic_seam = "498b9581c66564c1";
    for surface in ["card", "packet"] {
        let exact = run_agent_card_or_packet(root, surface, should_panic_seam, true)?;
        assert_exit(
            &exact,
            0,
            &format!("agent {surface} serves the exact seam id"),
        );
        let refused = run_agent_card_or_packet(root, surface, "src/lib.rs:2", true)?;
        assert_exit(
            &refused,
            3,
            &format!("agent {surface} with an ineligible file:line"),
        );
        let stderr = stderr_text(&refused);
        assert!(
            stderr.contains(&format!("agent {surface}: repair ID `src/lib.rs:2`"))
                && stderr.contains("should_panic")
                && !stderr.contains("agent repair")
                && !stderr.contains("no repair attempt was started"),
            "ineligible refusal must name this command and the reason:\n{stderr}"
        );
    }
    assert!(attempt_ids(root).is_empty());
    Ok(())
}

/// #12420 review: a failure of the resolver itself (here a broken
/// `ripr.toml`) says nothing about the id, so a translated id fails exactly
/// as the exact seam id does, not as a stale or unknown id.
#[test]
fn agent_card_and_packet_keep_operational_failures_operational() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-any-id-broken-config")?;
    let root = &fixture.root;
    std::fs::write(root.join("ripr.toml"), "this is = not [valid toml\n")
        .map_err(|e| e.to_string())?;
    for surface in ["card", "packet"] {
        let exact = run_agent_card_or_packet(root, surface, FIXTURE_SEAM, true)?;
        let exact_code = exact.status.code();
        assert_ne!(exact_code, Some(0), "a broken config must not succeed");
        for id in [FIXTURE_GAP, "src/lib.rs:2"] {
            let translated = run_agent_card_or_packet(root, surface, id, true)?;
            assert_eq!(
                translated.status.code(),
                exact_code,
                "agent {surface} with {id} must fail like the exact seam id:\n{}",
                stderr_text(&translated)
            );
            let stderr = stderr_text(&translated);
            assert!(
                stderr.contains("ripr.toml")
                    && !stderr.contains("was not found")
                    && !stderr.contains("stale"),
                "a broken config must be reported as a config failure ({id}):\n{stderr}"
            );
        }
    }
    Ok(())
}

/// #12420 review: the repair resolver may widen a default-cut seam cap that
/// the packet's own inventory does not, so a capped inventory must say it was
/// cut instead of sending the reader to a listing that cannot show the seam.
#[test]
fn agent_packet_names_a_truncated_inventory_instead_of_not_found() -> Result<(), String> {
    let fixture = Fixture::dir("facade-packet-truncated")?;
    let root = &fixture.root;
    populate_two_seam_fixture(root)?;
    let root_arg = root.to_string_lossy().into_owned();
    let output = run_ripr_env(
        root,
        &[
            "agent",
            "packet",
            "--root",
            &root_arg,
            "--seam-id",
            "0000000000000000",
            "--json",
        ],
        &[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")],
    )?;
    assert_exit(&output, 3, "packet with an unknown id under a seam cap");
    let stderr = stderr_text(&output);
    assert!(
        stderr.contains("was not found in the truncated seam inventory")
            && stderr.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT"),
        "a capped inventory must be named with its remedy:\n{stderr}"
    );
    Ok(())
}

/// #8166 review: an invented probe ordinal (`.999` on the valid fingerprint
/// of the sole seam) and a `.2` whose second occurrence is not among the
/// remaining seams are both stale: they refuse with no attempt instead of
/// resolving to the sole remaining seam.
#[test]
fn repair_refuses_unassignable_probe_ordinals() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-probe-ordinal")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    let check = run_worktree_check(root, &root_arg)?;
    let probe_id = printed_probe_identity(&stdout_text(&check)).ok_or_else(|| {
        format!(
            "check must print a probe finding ID:\n{}",
            stdout_text(&check)
        )
    })?;
    for forged in [format!("{probe_id}.999"), format!("{probe_id}.2")] {
        let repair = run_ripr(root, &["repair", &forged, "--root", &root_arg])?;
        assert_exit(&repair, 3, "repair with an unassignable probe ordinal");
        let stderr = stderr_text(&repair);
        assert!(
            stderr.contains("names no gap") && stderr.contains("stale"),
            "an unassignable ordinal must refuse as stale ({forged}):\n{stderr}"
        );
    }
    assert!(
        attempt_ids(root).is_empty(),
        "unassignable probe ordinals must create no attempt"
    );
    Ok(())
}

/// #8166 round 3: a diff `probe:` `.2` with two changed duplicates is
/// NOT rank-bound to the second seam. The diff producer ranked only the
/// changed-line probes, so from the full inventory the ordinal cannot be
/// distinguished from an unchanged-between case: it refuses as ambiguous
/// (bounded seam list, no attempt). Seam IDs are learned through the
/// public `file:line` surface on separate committed fixtures.
#[test]
fn repair_with_second_occurrence_probe_id_refuses_as_ambiguous() -> Result<(), String> {
    let seam_at_line = |label: &str, location: &str| -> Result<String, String> {
        let fixture = Fixture::dir(label)?;
        let root = &fixture.root;
        populate_duplicate_expression_fixture(root)?;
        let lib = root.join("src/lib.rs");
        let source = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
        std::fs::write(
            &lib,
            source.replace("amount >= threshold", "amount > threshold"),
        )
        .map_err(|e| e.to_string())?;
        run_git(root, &["add", "src/lib.rs"])?;
        git_commit(root, "weaken both duplicate predicates")?;
        let root_arg = root.to_string_lossy().into_owned();
        let repair = run_ripr(root, &["repair", location, "--root", &root_arg])?;
        assert_exit(&repair, 0, "repair learning a duplicate seam by file:line");
        let ids = attempt_ids(root);
        assert_eq!(ids.len(), 1, "exactly one learning attempt must be created");
        read_manifest(root, &ids[0])?["seam_id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "learning attempt must name its seam".to_string())
    };
    let first_seam = seam_at_line("facade-probe-ordinal-first", "src/lib.rs:2")?;
    let second_seam = seam_at_line("facade-probe-ordinal-second", "src/lib.rs:7")?;
    assert_ne!(first_seam, second_seam);

    let fixture = Fixture::dir("facade-probe-ordinal-second-target")?;
    let root = &fixture.root;
    populate_duplicate_expression_fixture(root)?;
    let lib = root.join("src/lib.rs");
    let source = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
    std::fs::write(
        &lib,
        source.replace("amount >= threshold", "amount > threshold"),
    )
    .map_err(|e| e.to_string())?;
    let root_arg = root.to_string_lossy().into_owned();
    let check = run_worktree_check(root, &root_arg)?;
    let probe_id = printed_probe_identity(&stdout_text(&check))
        .ok_or_else(|| format!("check must print a probe ID:\n{}", stdout_text(&check)))?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken both duplicate predicates")?;
    for forged in [format!("{probe_id}.999"), format!("{probe_id}.2")] {
        let repair = run_ripr(root, &["repair", &forged, "--root", &root_arg])?;
        assert_exit(&repair, 3, "repair with a diff probe ordinal");
        let stderr = stderr_text(&repair);
        assert!(
            stderr.contains("names 2 gaps; select one explicitly")
                && stderr.contains(&first_seam)
                && stderr.contains(&second_seam),
            "a diff probe ordinal must refuse as ambiguous listing both seams ({forged}):\n{stderr}"
        );
    }
    assert!(
        attempt_ids(root).is_empty(),
        "a diff probe ordinal must create no attempt"
    );
    Ok(())
}

/// #8166 round 3 (reviewer case): three identical predicates where the
/// diff touches only occurrences 1 and 3, so the second changed probe is
/// `.2`. Inventory rank 2 is the unchanged middle seam; `.2` must not
/// bind it. It refuses as ambiguous listing the real (changed) seams
/// 1 and 3, excludes the middle seam, and creates no attempt.
#[test]
fn repair_with_diff_probe_ordinal_does_not_bind_unchanged_middle_seam() -> Result<(), String> {
    let seam_at_line = |label: &str, location: &str| -> Result<String, String> {
        let fixture = Fixture::dir(label)?;
        let root = &fixture.root;
        populate_triple_expression_fixture(root)?;
        std::fs::write(root.join("src/lib.rs"), TRIPLE_LIB_WEAKENED_1_AND_3)
            .map_err(|e| e.to_string())?;
        run_git(root, &["add", "src/lib.rs"])?;
        git_commit(root, "weaken occurrences 1 and 3")?;
        let root_arg = root.to_string_lossy().into_owned();
        let repair = run_ripr(root, &["repair", location, "--root", &root_arg])?;
        assert_exit(&repair, 0, "repair learning a triple seam by file:line");
        let ids = attempt_ids(root);
        assert_eq!(ids.len(), 1, "exactly one learning attempt must be created");
        read_manifest(root, &ids[0])?["seam_id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "learning attempt must name its seam".to_string())
    };
    let first_seam = seam_at_line("facade-triple-first", "src/lib.rs:2")?;
    let middle_seam = seam_at_line("facade-triple-middle", "src/lib.rs:7")?;
    let third_seam = seam_at_line("facade-triple-third", "src/lib.rs:12")?;
    assert_ne!(first_seam, middle_seam);
    assert_ne!(middle_seam, third_seam);

    let fixture = Fixture::dir("facade-triple-diff-ordinal")?;
    let root = &fixture.root;
    populate_triple_expression_fixture(root)?;
    // Diff touches only occurrences 1 and 3.
    std::fs::write(root.join("src/lib.rs"), TRIPLE_LIB_WEAKENED_1_AND_3)
        .map_err(|e| e.to_string())?;
    let root_arg = root.to_string_lossy().into_owned();
    let check = run_worktree_check(root, &root_arg)?;
    let probe_id = printed_probe_identity(&stdout_text(&check))
        .ok_or_else(|| format!("check must print a probe ID:\n{}", stdout_text(&check)))?;
    assert!(
        !probe_id.contains(".2"),
        "the printed top probe ID must be the bare base ID: {probe_id}"
    );
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken occurrences 1 and 3")?;
    let second_id = format!("{probe_id}.2");
    let repair = run_ripr(root, &["repair", &second_id, "--root", &root_arg])?;
    assert_exit(
        &repair,
        3,
        "repair with diff probe .2 over occurrences 1 and 3",
    );
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains("names 2 gaps; select one explicitly"),
        "diff .2 must refuse as ambiguous, not bind the middle seam:\n{stderr}"
    );
    assert!(
        stderr.contains(&first_seam) && stderr.contains(&third_seam),
        "ambiguous refusal must list the real changed seams 1 and 3:\n{stderr}"
    );
    assert!(
        !stderr.contains(&middle_seam),
        "ambiguous refusal must not list/bind the unchanged middle seam:\n{stderr}"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "diff .2 must not start an attempt (in particular not on the middle seam)"
    );
    Ok(())
}

/// #8166 residual (F1): `ripr agent repair --seam-id` accepts the `probe:`
/// finding ID when it uniquely maps to an eligible seam.
#[test]
fn agent_repair_accepts_the_probe_id_check_prints() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-agent-probe")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    weaken_boundary_predicate(root)?;
    let check = run_worktree_check(root, &root_arg)?;
    let stdout = stdout_text(&check);
    let seam_id = printed_repair_identity(&stdout)
        .ok_or_else(|| format!("eligible top finding must print a repair line:\n{stdout}"))?;
    let probe_id = printed_probe_identity(&stdout)
        .ok_or_else(|| format!("check must print a probe finding ID:\n{stdout}"))?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken the boundary predicate")?;
    let repair = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            &probe_id,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&repair, 0, "agent repair with the probe ID check printed");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], seam_id);
    Ok(())
}

/// #8166 residual (F2): a `file:line` location naming exactly one seam is a
/// repair subject; one naming no seam refuses with no attempt.
#[test]
fn repair_accepts_a_unique_file_line_location() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-repair-file-line")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let stale = run_ripr(root, &["repair", "src/lib.rs:99", "--root", &root_arg])?;
    assert_exit(&stale, 3, "repair with a file:line naming no seam");
    assert!(
        stderr_text(&stale).contains("names no gap"),
        "stale location refusal must name the miss:\n{}",
        stderr_text(&stale)
    );
    assert!(
        attempt_ids(root).is_empty(),
        "a stale location starts nothing"
    );
    let repair = run_ripr(root, &["repair", "src/lib.rs:2", "--root", &root_arg])?;
    assert_exit(&repair, 0, "repair with a unique file:line location");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], FIXTURE_SEAM);
    Ok(())
}

/// #8166 residual: two seams sharing file, owner, kind and expression share
/// one re-minted probe ID; it must refuse with the bounded candidate list
/// and start nothing, never pick the first seam. (The same
/// several-matches branch refuses an ambiguous `file:line` location.)
#[test]
fn repair_refuses_an_ambiguous_probe_id() -> Result<(), String> {
    let fixture = Fixture::dir("facade-repair-probe-ambiguous")?;
    let root = &fixture.root;
    populate_duplicate_expression_fixture(root)?;
    // Weaken both duplicate predicates identically, so check mints one probe
    // ID that both seams still re-mint.
    let lib = root.join("src/lib.rs");
    let source = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
    std::fs::write(
        &lib,
        source.replace("amount >= threshold", "amount > threshold"),
    )
    .map_err(|e| e.to_string())?;
    let root_arg = root.to_string_lossy().into_owned();
    let check = run_worktree_check(root, &root_arg)?;
    let probe_id = printed_probe_identity(&stdout_text(&check))
        .ok_or_else(|| format!("check must print a probe ID:\n{}", stdout_text(&check)))?;
    let repair = run_ripr(root, &["repair", &probe_id, "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with an ambiguous probe ID");
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains("names 2 gaps; select one explicitly"),
        "ambiguous probe ID must refuse with the candidate list:\n{stderr}"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "an ambiguous probe ID must create no attempt"
    );
    Ok(())
}

const TWIN_ARMS_LIB: &str = "pub fn later(minor: Option<u32>, patch: Option<u32>) -> bool {\n    match minor {\n        None => return false,\n        Some(m) if m > 1 => return true,\n        Some(_) => {}\n    }\n    match patch {\n        None => return false,\n        Some(p) => p > 0,\n    }\n}\n";

/// The `match_arm` probe id `ripr check --worktree --json` reports.
fn match_arm_probe_id(root: &Path, root_arg: &str) -> Result<String, String> {
    let check = run_ripr(root, &["check", "--root", root_arg, "--worktree", "--json"])?;
    let json: serde_json::Value =
        serde_json::from_str(&stdout_text(&check)).map_err(|e| e.to_string())?;
    json["findings"]
        .as_array()
        .and_then(|findings| {
            findings
                .iter()
                .filter_map(|finding| finding["id"].as_str())
                .find(|id| id.starts_with("probe:src_lib.rs:match_arm:"))
        })
        .map(str::to_string)
        .ok_or_else(|| format!("check must report a match_arm probe:\n{json}"))
}

/// #18062: two `None => return false,` arms in one function re-mint one
/// `match_arm` probe id. When only the first arm changed, the id names the
/// arm on the change instead of refusing as ambiguous; when both changed,
/// the refusal stays and each candidate carries its line.
#[test]
fn a_probe_id_shared_by_identical_arms_names_the_changed_arm() -> Result<(), String> {
    let fixture = Fixture::dir("facade-probe-twin-arms")?;
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), TWIN_ARMS_LIB).map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src"])?;
    git_commit(root, "twin arms")?;
    let root_arg = root.to_string_lossy().into_owned();
    let lib = root.join("src/lib.rs");

    // Control: both arms changed, so the shared id stays ambiguous, and the
    // two candidates read differently through their lines.
    std::fs::write(
        &lib,
        TWIN_ARMS_LIB.replace("None => return false", "None => return true"),
    )
    .map_err(|e| e.to_string())?;
    let both = match_arm_probe_id(root, &root_arg)?;
    let card = run_ripr(
        root,
        &["agent", "card", "--seam-id", &both, "--root", &root_arg],
    )?;
    let refusal = stderr_text(&card);
    assert!(refusal.contains("names 2 gaps"), "{refusal}");
    // Each candidate reads `<id> (match_arm `None =>` in <owner>, line N)`.
    let candidate_on = |line: usize| {
        let end = refusal.find(&format!(", line {line})"))?;
        let head = &refusal[..end];
        let open = head.rfind(" (")?;
        head[..open].rsplit(' ').next().map(str::to_string)
    };
    assert!(
        refusal.contains(", line 3)") && refusal.contains(", line 8)"),
        "{refusal}"
    );

    // Only the first arm changed: the same id names the line-3 arm.
    std::fs::write(
        &lib,
        TWIN_ARMS_LIB.replacen("None => return false", "None => return true", 1),
    )
    .map_err(|e| e.to_string())?;
    let first = match_arm_probe_id(root, &root_arg)?;
    assert_eq!(first, both, "both arms re-mint one probe id");
    let card = run_ripr(
        root,
        &["agent", "card", "--seam-id", &first, "--root", &root_arg],
    )?;
    let text = format!("{}{}", stdout_text(&card), stderr_text(&card));
    assert!(!text.contains("names 2 gaps"), "{text}");
    let changed_arm =
        candidate_on(3).ok_or_else(|| format!("no line-3 candidate in:\n{refusal}"))?;
    let unchanged_arm =
        candidate_on(8).ok_or_else(|| format!("no line-8 candidate in:\n{refusal}"))?;
    assert!(text.contains(&changed_arm), "{text}");
    assert!(!text.contains(&unchanged_arm), "{text}");
    Ok(())
}

/// #8166 residual (F3): a static-limited top finding (no static test path)
/// keeps its limitation guidance and prints no runnable `ripr repair` line,
/// while its explain/context drill-down stays. #14919: the base names
/// `discounted_total` in a comment, so the owner is not an unreferenced one
/// (that shape reads as a test gap) and stays an ordinary no-path limit.
#[test]
fn check_drill_down_omits_repair_for_a_static_limited_finding() -> Result<(), String> {
    let fixture = Fixture::dir("facade-check-drilldown-static-limited")?;
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        format!("{FIXTURE_LIB}// The host crate wires up discounted_total.\n"),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        "#[test]\nfn unrelated() {\n    assert_eq!(1 + 1, 2);\n}\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src", "tests"])?;
    git_commit(root, "fixture source")?;
    weaken_boundary_predicate(root)?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "weaken the boundary predicate")?;
    let root_arg = root.to_string_lossy().into_owned();
    let check = run_ripr(root, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    let stdout = stdout_text(&check);
    assert!(
        stdout.contains("State: a possible test gap (no test path found)"),
        "the finding must be an ordinary no-path one:\n{stdout}"
    );
    assert!(
        stdout.contains("Next: drill into the top finding:") && stdout.contains("ripr explain"),
        "explain/context drill-down must stay:\n{stdout}"
    );
    assert!(
        printed_repair_identity(&stdout).is_none() && !stdout.contains("ripr repair"),
        "a static-limited finding must print no runnable repair line:\n{stdout}"
    );
    Ok(())
}

/// Both percent spellings exist, so an accidental codec substitution selects
/// a real, wrong repository instead of merely producing a missing-path error.
#[test]
fn repair_human_paths_preserve_percent_root_identity() -> Result<(), String> {
    repair_human_path_identity_journey("repo 100%", "repo 100%25")
}

#[cfg(unix)]
#[test]
fn repair_human_paths_preserve_literal_backslash_root_identity() -> Result<(), String> {
    repair_human_path_identity_journey(r"repo\literal", "repo/literal")
}

/// How the product spells a root it prints or persists: slash-unified on
/// Windows, and a drive-letter verbatim prefix (`//?/D:/`) folded to its plain
/// spelling (#9660). Elsewhere the text is unchanged.
fn product_root_spelling(text: &str) -> String {
    if !cfg!(windows) {
        return text.to_string();
    }
    let unified = text.replace('\\', "/");
    match unified.strip_prefix("//?/") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => unified,
    }
}

fn repair_human_path_identity_journey(name: &str, sibling: &str) -> Result<(), String> {
    let parent = Fixture::dir("facade-human-path")?;
    let root = parent.root.join(name);
    let other = parent.root.join(sibling);
    populate_boundary_fixture(&root)?;
    populate_boundary_fixture(&other)?;
    let canonical = root.canonicalize().map_err(|error| error.to_string())?;
    let other_canonical = other.canonicalize().map_err(|error| error.to_string())?;
    assert_ne!(canonical, other_canonical);
    let root_arg = root.to_string_lossy().into_owned();
    let expected_display = if cfg!(windows) {
        root_arg.replace('\\', "/")
    } else {
        root_arg.clone()
    };
    let before = run_ripr(&parent.root, &["repair", "--root", &root_arg])?;
    assert_exit(&before, 0, "prepare attempt under literal root");
    let ids = attempt_ids(&root);
    assert_eq!(ids.len(), 1);
    assert!(
        attempt_ids(&other).is_empty(),
        "the sibling must stay untouched"
    );
    let id = &ids[0];
    let manifest = read_manifest(&root, id)?;
    let persisted_root = manifest["root"].as_str().ok_or("missing root")?;
    assert_eq!(
        Path::new(persisted_root)
            .canonicalize()
            .map_err(|e| e.to_string())?,
        canonical
    );
    let expected_persisted = product_root_spelling(&canonical.to_string_lossy());
    assert_eq!(
        persisted_root, expected_persisted,
        "canonical identity spelling must stay unchanged"
    );
    let command = manifest["next_command"].clone();
    let command_text = command.as_str().ok_or("missing command")?;
    let root_token = command_text
        .strip_prefix("ripr agent repair --root ")
        .and_then(|tail| tail.split_once(" --attempt ").map(|(root, _)| root))
        .ok_or_else(|| format!("missing command root: {command_text}"))?;
    // These fixture names contain neither quotes nor expansions. Accept either
    // host's enclosing quote without duplicating the product's shell parser.
    let command_root = root_token
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .or_else(|| {
            root_token
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
        })
        .unwrap_or(root_token);
    assert_eq!(
        command_root, expected_display,
        "command must select the lexical root, not a display-codec sibling"
    );
    let stderr = stderr_text(&before);
    for file in [
        "workflow.json",
        "commands.md",
        "agent-brief.json",
        "agent-packet.json",
    ] {
        assert!(
            stderr.lines().any(|line| line
                == format!("ripr: wrote {expected_display}/target/ripr/workflow/{file}")),
            "missing literal artifact path for {file}: {stderr}"
        );
    }
    // #13803: a human start no longer repeats the manifest path on stderr;
    // the manifest lives under the lexical root the `wrote` lines name.
    let attempt_relative = format!("target/ripr/repair-attempts/{id}/attempt.json");
    assert!(
        root.join(&attempt_relative).is_file() && !stderr.contains("ripr: attempt manifest: "),
        "{stderr}"
    );
    let attempt_dir = root.join("target/ripr/repair-attempts").join(id);
    let commitment =
        std::fs::read(attempt_dir.join("before-commitment.sha256")).map_err(|e| e.to_string())?;
    let manifest_before = manifest_bytes(&root, id)?;
    let missing_id = "repair-attempt-000000000000000000000000";
    let missing = run_ripr(
        &parent.root,
        &["continue", "--root", &root_arg, "--attempt", missing_id],
    )?;
    assert_exit(&missing, 2, "unknown attempt");
    let missing_stderr = stderr_text(&missing);
    assert!(missing_stderr.contains(&format!("repair attempt manifest not found for {missing_id} at {expected_display}/target/ripr/repair-attempts/{missing_id}/attempt.json")), "{missing_stderr}");
    assert_eq!(manifest_bytes(&root, id)?, manifest_before);
    let wrong_root = run_ripr(
        &parent.root,
        &[
            "continue",
            "--root",
            &other.to_string_lossy(),
            "--attempt",
            id,
        ],
    )?;
    assert_exit(
        &wrong_root,
        2,
        "the same attempt cannot select a sibling repository",
    );
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{FIXTURE_WEAK_TEST}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|e| e.to_string())?;
    let after = run_ripr(
        &parent.root,
        &["continue", "--root", &root_arg, "--attempt", id],
    )?;
    assert_exit(&after, 0, "consume the exact attempt after a focused edit");
    let after_stderr = stderr_text(&after);
    assert!(
        after_stderr.contains(&format!(
            "ripr: consuming attempt manifest {expected_display}/{attempt_relative}"
        )),
        "{after_stderr}"
    );
    let finished = read_manifest(&root, id)?;
    assert_eq!(finished["state"], "ready_to_finish");
    assert_eq!(finished["root"], manifest["root"]);
    assert_eq!(finished["next_command"], command);
    assert_eq!(finished["repair_attempt_id"], manifest["repair_attempt_id"]);
    assert_eq!(
        std::fs::read(attempt_dir.join("before-commitment.sha256")).map_err(|e| e.to_string())?,
        commitment
    );
    assert!(
        root.join("target/ripr/reports/agent-receipt.json")
            .is_file()
    );
    assert!(attempt_ids(&other).is_empty());
    Ok(())
}

/// #11111: one changed line that ripr can repair two ways (the condition's
/// boundary and the returned value) must not print two identical choices.
/// The change is named once, each choice says what a test must check, the
/// command `ripr check` printed is named as the recommended pick, and the
/// prompt carries no internal terms or a PowerShell line about a placeholder.
/// No attempt starts without an explicit pick.
#[test]
fn repair_same_line_candidates_are_told_apart_in_plain_words() -> Result<(), String> {
    let fixture = Fixture::dir("facade-same-line")?;
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("tests/t.rs"),
        "use boundary_gap_fixture::is_adult;\n\n#[test]\nfn adult_far_above() {\n    assert!(is_adult(40));\n}\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src", "tests"])?;
    git_commit(root, "same-line fixture source")?;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with two candidates on one line");
    assert!(
        stdout_text(&repair).is_empty(),
        "selection must leave stdout empty"
    );
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains(
            "ripr can start a repair for the change at src/lib.rs:2 `age >= 18` in 2 ways"
        ),
        "must name the one change once:\n{stderr}"
    );
    assert_eq!(
        stderr.matches("`age >= 18`").count(),
        1,
        "the shared change must not repeat per choice:\n{stderr}"
    );
    for need in [
        "a test must use an input right at the edge of this condition and check the result",
        "a test must check the exact value returned",
    ] {
        assert!(stderr.contains(need), "must say `{need}`:\n{stderr}");
    }
    let choice_lines: Vec<&str> = stderr
        .lines()
        .filter(|line| line.trim_start().starts_with(['1', '2']))
        .collect();
    assert_eq!(choice_lines.len(), 2, "{stderr}");
    assert_ne!(
        choice_lines[0], choice_lines[1],
        "choices must read differently"
    );
    // The unscoped note's `--base` rerun (#13701) is prose, not a start line.
    assert_eq!(
        stderr
            .lines()
            .filter(|line| line.trim_start().starts_with("ripr repair "))
            .count(),
        2,
        "exactly the two start commands:\n{stderr}"
    );
    assert!(
        stderr.contains(
            "If `ripr check` printed a `ripr repair` command for this change, run that one"
        ),
        "must point at the command check printed:\n{stderr}"
    );
    for jargon in [
        "choose_item",
        "select_item",
        "producer:",
        "<seam-id>",
        "PowerShell",
    ] {
        assert!(
            !stderr.contains(jargon),
            "selection must not print `{jargon}`:\n{stderr}"
        );
    }
    assert!(
        attempt_ids(root).is_empty(),
        "no attempt may be created before selection"
    );
    Ok(())
}

/// #11111 review: the candidate commands carry a concrete `--root`, so a root
/// with an apostrophe (Bash `'\''`, PowerShell `''`) must print each command's
/// PowerShell spelling instead of leaving a PowerShell reader with silent Bash.
#[test]
fn repair_choice_commands_pair_powershell_form_for_apostrophe_root() -> Result<(), String> {
    let fixture = Fixture::two_seam("facade-o'neil")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    assert!(
        root_arg.contains('\''),
        "fixture root must carry an apostrophe"
    );
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with two actionable items");
    assert_refusal_code(
        &repair,
        "several_eligible_seams",
        "needs_selection",
        "selection",
    );
    assert!(
        stdout_text(&repair).is_empty(),
        "selection must leave stdout empty"
    );
    let stderr = stderr_text(&repair);
    let lines: Vec<&str> = stderr.lines().collect();
    if cfg!(windows) {
        // The Windows console form is double-quoted, which PowerShell reads
        // unchanged, so each command prints once and no second form follows.
        for seam in [FIXTURE_SEAM, SECOND_SEAM] {
            assert!(
                lines.iter().any(|line| line
                    .trim_start()
                    .starts_with(&format!("ripr repair {seam} --root \""))
                    && line.contains('\'')),
                "candidate {seam} must print its double-quoted command:\n{stderr}"
            );
        }
        assert!(
            !stderr.contains("(PowerShell)"),
            "no PowerShell form on the double-quoted Windows form:\n{stderr}"
        );
        assert!(attempt_ids(root).is_empty(), "no attempt before selection");
        return Ok(());
    }
    for seam in [FIXTURE_SEAM, SECOND_SEAM] {
        assert!(
            lines.windows(2).any(|pair| {
                pair[0]
                    .trim_start()
                    .starts_with(&format!("ripr repair {seam} --root "))
                    && pair[0].contains("'\\''")
                    && pair[1]
                        .trim_start()
                        .starts_with(&format!("(PowerShell) ripr repair {seam} --root '"))
                    && pair[1].contains("''")
                    && !pair[1].contains("'\\''")
            }),
            "candidate {seam} must pair its PowerShell form:\n{stderr}"
        );
    }
    assert!(attempt_ids(root).is_empty(), "no attempt before selection");
    Ok(())
}

/// Control 3: two actionable items — no attempt is created until the user
/// selects one; never an implicit first/newest pick.
#[test]
fn repair_two_items_requires_explicit_selection() -> Result<(), String> {
    let fixture = Fixture::two_seam("facade-two")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with two actionable items");
    assert_refusal_code(
        &repair,
        "several_eligible_seams",
        "needs_selection",
        "selection",
    );
    assert!(
        stdout_text(&repair).is_empty(),
        "selection must leave stdout empty"
    );
    let stderr = stderr_text(&repair);
    for seam in [FIXTURE_SEAM, SECOND_SEAM] {
        assert!(stderr.contains(seam), "must list seam {seam}:\n{stderr}");
    }
    assert!(
        stderr.contains("ripr can start 2 different repairs"),
        "must bound the selection to both candidates:\n{stderr}"
    );
    // #10978: each candidate says where the change is and what it is, with
    // the exact command that picks it on the next line, instead of a bare hash.
    let lines: Vec<&str> = stderr.lines().collect();
    for (location, code, seam) in [
        (
            "src/lib.rs:2",
            "`amount >= discount_threshold`",
            FIXTURE_SEAM,
        ),
        ("src/lib.rs:10", "`items >= free_threshold`", SECOND_SEAM),
    ] {
        assert!(
            lines.windows(2).any(|pair| pair[0].contains(location)
                && pair[0].contains(code)
                && pair[1].contains(&format!("ripr repair {seam}"))),
            "candidate {seam} must show {location} and {code}:\n{stderr}"
        );
    }
    // #11111: plain words only, and no PowerShell disclosure about a
    // placeholder.
    for jargon in [
        "choose_item",
        "select_item",
        "producer:",
        "<seam-id>",
        "PowerShell",
    ] {
        assert!(
            !stderr.contains(jargon),
            "selection must not print `{jargon}`:\n{stderr}"
        );
    }
    // From another directory the printed candidate commands must still select
    // this workspace, so each carries the bound root.
    let elsewhere = Fixture::dir("facade-two-elsewhere")?;
    let remote = run_ripr(&elsewhere.root, &["repair", "--root", &root_arg])?;
    let remote_stderr = stderr_text(&remote);
    for seam in [FIXTURE_SEAM, SECOND_SEAM] {
        // Printed commands render the root with host separators (`/` on
        // Windows) and quote it when it needs quoting.
        let printed_root = if cfg!(windows) {
            root_arg.replace('\\', "/")
        } else {
            root_arg.clone()
        };
        assert!(
            remote_stderr.lines().any(|line| {
                line.contains(&format!("ripr repair {seam} --root "))
                    && line
                        .replace(['"', '\''], "")
                        .contains(printed_root.as_str())
            }),
            "candidate {seam} must carry the bound root:\n{remote_stderr}"
        );
    }
    assert!(
        attempt_ids(root).is_empty(),
        "no attempt may be created before selection"
    );
    // Selecting one seam starts exactly that subject.
    let selected = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&selected, 0, "repair with an explicit item");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "selection starts exactly one attempt");
    assert_eq!(read_manifest(root, &ids[0])?["seam_id"], FIXTURE_SEAM);
    Ok(())
}

/// Populate a committed workspace whose only test is an assertion-free
/// `#[should_panic]` test and whose changed guard (`b == 0` becomes `b == 1`)
/// decides the panic it expects (#10703).
fn populate_should_panic_fixture(root: &Path, extra_test: &str) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    let lib = |guard: &str| {
        format!(
            "pub fn div(a: i32, b: i32) -> i32 {{\n    if {guard} {{\n        panic!(\"zero\");\n    }}\n    a / b\n}}\n"
        )
    };
    std::fs::write(root.join("src/lib.rs"), lib("b == 0")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("tests/t.rs"),
        format!(
            "use boundary_gap_fixture::div;\n\n#[test]\n#[should_panic]\nfn t() {{\n    div(1, 0);\n}}\n{extra_test}"
        ),
    )
    .map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src", "tests"])?;
    git_commit(root, "should_panic base")?;
    std::fs::write(root.join("src/lib.rs"), lib("b == 1")).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src"])?;
    git_commit(root, "change the guard")?;
    Ok(())
}

/// #10703: `check` names a `#[should_panic]`-only finding a limitation with no
/// gap, and `repair` consumes the same predicate, so it declines with the same
/// named limitation instead of starting an attempt. Both read the same
/// binary, tree, base and diff (`--base HEAD~1` on both).
#[test]
fn repair_declines_the_should_panic_limitation_check_names() -> Result<(), String> {
    let fixture = Fixture::dir("facade-should-panic")?;
    let root = &fixture.root;
    populate_should_panic_fixture(root, "")?;
    let root_arg = root.to_string_lossy().into_owned();

    let check = run_ripr(root, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    let check_out = stdout_text(&check);
    assert!(
        check_out.contains("named limitation") && check_out.contains("should_panic"),
        "check must name the should_panic limitation:\n{check_out}"
    );
    assert!(
        check_out.contains("no repair start offered"),
        "check must offer no repair start:\n{check_out}"
    );

    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    let stderr = stderr_text(&repair);
    assert_ne!(
        repair.status.code(),
        Some(0),
        "repair must not start for a named limitation:\n{stderr}"
    );
    assert!(
        stderr.contains("should_panic") && stderr.contains("ripr check"),
        "repair must decline with the same named limitation:\n{stderr}"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "no attempt may start for a named limitation"
    );
    Ok(())
}

/// #10703 discriminating negative: the same changed guard with a weak
/// asserting test beside the `#[should_panic]` test is a plain weak-grip gap
/// for `check`, so the named-limitation predicate does not apply and `repair`
/// still starts, exactly as it did before the limitation was shared.
#[test]
fn repair_still_starts_when_a_weak_asserting_test_sits_beside_should_panic() -> Result<(), String> {
    let fixture = Fixture::dir("facade-should-panic-weak")?;
    let root = &fixture.root;
    populate_should_panic_fixture(
        root,
        "\n#[test]\nfn ok() {\n    assert!(div(4, 2) > 0);\n}\n",
    )?;
    let root_arg = root.to_string_lossy().into_owned();
    let check = run_ripr(root, &["check", "--root", &root_arg, "--base", "HEAD~1"])?;
    let check_out = stdout_text(&check);
    assert!(
        !check_out.contains("named limitation"),
        "a weak asserting test keeps the plain gap:\n{check_out}"
    );
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 0, "repair starts for the plain weak gap");
    assert_eq!(attempt_ids(root).len(), 1, "one attempt starts");
    Ok(())
}

/// #12977: public pilot artifacts retain the named panic reason and brief
/// omits the exact seam with that reason. A weak asserting sibling keeps
/// the ordinary gap selectable on both surfaces. A snapshot configured to
/// carry no strength supplies concrete propagation without granting grip,
/// exercising named-only selection through the real configured analyzer.
#[test]
fn pilot_and_brief_withhold_the_should_panic_limitation() -> Result<(), String> {
    let seam_id = "498b9581c66564c1";
    for (fixture_name, extra_test, snapshot_disabled, selected) in [
        ("facade-panic-selection", "", false, false),
        (
            "facade-panic-selection-weak",
            "\n#[test]\nfn ok() {\n    assert!(div(4, 2) > 0);\n}\n",
            false,
            true,
        ),
        (
            "facade-panic-selection-snapshot",
            "\n#[test]\nfn snapshot_result() {\n    let result = div(8, 2);\n    insta::assert_debug_snapshot!(result, @\"4\");\n}\n",
            true,
            false,
        ),
    ] {
        let fixture = Fixture::dir(fixture_name)?;
        let root = &fixture.root;
        populate_should_panic_fixture(root, extra_test)?;
        if snapshot_disabled {
            std::fs::write(
                root.join("ripr.toml"),
                "[oracles]\nsnapshot_strength = \"none\"\n",
            )
            .map_err(|error| format!("write snapshot policy: {error}"))?;
            std::fs::write(
                root.join("Cargo.toml"),
                format!("{FIXTURE_CARGO_TOML}\n[dev-dependencies]\ninsta = \"1\"\n"),
            )
            .map_err(|error| format!("write snapshot fixture manifest: {error}"))?;
        }
        let root_arg = root.to_string_lossy().into_owned();
        let pilot = run_ripr(root, &["pilot", "--root", &root_arg, "--quiet"])?;
        assert_exit(&pilot, 0, "pilot on the should_panic fixture");
        let summary: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join("target/ripr/pilot/pilot-summary.json"))
                .map_err(|error| format!("read pilot summary: {error}"))?,
        )
        .map_err(|error| format!("parse pilot summary: {error}"))?;
        assert_eq!(summary["status"], "complete", "{summary}");
        let ranked = summary["top_actionable_seams"]
            .as_array()
            .ok_or("pilot must emit top_actionable_seams")?;
        let exposure: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join("target/ripr/pilot/repo-exposure.json"))
                .map_err(|error| format!("read repo exposure: {error}"))?,
        )
        .map_err(|error| format!("parse repo exposure: {error}"))?;
        let seam = exposure["seams"]
            .as_array()
            .and_then(|seams| seams.iter().find(|entry| entry["seam_id"] == seam_id))
            .ok_or("repo exposure must contain the div predicate seam")?;
        let limitations = seam["evidence_record"]["static_limitations"]
            .as_array()
            .ok_or("the seam must retain its static limitations")?;
        assert_eq!(
            limitations
                .iter()
                .any(|limit| limit["category"] == "rust_panic_outcome_unresolved"),
            !selected,
            "{seam}"
        );
        if snapshot_disabled {
            let record = &seam["evidence_record"];
            assert_eq!(record["grip_class"], "reachable_unrevealed", "{record}");
            for stage in ["reach", "activate", "propagate", "observe", "discriminate"] {
                let state = record["evidence_path"][stage]["state"]
                    .as_str()
                    .ok_or("the seam must retain every evidence stage")?;
                assert!(!matches!(state, "unknown" | "opaque"), "{stage}: {record}");
            }
            assert_eq!(
                limitations.len(),
                1,
                "only the named panic limit applies: {record}"
            );
        }
        assert_eq!(
            ranked.iter().any(|entry| entry["seam_id"] == seam_id),
            selected
        );
        if !selected {
            assert!(
                summary["withheld_static_limitations_total"]
                    .as_u64()
                    .is_some_and(|count| count > 0),
                "{summary}"
            );
        }

        let brief = run_ripr(
            root,
            &[
                "agent",
                "brief",
                "--root",
                &root_arg,
                "--seam-id",
                seam_id,
                "--json",
            ],
        )?;
        assert_exit(&brief, 0, "brief on the exact should_panic seam");
        let brief: serde_json::Value = serde_json::from_slice(&brief.stdout)
            .map_err(|error| format!("parse agent brief: {error}"))?;
        let top = brief["top_seams"]
            .as_array()
            .ok_or("brief must emit top_seams")?;
        assert_eq!(top.len(), usize::from(selected), "{brief}");
        if selected {
            assert_eq!(top[0]["seam_id"], seam_id);
        } else {
            assert!(
                brief["warnings"].as_array().is_some_and(|warnings| {
                    warnings.iter().any(|warning| {
                        warning.as_str().is_some_and(|warning| {
                            warning.contains(
                                "cannot tell whether the changed code causes the expected panic",
                            )
                        })
                    })
                }),
                "{brief}"
            );
        }
    }
    Ok(())
}

#[test]
fn unchanged_continue_restarts_only_the_selected_seam_and_preserves_the_attempt()
-> Result<(), String> {
    let fixture = Fixture::two_seam("unchanged continue")?;
    let root = &fixture.root;
    let lib = root.join("src/lib.rs");
    let changed = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
    assert_eq!(changed.matches(">=").count(), 2);
    std::fs::write(&lib, changed.replace(">=", ">")).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "baseline before both boundary changes")?;
    std::fs::write(&lib, changed).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "include equality at both boundaries")?;

    let start = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", "."])?;
    assert_exit(&start, 0, "start selected seam");
    let old_id = attempt_id_from_before(&start)?;
    let tests = root.join("tests/pricing.rs");
    let original = std::fs::read_to_string(&tests).map_err(|e| e.to_string())?;
    let weak = FIXTURE_BOUNDARY_TEST.replace(
        "assert_eq!(discounted_total(100, 100), 90)",
        "assert_eq!(discounted_total(200, 100), 190)",
    );
    std::fs::write(&tests, format!("{original}{weak}")).map_err(|e| e.to_string())?;
    let first = run_ripr(root, &["continue", "--root", "."])?;
    assert_exit(&first, 0, "finish weak edit");
    let text = stdout_text(&first);
    assert!(
        text.contains("weak -> weak") && text.contains("unchanged"),
        "{text}"
    );
    let retained = root.join("target/ripr/repair-attempts").join(&old_id);
    let old_files = tree_snapshot(&retained)?;
    assert!(!old_files.is_empty());
    let next = text
        .lines()
        .find_map(|line| line.strip_prefix("Restart: "))
        .ok_or_else(|| format!("missing restart command for the terminal attempt:\n{text}"))?;
    assert!(
        text.contains("stash")
            && text.contains("tests/pricing.rs")
            && !text.contains("rerun agent verify"),
        "{text}"
    );
    let words = printed_words::printed_words(next)?;
    let (program, args) = words.split_first().ok_or("empty restart command")?;
    assert_eq!(program, "ripr");

    run_git(root, &["stash", "push", "--", "tests/pricing.rs"])?;
    let restart = run_ripr(
        root.parent().ok_or("fixture has no parent")?,
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    assert_exit(
        &restart,
        0,
        "follow printed restart from outside the repository",
    );
    let new_id = attempt_id_from_before(&restart)?;
    assert_ne!(new_id, old_id);
    assert_eq!(read_manifest(root, &new_id)?["seam_id"], FIXTURE_SEAM);
    run_git(root, &["stash", "apply"])?;
    assert_eq!(
        std::fs::read_to_string(&tests).map_err(|e| e.to_string())?,
        format!("{original}{weak}")
    );
    std::fs::write(&tests, format!("{original}{FIXTURE_BOUNDARY_TEST}"))
        .map_err(|e| e.to_string())?;
    let strong = run_ripr(root, &["continue", "--attempt", &new_id, "--root", "."])?;
    assert_exit(&strong, 0, "finish strengthened test");
    let improved = stdout_text(&strong);
    assert!(
        improved.contains("weak -> exposed") && !improved.contains("Restart: "),
        "{improved}"
    );
    assert_eq!(
        tree_snapshot(&retained)?,
        old_files,
        "the completed attempt must remain byte-identical"
    );
    Ok(())
}

/// Control for the restart above: a weak edit at the changed boundary leaves
/// a related weakly asserting test, so the repair gate refuses a new attempt
/// for the seam and status withholds its restart. The finish must not print a
/// start the same build refuses. #17339: nor may it point at the receipt's
/// `rerun agent verify` (which needs `--before`/`--after` paths) or at another
/// `continue`; it names the edited test file and the by-hand recheck with an
/// explicit base, and never reads the gap as closed.
#[test]
fn unchanged_continue_withholds_the_restart_the_gate_refuses() -> Result<(), String> {
    let fixture = Fixture::two_seam("unchanged continue withheld")?;
    let root = &fixture.root;
    let lib = root.join("src/lib.rs");
    let changed = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
    std::fs::write(&lib, changed.replace(">=", ">")).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "baseline before both boundary changes")?;
    std::fs::write(&lib, changed).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "include equality at both boundaries")?;

    let start = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", "."])?;
    assert_exit(&start, 0, "start selected seam");
    let attempt_id = attempt_id_from_before(&start)?;
    let tests = root.join("tests/pricing.rs");
    let original = std::fs::read_to_string(&tests).map_err(|e| e.to_string())?;
    let weak = FIXTURE_BOUNDARY_TEST.replace(
        "assert_eq!(discounted_total(100, 100), 90)",
        "assert!(discounted_total(100, 100) > 0)",
    );
    std::fs::write(&tests, format!("{original}{weak}")).map_err(|e| e.to_string())?;
    let finish = run_ripr(root, &["continue", "--root", "."])?;
    assert_exit(&finish, 0, "finish weak boundary edit");
    let text = stdout_text(&finish);
    assert!(
        text.contains("weak -> weak") && text.contains("unchanged"),
        "{text}"
    );
    assert!(
        !text.contains("Restart: ") && !text.contains("--phase before"),
        "the finish printed a start the repair gate refuses:\n{text}"
    );
    assert!(
        !text.contains("rerun agent verify") && !text.contains("closed"),
        "an ended attempt must not point at agent verify or read as closed:\n{text}"
    );
    assert!(
        text.contains("this attempt has ended with the gap still open")
            && text.contains("the test you added in `tests/pricing.rs`")
            && text.contains("ripr check --root")
            && text.contains("--base <commit before your source change>"),
        "the next step names the edited test file and the by-hand recheck:\n{text}"
    );
    // The named route is honest: a second continue has nothing to run.
    let second = run_ripr(root, &["continue", "--root", "."])?;
    assert_exit(&second, 3, "second continue on the ended attempt");
    assert_refusal_code(
        &second,
        "no_current_attempt",
        "not_started",
        "second continue",
    );
    // Status names the test the attempt added, not an existing related test
    // the edit cage forbids changing, and rechecks with an explicit base.
    let status = run_ripr(root, &["status", "--root", "."])?;
    assert_exit(&status, 0, "status after the ended attempt");
    let status_text = stdout_text(&status);
    assert!(
        status_text
            .contains("strengthening the assertion of the test you added (`tests/pricing.rs`)")
            && status_text.contains("leaving the existing tests unchanged")
            // #20247: the intended value, and a report on a mismatch.
            && status_text.contains("the exact value the change is meant to produce")
            && status_text.contains("report it instead of asserting it")
            && status_text.contains("--base <commit before your source change>")
            && !status_text.contains("the oracle of the related test"),
        "{status_text}"
    );
    // The selected-attempt reading (`status --attempt`, its JSON, and MCP
    // `ripr_get_repair_attempt`) names the same added test (#17339 review).
    let added_test_note = |note: &str| {
        note.contains("strengthening the assertion of the test you added (`tests/pricing.rs`)")
            && note.contains("--base <commit before your source change>")
            && !note.contains("the oracle of the related test")
    };
    let selected = run_ripr(root, &["status", "--attempt", &attempt_id, "--root", "."])?;
    assert_exit(&selected, 0, "status --attempt after the ended attempt");
    let selected_text = stdout_text(&selected);
    assert!(added_test_note(&selected_text), "{selected_text}");
    let selected_json = run_ripr(
        root,
        &["status", "--attempt", &attempt_id, "--root", ".", "--json"],
    )?;
    assert_exit(&selected_json, 0, "status --attempt --json");
    let report: serde_json::Value = serde_json::from_slice(&selected_json.stdout)
        .map_err(|error| format!("status --attempt JSON: {error}"))?;
    let withheld = report["claim_boundary"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter(|line| line.contains("no new repair attempt is offered"))
        .collect::<Vec<_>>();
    assert!(
        matches!(withheld.as_slice(), [note] if added_test_note(note)),
        "{report}"
    );
    let mcp = mcp_get_repair_attempt(root, &attempt_id)?;
    let withheld = mcp["limitations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter(|line| line.contains("no new repair attempt is offered"))
        .collect::<Vec<_>>();
    assert!(
        matches!(withheld.as_slice(), [note] if added_test_note(note)),
        "{mcp}"
    );
    Ok(())
}

/// One `ripr_get_repair_attempt` call over `ripr mcp --stdio`, returning its
/// structured content.
fn mcp_get_repair_attempt(root: &Path, attempt_id: &str) -> Result<serde_json::Value, String> {
    use std::io::Write as _;
    let requests = [
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "task-first-facade", "version": "0"}}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "ripr_get_repair_attempt", "arguments": {"attempt_id": attempt_id}}}),
    ];
    let mut child = ripr_command(root)
        .args(["mcp", "--stdio"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("spawn ripr mcp: {error}"))?;
    {
        let mut stdin = child.stdin.take().ok_or("mcp stdin")?;
        for request in &requests {
            writeln!(stdin, "{request}").map_err(|error| format!("write mcp: {error}"))?;
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("wait ripr mcp: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|reply| reply["id"] == 2)
        .map(|reply| reply["result"]["structuredContent"].clone())
        .filter(|content| content.is_object())
        .ok_or_else(|| format!("no ripr_get_repair_attempt result:\n{stdout}"))
}

/// Control 4: one current attempt — `ripr continue` advances that exact
/// attempt through the accepted after path.
#[test]
fn continue_single_attempt_advances_it() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-continue-one")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    // The attempt starts on the advanced route: the façade must consume
    // the same transaction it did not create (control 10 interop).
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let continued = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&continued, 0, "continue with one current attempt");
    assert!(
        stderr_text(&continued).contains(&attempt_id),
        "must advance the exact current attempt:\n{}",
        stderr_text(&continued)
    );
    assert_eq!(
        read_manifest(root, &attempt_id)?["state"],
        "ready_to_finish",
        "the after path must finish the attempt"
    );
    // The receipt and movement state read back through the façade status.
    let status = run_ripr(
        root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    )?;
    assert_exit(&status, 0, "facade status after continue");
    let report: serde_json::Value =
        serde_json::from_slice(&status.stdout).map_err(|error| format!("status JSON: {error}"))?;
    assert_eq!(report["attempt"]["attempt_id"], attempt_id.as_str());
    assert!(
        report["attempt"]["receipt"].is_object(),
        "a finished attempt must carry its receipt:\n{report:#}"
    );
    Ok(())
}

fn compatibility_packet_target(root: &Path) -> Result<String, String> {
    let bytes = std::fs::read(root.join("target/ripr/workflow/agent-packet.json"))
        .map_err(|error| format!("read prepared packet: {error}"))?;
    let packet: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("decode prepared packet: {error}"))?;
    packet["packets"]
        .as_array()
        .and_then(|packets| {
            packets
                .iter()
                .find(|packet| packet["seam_id"] == FIXTURE_SEAM)
        })
        .and_then(|packet| packet["allowed_edit_surface"][0].as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            format!("prepared packet has no focused target for {FIXTURE_SEAM}: {packet}")
        })
}

/// #7881: recovery belongs to the selected retained attempt, even when a
/// genuine later packet replaces the repository-global compatibility file.
#[test]
fn continue_no_movement_uses_retained_target_and_recovers_after_edit() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-no-movement")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let before = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&before, 0, "prepare pricing attempt");
    let attempt_id = attempt_id_from_before(&before)?;
    assert_eq!(compatibility_packet_target(root)?, "tests/pricing.rs");

    // Independently prepare a valid packet with the same production seam
    // but a different test target. Only the compatibility projection in the
    // original root is replaced; its source and retained artifacts stay put.
    let decoy = Fixture::boundary("facade-decoy")?;
    std::fs::rename(
        decoy.root.join("tests/pricing.rs"),
        decoy.root.join("tests/decoy.rs"),
    )
    .map_err(|error| format!("rename decoy test: {error}"))?;
    run_git(&decoy.root, &["add", "tests"])?;
    git_commit(&decoy.root, "decoy test target")?;
    let decoy_before = run_ripr(&decoy.root, &["repair"])?;
    assert_exit(&decoy_before, 0, "prepare genuine decoy packet");
    assert_eq!(compatibility_packet_target(&decoy.root)?, "tests/decoy.rs");
    std::fs::copy(
        decoy.root.join("target/ripr/workflow/agent-packet.json"),
        root.join("target/ripr/workflow/agent-packet.json"),
    )
    .map_err(|error| format!("replace compatibility packet: {error}"))?;
    assert_eq!(compatibility_packet_target(root)?, "tests/decoy.rs");
    assert!(run_git(root, &["status", "--porcelain"])?.is_empty());

    let refused = run_ripr(
        root,
        &["continue", "--root", &root_arg, "--attempt", &attempt_id],
    )?;
    assert_exit(&refused, 3, "continue before focused edit");
    assert_refusal_code(&refused, "awaiting_edit", "retryable", "awaiting_edit");
    assert!(
        refused.stdout.is_empty(),
        "facade refusal stdout must stay empty"
    );
    let stderr = stderr_text(&refused);
    assert!(stderr.contains("no repository movement"), "{stderr}");
    assert!(stderr.contains("awaiting_edit"), "{stderr}");
    assert!(stderr.contains("tests/pricing.rs"), "{stderr}");
    assert!(!stderr.contains("tests/decoy.rs"), "{stderr}");
    assert!(stderr.contains("then rerun"), "{stderr}");
    let inspection = stderr
        .lines()
        .find(|line| line.contains("ripr agent status --root"))
        .ok_or_else(|| format!("missing bound status command: {stderr}"))?;
    let expected_root = if cfg!(windows) {
        root_arg.replace('\\', "/")
    } else {
        root_arg.clone()
    };
    assert!(inspection.contains(&expected_root), "{inspection}");
    assert!(
        inspection.contains(&format!("--attempt {attempt_id}")),
        "{inspection}"
    );
    assert!(
        stderr.contains(&format!("--attempt {attempt_id}")),
        "{stderr}"
    );
    let manifest = read_manifest(root, &attempt_id)?;
    assert_eq!(manifest["state"], "awaiting_edit");
    let reason = manifest["last_after_refusal"]["reason"]
        .as_str()
        .unwrap_or_default();
    assert!(
        reason.starts_with("agent verify no repository movement"),
        "{reason}"
    );
    assert!(reason.contains("tests/pricing.rs"), "{reason}");
    assert!(!reason.contains("tests/decoy.rs"), "{reason}");
    assert!(!root.join("target/ripr/reports/agent-receipt.json").exists());

    // Copy the named inspection route's arguments independently; it must
    // select the same awaiting attempt and expose no receipt.
    let status = run_ripr(
        root,
        &[
            "agent",
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    )?;
    assert_exit(&status, 0, "inspect refused attempt");
    let report: serde_json::Value = serde_json::from_slice(&status.stdout)
        .map_err(|error| format!("refused status JSON: {error}"))?;
    assert_eq!(report["attempt"]["attempt_id"], attempt_id);
    assert_eq!(report["attempt"]["status_class"], "awaiting_edit");
    assert!(report["attempt"]["receipt"].is_null(), "{report}");

    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{FIXTURE_WEAK_TEST}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let continued = run_ripr(
        root,
        &["continue", "--root", &root_arg, "--attempt", &attempt_id],
    )?;
    assert_exit(
        &continued,
        0,
        "retry after focused edit with decoy projection still present",
    );
    let manifest = read_manifest(root, &attempt_id)?;
    assert_eq!(manifest["state"], "ready_to_finish");
    assert!(manifest.get("last_after_refusal").is_none(), "{manifest}");
    assert!(
        root.join("target/ripr/reports/agent-receipt.json")
            .is_file()
    );
    Ok(())
}

#[test]
fn continue_no_movement_keeps_inline_test_module_restrictions() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-inline-no-movement")?;
    let root = &fixture.root;
    std::fs::remove_file(root.join("tests/pricing.rs")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        format!("{FIXTURE_LIB}\n#[cfg(test)]\nmod tests {{\n    use super::discounted_total;\n    #[test]\n    fn below() {{ assert_eq!(discounted_total(50, 100), 50); }}\n    #[test]\n    fn above() {{ assert_eq!(discounted_total(10_000, 100), 9_990); }}\n}}\n"),
    ).map_err(|error| error.to_string())?;
    run_git(root, &["add", "src", "tests"])?;
    // Amend the fixture's root commit: with a parent commit, bare repair on
    // this clean default branch would follow check's last-commit rescope
    // (#16082) to the test-only edit and offer no start.
    run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "--amend",
            "-q",
            "-m",
            "inline test target",
        ],
    )?;
    let before = run_ripr(root, &["repair"])?;
    assert_exit(&before, 0, "prepare inline attempt");
    let attempt_id = attempt_id_from_before(&before)?;
    assert_eq!(compatibility_packet_target(root)?, "src/lib.rs");
    let refused = run_ripr(root, &["continue", "--attempt", &attempt_id])?;
    assert_exit(&refused, 3, "continue before inline edit");
    assert!(refused.stdout.is_empty());
    let stderr = stderr_text(&refused);
    for expected in [
        "awaiting_edit",
        "src/lib.rs",
        "existing `#[cfg(test)]` module",
        "new test functions",
        "production code",
        "module declaration",
        "existing tests",
    ] {
        assert!(stderr.contains(expected), "missing {expected}: {stderr}");
    }
    assert_eq!(read_manifest(root, &attempt_id)?["state"], "awaiting_edit");
    assert!(!root.join("target/ripr/reports/agent-receipt.json").exists());
    Ok(())
}

/// Control 5: two current attempts — no newest/mtime fallback; explicit
/// selection is required and neither attempt moves before it.
#[test]
fn continue_two_attempts_requires_explicit_selection() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-continue-two")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    for _ in 0..2 {
        let before = run_ripr(
            root,
            &[
                "agent",
                "repair",
                "--root",
                &root_arg,
                "--seam-id",
                FIXTURE_SEAM,
                "--phase",
                "before",
            ],
        )?;
        assert_exit(&before, 0, "advanced before phase");
    }
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 2, "two current attempts must exist");
    let continued = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&continued, 3, "continue with two current attempts");
    assert_refusal_code(
        &continued,
        "ambiguous_attempts",
        "needs_selection",
        "ambiguity",
    );
    assert!(
        stdout_text(&continued).is_empty(),
        "selection must leave stdout empty"
    );
    let stderr = stderr_text(&continued);
    for id in &ids {
        assert!(stderr.contains(id), "must list attempt {id}:\n{stderr}");
    }
    assert!(
        stderr.contains("ripr continue --attempt"),
        "must name the explicit-selection retry:\n{stderr}"
    );
    // #14980: under `--json` the same selection is one `cli_refusal`
    // document whose choices are the per-attempt continue commands.
    let continued_json = run_ripr(root, &["continue", "--root", &root_arg, "--json"])?;
    assert_exit(
        &continued_json,
        3,
        "continue --json with two current attempts",
    );
    let document: serde_json::Value =
        serde_json::from_slice(&continued_json.stdout).map_err(|error| {
            format!(
                "one JSON document: {error}\n{}",
                stdout_text(&continued_json)
            )
        })?;
    assert_eq!(
        document["error"]["code"], "ambiguous_attempts",
        "{document:#}"
    );
    let items = document["error"]["choices"]["items"]
        .as_array()
        .ok_or_else(|| format!("ambiguity lacks choices: {document:#}"))?;
    assert_eq!(document["error"]["choices"]["total"], 2, "{document:#}");
    assert_eq!(items.len(), 2, "{document:#}");
    assert_eq!(
        document["error"]["disposition"], "needs_selection",
        "{document:#}"
    );
    assert_eq!(
        document["error"].get("next"),
        Some(&serde_json::Value::Null),
        "{document:#}"
    );
    // The root each choice binds is the one the stderr retry line prints.
    const RETRY: &str = "ripr continue --attempt <attempt-id> --root ";
    let json_stderr = stderr_text(&continued_json);
    let root_token = json_stderr
        .lines()
        .find_map(|line| line.split_once(RETRY).map(|(_, root)| root.trim_end()))
        .ok_or_else(|| format!("stderr must print the retry line:\n{json_stderr}"))?;
    for id in &ids {
        let expected = format!("ripr continue --attempt {id} --root {root_token}");
        assert!(
            items
                .iter()
                .any(|item| item["command"] == expected.as_str()),
            "a choice must be exactly `{expected}`: {document:#}"
        );
    }
    for id in &ids {
        assert_eq!(
            read_manifest(root, id)?["state"],
            "awaiting_edit",
            "no attempt may move before selection"
        );
    }
    // Selecting one attempt advances exactly that one.
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let selected = run_ripr(
        root,
        &["continue", "--attempt", &ids[0], "--root", &root_arg],
    )?;
    assert_exit(&selected, 0, "continue with an explicit attempt");
    assert_eq!(read_manifest(root, &ids[0])?["state"], "ready_to_finish");
    assert_eq!(
        read_manifest(root, &ids[1])?["state"],
        "awaiting_edit",
        "the unselected attempt must stay current"
    );
    Ok(())
}

/// #11111 review: `ripr continue` shares only the retry template with the
/// repair selection; its choices are the current attempt ids, each with the
/// changed location it repairs (#15266). With a root that
/// quotes differently in PowerShell, the retry keeps its `<attempt-id>`
/// placeholder in both spellings and prints the PowerShell form instead of a
/// disclosure about the placeholder. No attempt advances without a pick.
#[test]
fn continue_selection_retry_pairs_powershell_form_for_apostrophe_root() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-continue-o'neil")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    assert!(
        root_arg.contains('\''),
        "fixture root must carry an apostrophe"
    );
    for _ in 0..2 {
        let before = run_ripr(
            root,
            &[
                "agent",
                "repair",
                "--root",
                &root_arg,
                "--seam-id",
                FIXTURE_SEAM,
                "--phase",
                "before",
            ],
        )?;
        assert_exit(&before, 0, "advanced before phase");
    }
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 2, "two current attempts must exist");
    assert_ne!(ids[0], ids[1], "the two attempts must be distinct");
    let continued = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&continued, 3, "continue with two current attempts");
    assert_refusal_code(
        &continued,
        "ambiguous_attempts",
        "needs_selection",
        "ambiguity",
    );
    assert!(
        stdout_text(&continued).is_empty(),
        "selection must leave stdout empty"
    );
    let stderr = stderr_text(&continued);
    let lines: Vec<&str> = stderr.lines().collect();
    assert!(
        lines
            .first()
            .is_some_and(|line| line.starts_with("ripr: 2 current attempts under ")),
        "must state the bounded choice:\n{stderr}"
    );
    for id in &ids {
        // #15266: each choice also names the changed code it repairs, read
        // from the attempt's retained packet, so no `ripr status` is needed.
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.trim().starts_with(id.as_str()))
                .filter(|line| line.contains("repairs src/lib.rs:2"))
                .count(),
            1,
            "attempt {id} must be listed once with its changed location:\n{stderr}"
        );
    }
    if cfg!(windows) {
        // The Windows console form is double-quoted, which PowerShell reads
        // unchanged, so the retry prints once with its placeholder.
        assert!(
            lines.iter().any(|line| line
                .starts_with("retry: ripr continue --attempt <attempt-id> --root \"")
                && line.contains('\'')),
            "retry must print its double-quoted command with the placeholder:\n{stderr}"
        );
        assert!(
            !stderr.contains("(PowerShell)"),
            "no PowerShell form on the double-quoted Windows form:\n{stderr}"
        );
    } else {
        assert!(
            lines.windows(2).any(|pair| {
                pair[0].starts_with("retry: ripr continue --attempt <attempt-id> --root ")
                    && pair[0].contains("'\\''")
                    && pair[1].starts_with(
                        "retry (PowerShell): ripr continue --attempt <attempt-id> --root '",
                    )
                    && pair[1].contains("''")
                    && !pair[1].contains("'\\''")
            }),
            "retry must pair its PowerShell form around the placeholder:\n{stderr}"
        );
    }
    assert!(
        !stderr.contains("PowerShell form unavailable"),
        "the placeholder must not trigger the no-form disclosure:\n{stderr}"
    );
    for id in &ids {
        assert_eq!(
            read_manifest(root, id)?["state"],
            "awaiting_edit",
            "no attempt may move before selection"
        );
    }
    assert_eq!(attempt_ids(root), ids, "no attempt may be created");
    Ok(())
}

/// #8726: once an attempt spent its after-phase retry budget it refuses its
/// after phase, so a repeated `ripr repair` must start a fresh attempt (the
/// shared repair-start gate still admits the seam) instead of resuming the
/// dead one.
#[test]
fn repair_after_a_spent_retry_budget_starts_a_fresh_attempt() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-repair-spent-budget")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let first = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&first, 0, "first repair");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "the first repair prepares one attempt");

    for refusal in 1..=5 {
        let refused = run_ripr(
            root,
            &[
                "agent",
                "repair",
                "--root",
                &root_arg,
                "--attempt",
                &ids[0],
                "--phase",
                "after",
            ],
        )?;
        assert_exit(&refused, 3, &format!("unedited after phase {refusal}"));
    }
    assert_eq!(read_manifest(root, &ids[0])?["after_refusal_count"], 5);

    let second = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&second, 0, "repair after the budget is spent");
    let after = attempt_ids(root);
    assert_eq!(
        after.len(),
        2,
        "a fresh attempt must be prepared: {after:?}"
    );
    assert!(after.contains(&ids[0]), "the spent attempt stays on disk");
    // The spent attempt is not a continue candidate: a bare continue picks the
    // fresh attempt instead of reporting two awaiting attempts.
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let continued = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&continued, 0, "bare continue after the spent attempt");
    let fresh = after
        .iter()
        .find(|id| **id != ids[0])
        .ok_or("no fresh attempt")?;
    assert_eq!(read_manifest(root, fresh)?["state"], "ready_to_finish");
    assert_eq!(read_manifest(root, &ids[0])?["state"], "awaiting_edit");
    Ok(())
}

/// #8726: a spent retry budget dominates a moved HEAD. The diverged-head
/// recovery would otherwise offer "reset, then rerun the after phase", a command
/// the spent attempt refuses without running.
#[test]
fn spent_retry_budget_withholds_the_diverged_head_after_recipe() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-spent-budget-diverged")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let first = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&first, 0, "first repair");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "the first repair prepares one attempt");
    let attempt_id = ids[0].clone();
    for refusal in 1..=5 {
        let refused = run_ripr(
            root,
            &[
                "agent",
                "repair",
                "--root",
                &root_arg,
                "--attempt",
                &attempt_id,
                "--phase",
                "after",
            ],
        )?;
        assert_exit(&refused, 3, &format!("unedited after phase {refusal}"));
    }
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_OFF_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write edit: {error}"))?;
    run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-a",
            "--amend",
            "--allow-empty",
            "--no-edit",
        ],
    )?;
    let status = run_ripr(
        root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    )?;
    let doc: serde_json::Value =
        serde_json::from_str(&stdout_text(&status)).map_err(|e| e.to_string())?;
    assert!(
        doc["attempt"]["diverged_recovery"].is_null(),
        "a spent attempt offers no reset-then-after recipe: {doc}"
    );
    assert_eq!(doc["attempt"]["last_after_refusal"]["refusal_count"], 5);
    let offered = doc["next_action"]["command"].as_str().unwrap_or_default();
    assert!(
        !offered.contains(&attempt_id) && !offered.contains("--phase after"),
        "status offered the spent attempt's after phase: {doc}"
    );
    Ok(())
}

/// #8742: a repeated `ripr repair` for the seam that already has an attempt
/// awaiting its edit at this HEAD resumes it. No second attempt is prepared,
/// the printed `continue` command names the existing attempt, and a bare
/// `ripr continue` still selects it after the focused edit.
#[test]
fn repeated_repair_resumes_the_awaiting_attempt_instead_of_duplicating() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-repair-twice")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let first = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&first, 0, "first repair");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "the first repair prepares one attempt");
    let manifest_before = manifest_bytes(root, &ids[0])?;

    let second = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&second, 0, "repeated repair");
    assert_eq!(
        attempt_ids(root),
        ids,
        "a repeated repair must not prepare a second attempt"
    );
    assert_eq!(
        manifest_bytes(root, &ids[0])?,
        manifest_before,
        "resuming must not rewrite the awaiting attempt"
    );
    let stderr = stderr_text(&second);
    assert!(
        stderr.contains(&ids[0]) && stderr.contains("already awaiting"),
        "must name the resumed attempt:\n{stderr}"
    );
    assert!(
        stderr.contains(&format!(
            "ripr continue --root {} --attempt {}",
            product_root_spelling(&root_arg),
            ids[0]
        )),
        "must print the continue command for the existing attempt:\n{stderr}"
    );
    assert!(
        stdout_text(&second).contains(&ids[0]),
        "the handoff card must still render:\n{}",
        stdout_text(&second)
    );

    // The bare continue is unambiguous and finishes that same attempt.
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let continued = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&continued, 0, "bare continue after a repeated repair");
    assert_eq!(read_manifest(root, &ids[0])?["state"], "ready_to_finish");
    Ok(())
}

/// #13216: a real ambiguous capture survives process restart as a limited
/// attempt. Ordinary continue refuses without invoking after, and repeat
/// repair captures a fresh baseline instead of reusing that historical one.
#[test]
fn retained_ambiguous_baseline_blocks_continue_and_repeat_repair_reuse() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-retained-baseline")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let object = run_git(root, &["hash-object", "-w", "src/lib.rs"])?;
    for name in ["baseline-collision.txt", "BASELINE-COLLISION.txt"] {
        run_git(
            root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "100644",
                object.trim(),
                name,
            ],
        )?;
    }
    let before = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&before, 0, "ambiguous before publication");
    let attempt_id = attempt_id_from_before(&before)?;
    let original = manifest_bytes(root, &attempt_id)?;
    let status = run_ripr(
        root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    )?;
    assert_exit(&status, 0, "ambiguous retained status");
    let document: serde_json::Value = serde_json::from_slice(&status.stdout)
        .map_err(|error| format!("ambiguous status JSON: {error}"))?;
    assert_eq!(document["attempt"]["state"], "awaiting_edit");
    assert_eq!(document["attempt"]["status_class"], "limited");
    assert_eq!(document["attempt"]["baseline_ambiguous"], true);
    assert_eq!(document["next_action"]["step"], "repair_attempt_before");
    for explicit in [false, true] {
        let mut args = vec!["continue", "--root", root_arg.as_str()];
        if explicit {
            args.extend(["--attempt", attempt_id.as_str()]);
        }
        let continued = run_ripr(root, &args)?;
        assert_exit(&continued, 3, "baseline-blocked continuation");
        assert_refusal_code(
            &continued,
            "attempt_baseline_blocked",
            "not_started",
            "baseline block",
        );
        assert!(continued.stdout.is_empty());
        assert!(stderr_text(&continued).contains("baseline is ambiguous"));
        assert_eq!(manifest_bytes(root, &attempt_id)?, original);
    }
    // Removing the capture cause does not repair the old immutable baseline.
    for name in ["baseline-collision.txt", "BASELINE-COLLISION.txt"] {
        run_git(root, &["update-index", "--force-remove", name])?;
    }
    let repeated = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&repeated, 0, "repair captures a fresh baseline");
    let new_id = attempt_id_from_before(&repeated)?;
    assert_ne!(new_id, attempt_id);
    assert_eq!(attempt_ids(root).len(), 2);
    assert_eq!(manifest_bytes(root, &attempt_id)?, original);
    let current = run_ripr(
        root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &new_id,
            "--json",
        ],
    )?;
    assert_exit(&current, 0, "fresh retained status");
    let current: serde_json::Value = serde_json::from_slice(&current.stdout)
        .map_err(|error| format!("fresh status JSON: {error}"))?;
    assert_eq!(current["attempt"]["baseline_ambiguous"], false);
    assert_eq!(current["attempt"]["status_class"], "awaiting_edit");
    Ok(())
}

/// Control 6: stale head — continue refuses with the canonical
/// restart/recompute route and leaves the attempt awaiting its edit.
#[test]
fn continue_refuses_a_diverged_head_with_recovery() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-continue-stale")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    git_commit(root, "second commit")?;
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    // Move HEAD to an ancestor of the prepared head: it no longer
    // descends, so the after path must refuse rather than finish.
    run_git(root, &["reset", "--hard", "HEAD~1"])?;
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let continued = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&continued, 3, "continue on a diverged head");
    let stderr = stderr_text(&continued);
    assert!(
        stderr.contains("does not descend"),
        "must name the diverged head:\n{stderr}"
    );
    assert!(
        stderr.contains("ripr agent repair"),
        "must name the canonical restart route:\n{stderr}"
    );
    let manifest = read_manifest(root, &attempt_id)?;
    assert_eq!(
        manifest["state"], "awaiting_edit",
        "a refused attempt stays awaiting its edit"
    );
    assert!(
        manifest.get("last_after_refusal").is_some(),
        "the refusal must be recorded on the attempt:\n{manifest:#}"
    );
    Ok(())
}

/// #11584: a typed after-phase refusal under `continue --json` prints the
/// `repair_after_refusal` document on stdout with exit 3; without `--json`
/// the same refusal leaves stdout empty.
#[test]
fn continue_json_prints_the_typed_after_refusal_document() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-continue-json-stale")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    git_commit(root, "second commit")?;
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    run_git(root, &["reset", "--hard", "HEAD~1"])?;
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;

    let plain = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&plain, 3, "continue on a diverged head");
    assert!(
        stdout_text(&plain).is_empty(),
        "without --json the refusal keeps stdout empty:\n{}",
        stdout_text(&plain)
    );

    let json = run_ripr(root, &["continue", "--root", &root_arg, "--json"])?;
    assert_exit(&json, 3, "continue --json on a diverged head");
    let document: serde_json::Value = serde_json::from_slice(&json.stdout)
        .map_err(|error| format!("refusal stdout must be JSON: {error}"))?;
    assert_eq!(document["kind"], "repair_after_refusal", "{document:#}");
    assert!(
        stdout_text(&json).contains(&attempt_id),
        "the refusal document must name the attempt:\n{}",
        stdout_text(&json)
    );
    assert!(stderr_text(&json).contains("does not descend"));
    Ok(())
}

/// Control 7: foreign CWD with `--root` — attempt, store, and artifacts
/// stay under the selected root on every façade command.
#[test]
fn facade_commands_stay_under_selected_root_from_foreign_cwd() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-foreign-root")?;
    let root = &fixture.root;
    let foreign_fixture = Fixture::dir("facade-foreign-cwd")?;
    let foreign = &foreign_fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let repair = run_ripr(foreign, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&repair, 0, "repair from a foreign cwd");
    assert_eq!(attempt_ids(root).len(), 1);
    assert!(
        !foreign.join("target").exists(),
        "no artifact may escape into the launching directory"
    );
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let continued = run_ripr(foreign, &["continue", "--root", &root_arg])?;
    assert_exit(&continued, 0, "continue from a foreign cwd");
    let status = run_ripr(foreign, &["status", "--root", &root_arg, "--json"])?;
    assert_exit(&status, 0, "status from a foreign cwd");
    let report: serde_json::Value =
        serde_json::from_slice(&status.stdout).map_err(|error| format!("status JSON: {error}"))?;
    assert_eq!(report["repair_attempts"].as_array().map(Vec::len), Some(1));
    assert!(
        !foreign.join("target").exists(),
        "no artifact may escape into the launching directory"
    );
    assert!(
        root.join("target/ripr/repair-attempts").is_dir(),
        "the attempt store must live under the selected root"
    );
    assert!(
        root.join("target/ripr/workflow/after.repo-exposure.json")
            .is_file(),
        "after-phase artifacts must live under the selected root"
    );
    Ok(())
}

/// The already-complete `continue` summary (#15282 item 7): the attempt, its
/// issued receipt and the next commands, without the status page's store,
/// claim boundary, limitations or non-claims, which `ripr status` keeps.
fn assert_already_complete_summary(
    summary: &str,
    attempt_id: &str,
    root_arg: &str,
) -> Result<(), String> {
    let expected_lines = [
        format!("Repair attempt `{attempt_id}` is complete (finished_"),
        format!("Gap: `{FIXTURE_SEAM}`"),
        "Receipt: issued (".to_string(),
        "Test run: none recorded.".to_string(),
        "Next: `ripr repair --root ".to_string(),
        format!("Full status: `ripr status --attempt {attempt_id} --root "),
    ];
    let lines: Vec<&str> = summary.lines().collect();
    if lines.len() != expected_lines.len() {
        return Err(format!(
            "the summary must be exactly {} lines, got {}:\n{summary}",
            expected_lines.len(),
            lines.len()
        ));
    }
    for (line, expected) in lines.iter().zip(&expected_lines) {
        if !line.starts_with(expected.as_str()) {
            return Err(format!(
                "summary line `{line}` must start with `{expected}`:\n{summary}"
            ));
        }
    }
    // The printed root is the bound root, shell-quoted for this host: on
    // Windows it renders with `/` separators (#4287), so a backslash-separated
    // drive root prints with forward slashes (#16105). Decode each command
    // the way its shell would and compare the argument as a path, not as the
    // bytes the test passed in.
    for (index, command) in [(4, "Next"), (5, "Full status")] {
        let printed = lines[index]
            .split('`')
            .nth(1)
            .ok_or_else(|| format!("the {command} line must carry a command:\n{summary}"))?;
        let words = printed_words::printed_words(printed)?;
        // `--root <root>` must be the final pair, as the old byte check
        // (`--root <root>` before the closing backtick) required.
        let names_root = match words.as_slice() {
            [.., flag, value] => flag == "--root" && Path::new(value) == Path::new(root_arg),
            _ => false,
        };
        if !names_root {
            return Err(format!(
                "the {command} command must end by naming the selected root `{root_arg}`:\n{summary}"
            ));
        }
    }
    for page_only in [
        "# RIPR Repair Attempt Status",
        "## Claim Boundary",
        "Status names no next action",
    ] {
        if summary.contains(page_only) {
            return Err(format!(
                "the summary must leave `{page_only}` to `ripr status`:\n{summary}"
            ));
        }
    }
    Ok(())
}

/// Control 8: terminal attempt — continue is an idempotent already-complete
/// summary with the receipt and the next commands (#15282 item 7: not the
/// whole status page), never another attempt or rewritten evidence.
#[test]
fn continue_on_a_terminal_attempt_is_already_complete() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-terminal")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let after = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--phase",
            "after",
        ],
    )?;
    assert_exit(&after, 0, "advanced after phase");
    let sealed = manifest_bytes(root, &attempt_id)?;
    let status = run_ripr(
        root,
        &["status", "--root", &root_arg, "--attempt", &attempt_id],
    )?;
    assert_exit(&status, 0, "facade status of the terminal attempt");
    let status_json = run_ripr(
        root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    )?;
    assert_exit(
        &status_json,
        0,
        "facade status JSON of the terminal attempt",
    );
    // Repeated invocation returns the same short summary, not another
    // attempt and not the whole status page.
    let mut first_summary: Option<String> = None;
    for _ in 0..2 {
        let repeated = run_ripr(
            root,
            &["continue", "--attempt", &attempt_id, "--root", &root_arg],
        )?;
        assert_exit(&repeated, 0, "repeated continue on a terminal attempt");
        let summary = stdout_text(&repeated);
        assert_already_complete_summary(&summary, &attempt_id, &root_arg)?;
        match &first_summary {
            Some(first) => assert_eq!(
                &summary, first,
                "a repeated continue must print the same summary"
            ),
            None => first_summary = Some(summary.clone()),
        }
        assert!(
            stderr_text(&repeated).contains("already complete"),
            "must say explicitly that the attempt is complete:\n{}",
            stderr_text(&repeated)
        );
        assert!(
            stdout_text(&repeated).contains("Receipt: issued"),
            "a completed attempt must carry its issued receipt:\n{}",
            stdout_text(&repeated)
        );
    }
    assert_eq!(
        manifest_bytes(root, &attempt_id)?,
        sealed,
        "terminal evidence must be byte-identical after repeated continue"
    );
    assert_eq!(
        attempt_ids(root),
        vec![attempt_id.clone()],
        "no further attempt may be created"
    );
    // Without an ID, a repeated continue after a confirmed-complete attempt
    // reports that attempt's already-complete status and exits 0 (#11597):
    // the newest attempt is the confirmed one and nothing else is pending.
    for _ in 0..2 {
        let unselected = run_ripr(root, &["continue", "--root", &root_arg])?;
        assert_exit(
            &unselected,
            0,
            "continue after a confirmed-complete attempt",
        );
        assert_eq!(
            Some(stdout_text(&unselected)),
            first_summary,
            "implicit already-complete output must equal the named summary"
        );
        assert!(
            stderr_text(&unselected).contains("already complete")
                && stderr_text(&unselected).contains(&attempt_id),
            "must say explicitly which attempt is complete:\n{}",
            stderr_text(&unselected)
        );
        assert!(
            !stderr_text(&unselected).contains("refusal code="),
            "a completed attempt is not a refusal:\n{}",
            stderr_text(&unselected)
        );
    }
    // `--json` keeps the attempt's status JSON, as `continue --help` says.
    let repeated_json = run_ripr(
        root,
        &[
            "continue",
            "--attempt",
            &attempt_id,
            "--root",
            &root_arg,
            "--json",
        ],
    )?;
    assert_exit(&repeated_json, 0, "continue --json on a terminal attempt");
    assert_eq!(
        stdout_text(&repeated_json),
        stdout_text(&status_json),
        "already-complete JSON must equal the attempt status JSON"
    );
    assert_eq!(
        manifest_bytes(root, &attempt_id)?,
        sealed,
        "terminal evidence must be byte-identical after implicit continue"
    );
    assert_eq!(
        attempt_ids(root),
        vec![attempt_id.clone()],
        "no further attempt may be created"
    );
    Ok(())
}

/// Control 9 (process half): human and JSON `status` agree on the same
/// semantic state for live attempts. The renderer-level agreement across
/// every attempt state lives in the library tests beside the shared DTO.
#[test]
fn status_human_and_json_agree_on_live_attempts() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-status-parity")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    for use_json in [false, true] {
        let mut args = vec![
            "status",
            "--root",
            root_arg.as_str(),
            "--attempt",
            attempt_id.as_str(),
        ];
        if use_json {
            args.push("--json");
        }
        let status = run_ripr(root, &args)?;
        assert_exit(&status, 0, "facade status of the awaiting attempt");
        if use_json {
            let report: serde_json::Value = serde_json::from_slice(&status.stdout)
                .map_err(|error| format!("status JSON: {error}"))?;
            assert_eq!(report["attempt"]["attempt_id"], attempt_id.as_str());
            assert_eq!(report["attempt"]["state"], "awaiting_edit");
            assert_eq!(report["attempt"]["status_class"], "awaiting_edit");
        } else {
            let human = stdout_text(&status);
            assert!(
                human.contains(&attempt_id),
                "human status must name the attempt:\n{human}"
            );
            assert!(
                human.contains("Status: awaiting_edit"),
                "human status must name the class:\n{human}"
            );
            assert!(
                human.contains("Operational state: awaiting_edit"),
                "human status must name the state:\n{human}"
            );
        }
    }
    // The corrupt/unavailable selection is typed on both surfaces too.
    let bogus = "repair-attempt-000000000000000000000000";
    let human = run_ripr(root, &["status", "--root", &root_arg, "--attempt", bogus])?;
    assert_exit(&human, 0, "status of a missing attempt");
    assert!(
        stdout_text(&human).contains("Status: corrupt_or_unavailable"),
        "human status must type the missing attempt:\n{}",
        stdout_text(&human)
    );
    let json = run_ripr(
        root,
        &["status", "--root", &root_arg, "--attempt", bogus, "--json"],
    )?;
    assert_exit(&json, 0, "JSON status of a missing attempt");
    let report: serde_json::Value =
        serde_json::from_slice(&json.stdout).map_err(|error| format!("status JSON: {error}"))?;
    assert_eq!(report["attempt"]["status_class"], "corrupt_or_unavailable");
    assert_eq!(report["attempt"]["attempt_id"], bogus);
    Ok(())
}

/// Control 10: façade and advanced spellings produce the same attempt IDs,
/// manifests, cards, movement states, and receipts.
#[test]
fn facade_and_advanced_spellings_share_one_transaction() -> Result<(), String> {
    let facade_fixture = Fixture::boundary("facade-parity-a")?;
    let facade_root = &facade_fixture.root;
    let advanced_fixture = Fixture::boundary("facade-parity-b")?;
    let advanced_root = &advanced_fixture.root;
    let facade_arg = facade_root.to_string_lossy().into_owned();
    let advanced_arg = advanced_root.to_string_lossy().into_owned();
    // Twin starts: façade with an explicit item, advanced before phase.
    let facade_repair = run_ripr(
        facade_root,
        &["repair", FIXTURE_SEAM, "--root", &facade_arg],
    )?;
    assert_exit(&facade_repair, 0, "facade repair with an explicit item");
    let advanced_before = run_ripr(
        advanced_root,
        &[
            "agent",
            "repair",
            "--root",
            &advanced_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&advanced_before, 0, "advanced before phase");
    let facade_ids = attempt_ids(facade_root);
    let advanced_ids = attempt_ids(advanced_root);
    assert_eq!(facade_ids.len(), 1);
    assert_eq!(advanced_ids.len(), 1);
    // Manifests share structure: same seam, state, kind, and artifact
    // roles. Identity, timestamps, heads, and embedded commands differ
    // legitimately across twin repositories.
    let facade_manifest = read_manifest(facade_root, &facade_ids[0])?;
    let advanced_manifest = read_manifest(advanced_root, &advanced_ids[0])?;
    for pointer in ["/seam_id", "/state", "/kind", "/schema_version"] {
        assert_eq!(
            facade_manifest.pointer(pointer),
            advanced_manifest.pointer(pointer),
            "manifests must agree on {pointer}"
        );
    }
    let roles = |manifest: &serde_json::Value| {
        manifest["artifacts"]
            .as_array()
            .map(|artifacts| {
                artifacts
                    .iter()
                    .filter_map(|artifact| artifact["role"].as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    assert_eq!(roles(&facade_manifest), roles(&advanced_manifest));
    // Status projections are byte-identical across spellings for one
    // attempt: one DTO, one renderer pair.
    for with_json in [false, true] {
        let mut facade_args = vec![
            "status",
            "--root",
            facade_arg.as_str(),
            "--attempt",
            facade_ids[0].as_str(),
        ];
        let mut advanced_args = vec![
            "agent",
            "status",
            "--root",
            facade_arg.as_str(),
            "--attempt",
            facade_ids[0].as_str(),
        ];
        if with_json {
            facade_args.push("--json");
            advanced_args.push("--json");
        }
        let facade_status = run_ripr(facade_root, &facade_args)?;
        let advanced_status = run_ripr(facade_root, &advanced_args)?;
        assert_exit(&facade_status, 0, "facade status");
        assert_exit(&advanced_status, 0, "advanced status");
        assert_eq!(
            stdout_text(&facade_status),
            stdout_text(&advanced_status),
            "status spellings must render identical bytes (json={with_json})"
        );
    }
    // The inventory status agrees byte-for-byte as well.
    let facade_inventory = run_ripr(facade_root, &["status", "--root", &facade_arg, "--json"])?;
    let advanced_inventory = run_ripr(
        facade_root,
        &["agent", "status", "--root", &facade_arg, "--json"],
    )?;
    assert_exit(&facade_inventory, 0, "facade inventory status");
    assert_exit(&advanced_inventory, 0, "advanced inventory status");
    assert_eq!(
        stdout_text(&facade_inventory),
        stdout_text(&advanced_inventory),
        "inventory spellings must render identical bytes"
    );
    // Twin finishes: façade continue, advanced after. Same movement and
    // receipt disposition for the same edit.
    for root in [facade_root, advanced_root] {
        let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
            .map_err(|error| format!("read pricing tests: {error}"))?;
        std::fs::write(
            root.join("tests/pricing.rs"),
            format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
        )
        .map_err(|error| format!("write focused edit: {error}"))?;
    }
    let facade_continue = run_ripr(facade_root, &["continue", "--root", &facade_arg])?;
    assert_exit(&facade_continue, 0, "facade continue");
    let advanced_after = run_ripr(
        advanced_root,
        &[
            "agent",
            "repair",
            "--root",
            &advanced_arg,
            "--attempt",
            &advanced_ids[0],
            "--phase",
            "after",
        ],
    )?;
    assert_exit(&advanced_after, 0, "advanced after phase");
    let facade_finished = run_ripr(
        facade_root,
        &[
            "status",
            "--root",
            &facade_arg,
            "--attempt",
            &facade_ids[0],
            "--json",
        ],
    )?;
    let advanced_finished = run_ripr(
        advanced_root,
        &[
            "agent",
            "status",
            "--root",
            &advanced_arg,
            "--attempt",
            &advanced_ids[0],
            "--json",
        ],
    )?;
    let facade_report: serde_json::Value = serde_json::from_slice(&facade_finished.stdout)
        .map_err(|error| format!("facade status JSON: {error}"))?;
    let advanced_report: serde_json::Value = serde_json::from_slice(&advanced_finished.stdout)
        .map_err(|error| format!("advanced status JSON: {error}"))?;
    assert_eq!(
        facade_report["attempt"]["status_class"], advanced_report["attempt"]["status_class"],
        "both spellings must finish in the same movement state"
    );
    // Receipts embed their attempt's store path; redact the identity
    // before comparing the reading itself.
    let mut facade_receipt = facade_report["attempt"]["receipt"].clone();
    let mut advanced_receipt = advanced_report["attempt"]["receipt"].clone();
    facade_receipt
        .as_object_mut()
        .ok_or_else(|| "facade receipt is not an object".to_string())?
        .remove("path");
    advanced_receipt
        .as_object_mut()
        .ok_or_else(|| "advanced receipt is not an object".to_string())?
        .remove("path");
    assert_eq!(
        facade_receipt, advanced_receipt,
        "both spellings must issue the same receipt reading"
    );
    Ok(())
}

/// Control 12 (process half): short help is task-first and the full/machine
/// surfaces expose the alias/canonical relationships. Catalog-class guards
/// live in the library tests beside the catalog.
#[test]
fn help_surfaces_stay_task_first() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-help")?;
    let root = &fixture.root;
    let help = run_ripr(root, &["--help"])?;
    assert_exit(&help, 0, "short help");
    let short = stdout_text(&help);
    assert!(
        short.contains("ripr repair"),
        "short help must lead with the task-first repair:\n{short}"
    );
    assert!(
        short.contains("ripr continue"),
        "short help must lead with the task-first continue:\n{short}"
    );
    assert!(
        !short.contains("agent repair"),
        "short help must not teach the internal phase route first:\n{short}"
    );
    let all = run_ripr(root, &["help", "--all"])?;
    assert_exit(&all, 0, "exhaustive help");
    let exhaustive = stdout_text(&all);
    for needle in ["ripr repair ", "ripr continue", "ripr status "] {
        assert!(
            exhaustive.contains(needle),
            "exhaustive help must document {needle:?}"
        );
    }
    for line in exhaustive.lines() {
        // Listing lines start with two spaces and the command; prose
        // bullets name the spellings without markers.
        if !line.starts_with("  ripr ") {
            continue;
        }
        if line.contains("ripr agent repair") || line.contains("ripr agent status") {
            assert!(
                line.trim_end().ends_with("[advanced]"),
                "advanced spellings must carry the marker: {line:?}"
            );
        }
    }
    let json = run_ripr(root, &["help", "--json"])?;
    assert_exit(&json, 0, "machine help");
    let catalog: serde_json::Value =
        serde_json::from_slice(&json.stdout).map_err(|error| format!("help JSON: {error}"))?;
    let commands = catalog["commands"]
        .as_array()
        .ok_or_else(|| format!("help JSON has no commands:\n{catalog:#}"))?;
    let find = |id: &str| {
        commands
            .iter()
            .find(|row| row["id"] == id)
            .cloned()
            .ok_or_else(|| format!("help JSON lost {id}"))
    };
    // The machine document sorts every embedded string list.
    for (id, routes) in [
        ("cmd:repair", vec!["continue", "status"]),
        ("cmd:continue", vec!["receipt write", "status"]),
        ("cmd:status", vec!["continue", "repair"]),
    ] {
        let row = find(id)?;
        assert_eq!(row["class"], "public", "{id} must be public");
        assert_eq!(
            row["discovery"], "ordinary_public",
            "{id} must be ordinary discovery"
        );
        assert_eq!(
            row["relation"]["kind"], "canonical",
            "{id} must be canonical"
        );
        assert_eq!(
            row["next_routes"],
            serde_json::Value::Array(routes.into_iter().map(serde_json::Value::from).collect()),
            "{id} must route onward through the facade"
        );
    }
    for id in ["cmd:repair", "cmd:continue"] {
        let row = find(id)?;
        assert_eq!(
            row["exit"]["kind"], "decision_or_refusal",
            "{id} must advertise its decision exits"
        );
        assert_eq!(
            row["accepts_json_flag"], "--json",
            "{id} accepts --json (#11584)"
        );
    }
    let status = find("cmd:status")?;
    // #12417: the unanchored discovery refusal is a typed decision, so both
    // status spellings advertise decision exits beside their 0/2 outcomes.
    assert_eq!(status["exit"]["kind"], "decision_or_refusal");
    assert_eq!(status["accepts_json_flag"], "--json");
    let agent_status = find("cmd:agent.status")?;
    assert_eq!(agent_status["exit"]["kind"], "decision_or_refusal");
    for id in ["cmd:agent.repair", "cmd:agent.status"] {
        let row = find(id)?;
        assert_eq!(row["class"], "advanced", "{id} must be advanced");
        assert_eq!(row["discovery"], "advanced", "{id} must be advanced");
        assert_eq!(
            row["relation"]["kind"], "canonical",
            "{id} stays a supported spelling"
        );
    }
    let workflow = run_ripr(root, &["help", "workflow", "repair-gap"])?;
    assert_exit(&workflow, 0, "repair-gap workflow help");
    let rendered = stdout_text(&workflow);
    assert!(
        rendered.contains("ripr repair"),
        "the repair workflow must start at the facade:\n{rendered}"
    );
    Ok(())
}

/// The façade parses like its siblings: `--help` works per command, unknown
/// flags fail closed with usage, and missing values name their flag.
#[test]
fn facade_argument_errors_stay_usage_errors() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-args")?;
    let root = &fixture.root;
    for command in ["repair", "continue", "status"] {
        let help = run_ripr(root, &[command, "--help"])?;
        assert_exit(&help, 0, &format!("{command} --help"));
        assert!(
            stdout_text(&help).contains(&format!("Usage: ripr {command}")),
            "{command} help must name its usage:\n{}",
            stdout_text(&help)
        );
        let via_help = run_ripr(root, &["help", command])?;
        assert_exit(&via_help, 0, &format!("help {command}"));
        assert_eq!(
            stdout_text(&via_help),
            stdout_text(&help),
            "help {command} must print the command help"
        );
    }
    let unknown = run_ripr(root, &["repair", "--phase", "before"])?;
    assert_exit(&unknown, 2, "repair rejects phase vocabulary");
    assert!(
        stderr_text(&unknown).contains("--phase"),
        "the error must name the rejected flag:\n{}",
        stderr_text(&unknown)
    );
    let missing = run_ripr(root, &["status", "--attempt"])?;
    assert_exit(&missing, 2, "status names its missing value");
    assert!(
        stderr_text(&missing).contains("--attempt"),
        "the error must name the flag:\n{}",
        stderr_text(&missing)
    );
    Ok(())
}

/// Rewrite one manifest field in place. Used to stage terminal states
/// and trust bindings the test drives through the real selector; the
/// attempt lifecycle that produces them is covered beside the
/// authority, not here.
fn patch_manifest(root: &Path, attempt_id: &str, patch: &serde_json::Value) -> Result<(), String> {
    let path = root
        .join("target/ripr/repair-attempts")
        .join(attempt_id)
        .join("attempt.json");
    let mut manifest: serde_json::Value = read_manifest(root, attempt_id)?;
    for (key, value) in patch.as_object().cloned().unwrap_or_default() {
        manifest[key.as_str()] = value;
    }
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("rewrite manifest: {error}"))?;
    std::fs::write(&path, &bytes).map_err(|error| format!("write manifest: {error}"))?;
    Ok(())
}

/// Review repair (#7032): only a receipt-ready attempt is already
/// complete. A stale, failed, or incomparable attempt ends without a
/// receipt, so `continue --attempt` reports the facts and refuses with
/// exit 3 instead of claiming completion.
#[test]
fn continue_on_unsuccessful_terminal_attempts_refuses_without_completion() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-terminal-refusal")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let after = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--phase",
            "after",
        ],
    )?;
    assert_exit(&after, 0, "advanced after phase");
    for state in ["stale", "failed", "incomparable"] {
        patch_manifest(root, &attempt_id, &serde_json::json!({ "state": state }))?;
        let sealed = manifest_bytes(root, &attempt_id)?;
        let repeated = run_ripr(
            root,
            &["continue", "--attempt", &attempt_id, "--root", &root_arg],
        )?;
        assert_exit(
            &repeated,
            3,
            &format!("continue on a {state} attempt must refuse"),
        );
        assert_refusal_code(
            &repeated,
            "attempt_ended_without_receipt",
            "terminal",
            &format!("{state} attempt"),
        );
        let stderr = stderr_text(&repeated);
        assert!(
            stderr.contains("without a receipt") && stderr.contains("no completion is claimed"),
            "a {state} attempt must not claim completion:\n{stderr}"
        );
        assert!(
            stderr.contains(&attempt_id),
            "the refusal must name the attempt:\n{stderr}"
        );
        assert!(
            stderr.contains("ripr: repair attempt"),
            "the refusal must carry exactly one top-level `ripr:` prefix:\n{stderr}"
        );
        assert!(
            !stderr.contains("ripr: ripr:"),
            "the top-level handler already prefixes the refusal, so the message must not repeat it:\n{stderr}"
        );
        assert!(
            !stderr.contains("already complete"),
            "a {state} attempt is never already complete:\n{stderr}"
        );
        // The refusal carries the status-shaped facts on stderr while
        // stdout stays empty (an ended attempt is a selection refusal). The
        // flipped fixture keeps its terminal evidence by design, so the
        // test pins the status markers, not receipt absence: the
        // selector keys on state.
        assert!(
            stdout_text(&repeated).is_empty(),
            "a refused continue must keep stdout empty:\n{}",
            stdout_text(&repeated)
        );
        for needle in [
            "# RIPR Repair Attempt Status",
            "Status: ",
            attempt_id.as_str(),
        ] {
            assert!(
                stderr.contains(needle),
                "a {state} refusal must carry the status facts ({needle:?}):\n{stderr}"
            );
        }
        assert_eq!(
            manifest_bytes(root, &attempt_id)?,
            sealed,
            "a refused continue must not rewrite terminal evidence"
        );
    }
    assert_eq!(
        attempt_ids(root),
        vec![attempt_id.clone()],
        "no further attempt may be created"
    );
    Ok(())
}

/// Review repair (#7032, ReadyToFinish receipt honesty): a `ready_to_finish`
/// attempt is already complete only when the status authority confirms a
/// compliant receipt. With the retained receipt file removed, status reads
/// the attempt `corrupt_or_unavailable`; `continue --attempt` must report
/// the facts and refuse with exit 3 instead of claiming completion.
#[test]
fn continue_on_unconfirmed_ready_to_finish_refuses_without_completion() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-terminal-unconfirmed")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let after = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--phase",
            "after",
        ],
    )?;
    assert_exit(&after, 0, "advanced after phase");
    // The finished attempt first reads already-complete with its issued
    // receipt, so the refusal below is caused by the removed receipt
    // alone, not by the fixture.
    let complete = run_ripr(
        root,
        &["continue", "--attempt", &attempt_id, "--root", &root_arg],
    )?;
    assert_exit(&complete, 0, "continue on the issued attempt");
    assert!(
        stdout_text(&complete).contains("Receipt: issued"),
        "the control state must carry its issued receipt:\n{}",
        stdout_text(&complete)
    );
    // Remove the retained terminal receipt: the manifest still declares
    // it, so the status authority's fail-closed projection downgrades the
    // attempt instead of reading a compliant receipt.
    let manifest: serde_json::Value = read_manifest(root, &attempt_id)?;
    let receipt_path = manifest["terminal_artifacts"]
        .as_array()
        .and_then(|artifacts| {
            artifacts
                .iter()
                .find(|artifact| artifact["role"] == "agent_receipt")
        })
        .and_then(|artifact| artifact["path"].as_str())
        .ok_or("finished manifest must retain an agent_receipt artifact")?;
    let receipt_file = root.join(receipt_path);
    std::fs::remove_file(&receipt_file)
        .map_err(|error| format!("remove {}: {error}", receipt_file.display()))?;
    let status = run_ripr(
        root,
        &["status", "--root", &root_arg, "--attempt", &attempt_id],
    )?;
    assert_exit(&status, 0, "status still reports the attempt");
    assert!(
        stdout_text(&status).contains("corrupt_or_unavailable"),
        "the receipt-less attempt must downgrade:\n{}",
        stdout_text(&status)
    );
    let sealed = manifest_bytes(root, &attempt_id)?;
    let refused = run_ripr(
        root,
        &["continue", "--attempt", &attempt_id, "--root", &root_arg],
    )?;
    assert_exit(
        &refused,
        3,
        "continue on a receipt-less finished attempt must refuse",
    );
    assert_refusal_code(
        &refused,
        "attempt_completion_unconfirmed",
        "terminal",
        "unconfirmed finish",
    );
    // Discriminating negative: the receipt-less attempt is the newest, but
    // an unconfirmed finish is never reported already complete, with or
    // without naming the attempt (#11597).
    let implicit = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&implicit, 3, "bare continue after an unconfirmed finish");
    assert_refusal_code(
        &implicit,
        "no_current_attempt",
        "not_started",
        "bare continue after an unconfirmed finish",
    );
    assert!(
        !stderr_text(&implicit).contains("already complete"),
        "an unconfirmed finish is never already complete:\n{}",
        stderr_text(&implicit)
    );
    let stderr = stderr_text(&refused);
    assert!(
        stderr.contains("without confirming completion")
            && stderr.contains("no completion is claimed"),
        "an unconfirmed finish must not claim completion:\n{stderr}"
    );
    assert!(
        !stderr.contains("already complete"),
        "an unconfirmed finish is never already complete:\n{stderr}"
    );
    assert!(
        stderr.contains("ripr: repair attempt"),
        "the refusal must carry exactly one top-level `ripr:` prefix:\n{stderr}"
    );
    assert!(
        !stderr.contains("ripr: ripr:"),
        "the top-level handler already prefixes the refusal, so the message must not repeat it:\n{stderr}"
    );
    assert!(
        !stdout_text(&refused).contains("already complete"),
        "an unconfirmed finish must not claim completion on stdout:\n{}",
        stdout_text(&refused)
    );
    assert!(
        stdout_text(&refused).is_empty(),
        "a refused continue must keep stdout empty:\n{}",
        stdout_text(&refused)
    );
    for needle in [
        "# RIPR Repair Attempt Status",
        "corrupt_or_unavailable",
        attempt_id.as_str(),
    ] {
        assert!(
            stderr.contains(needle),
            "an unconfirmed refusal must carry the status facts ({needle:?}):\n{stderr}"
        );
    }
    assert_eq!(
        manifest_bytes(root, &attempt_id)?,
        sealed,
        "a refused continue must not rewrite terminal evidence"
    );
    assert_eq!(
        attempt_ids(root),
        vec![attempt_id.clone()],
        "no further attempt may be created"
    );
    Ok(())
}

/// Review repair (#7032): the auto selector applies the same
/// severity-off omission as the before-phase packet producer. With the
/// sole seam's class configured off, `ripr repair` reports no eligible
/// seam and starts nothing; restoring the severity starts the repair,
/// proving the omission caused the refusal.
#[test]
fn repair_skips_severity_off_seams_with_named_omission() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-severity-off")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::write(
        root.join("ripr.toml"),
        "[severity.seams]\nweakly_gripped = \"off\"\n",
    )
    .map_err(|error| format!("write severity config: {error}"))?;
    let repair = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&repair, 3, "repair with the sole seam configured off");
    let stderr = stderr_text(&repair);
    assert!(
        stderr.contains("none is ready for an automatic repair"),
        "must report no eligible seam:\n{stderr}"
    );
    assert!(
        stderr.contains("configured off"),
        "must name the policy omission:\n{stderr}"
    );
    assert!(
        stderr.contains("ripr check --root") && stderr.contains("ripr pilot --root"),
        "an ineligible repair must keep both the check and pilot routes:\n{stderr}"
    );
    assert!(
        stderr.contains("when this branch has changed code"),
        "the check route must stay conditional on a diff, since repair lists saved seams:\n{stderr}"
    );
    assert!(
        attempt_ids(root).is_empty(),
        "a refused start must create no attempt"
    );
    std::fs::write(
        root.join("ripr.toml"),
        "[severity.seams]\nweakly_gripped = \"warning\"\n",
    )
    .map_err(|error| format!("restore severity config: {error}"))?;
    let retry = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&retry, 0, "repair after restoring severity");
    assert_eq!(
        attempt_ids(root).len(),
        1,
        "restoring the severity must start the repair"
    );
    Ok(())
}

/// A test that does not touch the boundary input, so the seam stays open.
const FIXTURE_OFF_BOUNDARY_TEST: &str = "\n#[test]\nfn above_threshold_by_a_little() {\n    assert_eq!(discounted_total(150, 100), 140);\n}\n";

/// Run the advanced before phase, append `test` to the focused test file,
/// run the after phase, and return the attempt ID and root argument.
fn attempt_with_focused_edit(fixture: &Fixture, test: &str) -> Result<(String, String), String> {
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(root.join("tests/pricing.rs"), format!("{pricing}{test}"))
        .map_err(|error| format!("write focused edit: {error}"))?;
    let after = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--phase",
            "after",
        ],
    )?;
    assert_exit(&after, 0, "advanced after phase");
    Ok((attempt_id, root_arg))
}

/// #8766: once the build's own repair gate refuses a new start, `status` and
/// `continue` must say the remaining work is by hand instead of printing the
/// refused start. The refusal is first shown through the real `ripr repair`
/// surface so the test cannot pass on a gate that never refused.
#[test]
fn status_and_continue_do_not_offer_a_start_the_repair_gate_refuses() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-withheld-restart")?;
    let (attempt_id, root_arg) = attempt_with_focused_edit(&fixture, FIXTURE_BOUNDARY_TEST)?;
    let root = &fixture.root;
    patch_manifest(root, &attempt_id, &serde_json::json!({ "state": "failed" }))?;

    let refused = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&refused, 3, "ripr repair on the now-gripped seam");
    assert!(
        stderr_text(&refused).contains("already check it"),
        "precondition: the gate refuses the start and says why:\n{}",
        stderr_text(&refused)
    );

    // The witness seam is already gripped: the note must say so as a
    // static reading and must not tell the reader to strengthen a test.
    let withheld = |label: &str, text: &str| {
        assert!(
            !text.contains("--phase before")
                && !text.contains("start a new attempt")
                && !text.contains("start fresh")
                && !text.contains("start with `ripr repair"),
            "{label} printed a start the same build refuses:\n{text}"
        );
        assert!(
            text.contains("already check it")
                && text.contains("not a runtime-verified result")
                && !text.contains("by hand"),
            "{label} must say the seam is already gripped on static evidence:\n{text}"
        );
    };
    let status = run_ripr(root, &["status", "--root", &root_arg])?;
    withheld("status", &stdout_text(&status));
    let attempt_status = run_ripr(
        root,
        &["status", "--root", &root_arg, "--attempt", &attempt_id],
    )?;
    withheld("attempt status", &stdout_text(&attempt_status));
    let status_json = run_ripr(
        root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--json",
        ],
    )?;
    let doc: serde_json::Value =
        serde_json::from_str(&stdout_text(&status_json)).map_err(|e| e.to_string())?;
    assert!(
        doc["next_action"].is_null(),
        "attempt status JSON must carry no restart: {doc}"
    );
    assert!(
        !stdout_text(&status_json).contains("--phase before"),
        "attempt status JSON printed a start the same build refuses: {doc}"
    );
    // The inventory JSON carries each attempt's `command`; a restart the
    // gate refuses is `null` there too.
    let inventory_json = run_ripr(root, &["status", "--root", &root_arg, "--json"])?;
    let inventory: serde_json::Value =
        serde_json::from_str(&stdout_text(&inventory_json)).map_err(|e| e.to_string())?;
    let attempts = inventory["repair_attempts"]
        .as_array()
        .ok_or_else(|| format!("repair_attempts missing: {inventory}"))?;
    assert!(!attempts.is_empty(), "precondition: the attempt is listed");
    for attempt in attempts {
        assert!(
            attempt["command"].is_null(),
            "repair_attempts[].command printed a refused start: {attempt}"
        );
    }
    assert!(
        !stdout_text(&inventory_json).contains("--phase before"),
        "inventory JSON printed a start the same build refuses: {inventory}"
    );
    let cont = run_ripr(
        root,
        &["continue", "--attempt", &attempt_id, "--root", &root_arg],
    )?;
    assert_exit(&cont, 3, "continue on the failed attempt");
    withheld("continue --attempt", &stderr_text(&cont));
    let bare = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&bare, 3, "bare continue with nothing to continue");
    assert_refusal_code(&bare, "no_current_attempt", "not_started", "bare continue");
    let bare_text = stderr_text(&bare);
    assert!(
        !bare_text.contains("start with `ripr repair --root")
            && bare_text.contains("starts nothing right now"),
        "bare continue offered `ripr repair`, which refuses:\n{bare_text}"
    );
    // #20589: the reasons are `ripr repair`'s answer; `continue` names it.
    assert!(
        !bare_text.contains("Why:") && bare_text.contains("` lists the reasons"),
        "bare continue repeated the `ripr repair` reasons:\n{bare_text}"
    );
    // #11246: the listing says its spots are not narrowed to the change, and
    // `continue` counts the same spots, so it says that too.
    let listing = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert!(
        stderr_text(&listing).contains("the spots below are not narrowed"),
        "precondition: no change was readable:\n{}",
        stderr_text(&listing)
    );
    assert!(
        bare_text.contains("the spots counted here are not narrowed"),
        "bare continue dropped the unscoped note:\n{bare_text}"
    );
    assert_eq!(
        bare_text.matches(" not narrowed to ").count(),
        1,
        "{bare_text}"
    );
    // `continue` takes no `--base`, so the command that does is named.
    assert!(
        bare_text.contains("`ripr repair --root ")
            && bare_text.contains("` lists the reasons and takes `--base <ref>`"),
        "{bare_text}"
    );
    Ok(())
}

/// #8766: a seam id the current inventory no longer names (ids move with
/// byte offsets) cannot be verified, so `status` and `continue` print no
/// start for it and say it could not be verified.
#[test]
fn status_and_continue_do_not_offer_a_start_for_a_stale_seam_id() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-stale-seam")?;
    let (attempt_id, root_arg) = attempt_with_focused_edit(&fixture, FIXTURE_OFF_BOUNDARY_TEST)?;
    let root = &fixture.root;
    patch_manifest(root, &attempt_id, &serde_json::json!({ "state": "failed" }))?;
    // Shift the production code so the seam's id (which moves with its byte
    // offset) no longer matches the id the attempt recorded.
    let lib_path = root.join("src/lib.rs");
    let lib = std::fs::read_to_string(&lib_path).map_err(|error| format!("read lib: {error}"))?;
    std::fs::write(&lib_path, format!("// shifted\n\n{lib}"))
        .map_err(|error| format!("shift lib: {error}"))?;
    let moved = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert!(
        stderr_text(&moved).contains("unknown") || stderr_text(&moved).contains("no gap"),
        "precondition: the recorded seam id no longer resolves:\n{}",
        stderr_text(&moved)
    );

    let unverified = |label: &str, text: &str| {
        assert!(
            !text.contains("--phase before")
                && !text.contains("start a new attempt")
                && !text.contains("start fresh")
                && text.contains("could not verify"),
            "{label} must withhold the start and say it could not verify:\n{text}"
        );
    };
    let status = run_ripr(root, &["status", "--root", &root_arg])?;
    unverified("status", &stdout_text(&status));
    let attempt_status = run_ripr(
        root,
        &["status", "--root", &root_arg, "--attempt", &attempt_id],
    )?;
    unverified("attempt status", &stdout_text(&attempt_status));
    let cont = run_ripr(
        root,
        &["continue", "--attempt", &attempt_id, "--root", &root_arg],
    )?;
    assert_exit(&cont, 3, "continue on the failed attempt");
    unverified("continue --attempt", &stderr_text(&cont));
    Ok(())
}

/// #20589: `continue` leaves its reasons to `ripr repair` only where that
/// command lists them. Below the Git top-level `ripr repair` refuses first
/// (#15488), so `continue` keeps them and does not send the reader there.
#[test]
fn continue_keeps_the_reasons_where_repair_refuses_the_root() -> Result<(), String> {
    let fixture = Fixture::dir("facade-continue-subdir")?;
    let outer = &fixture.root;
    let root = outer.join("crate");
    for dir in ["src", "tests"] {
        std::fs::create_dir_all(root.join(dir)).map_err(|e| e.to_string())?;
    }
    for (path, text) in [
        ("Cargo.toml", FIXTURE_CARGO_TOML.to_string()),
        ("src/lib.rs", FIXTURE_LIB.to_string()),
        (
            "tests/pricing.rs",
            format!("{FIXTURE_WEAK_TEST}{FIXTURE_BOUNDARY_TEST}"),
        ),
    ] {
        std::fs::write(root.join(path), text).map_err(|e| e.to_string())?;
    }
    init_repo(outer)?;
    run_git(outer, &["add", "crate"])?;
    git_commit(outer, "nested crate")?;

    let root_arg = root.to_string_lossy().into_owned();
    let repair = stderr_text(&run_ripr(&root, &["repair", "--root", &root_arg])?);
    assert!(
        repair.contains("is not the exact Git top-level") && !repair.contains("Why:"),
        "precondition: repair refuses this root before it lists reasons:\n{repair}"
    );
    let cont = stderr_text(&run_ripr(&root, &["continue", "--root", &root_arg])?);
    assert!(
        cont.contains("starts nothing right now: ripr found ")
            && cont.contains("Why:")
            && !cont.contains("lists the reasons")
            && !cont.contains("run `ripr repair "),
        "continue sent the reader to a command that refuses:\n{cont}"
    );
    assert_eq!(cont.matches(" not narrowed to ").count(), 1, "{cont}");
    Ok(())
}

/// #20589: with a readable change, `continue` scopes its count to the changed
/// lines and names plain `ripr repair`, with no note about an unread change.
#[test]
fn continue_on_a_checked_change_names_the_command_that_lists_the_reasons() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-continue-scoped")?;
    let root = &fixture.root;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{FIXTURE_WEAK_TEST}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        FIXTURE_LIB.replace(">= discount_threshold", "> discount_threshold"),
    )
    .map_err(|e| e.to_string())?;
    run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-qa",
            "-m",
            "base",
        ],
    )?;
    run_git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    std::fs::write(root.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-qa",
            "-m",
            "change",
        ],
    )?;

    let root_arg = root.to_string_lossy().into_owned();
    let cont = stderr_text(&run_ripr(root, &["continue", "--root", &root_arg])?);
    assert!(
        cont.contains("none is ready for an automatic repair on your changed lines. ")
            && cont.contains("` lists the reasons")
            && !cont.contains("--base <ref>")
            && !cont.contains("not narrowed to")
            && !cont.contains("Why:"),
        "{cont}"
    );
    let repair = stderr_text(&run_ripr(root, &["repair", "--root", &root_arg])?);
    assert!(
        repair.contains("Why:"),
        "the named command must list the reasons:\n{repair}"
    );
    Ok(())
}

/// #8766: the start `ripr pilot` recorded for its top seam is repeated by
/// `ripr status` only while the repair gate still admits that seam. After
/// the exact boundary assertion lands, `ripr repair <seam>` refuses (the seam
/// is already gripped on static evidence), so `status` must stop advertising
/// the recorded `agent repair --phase before` start. The first half is the
/// admitted-start control on the same workspace.
#[test]
fn status_drops_the_pilot_recorded_start_once_the_seam_is_gripped() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-pilot-then-strengthen")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();

    let pilot = run_ripr(root, &["pilot", "--root", &root_arg, "--quiet"])?;
    assert_exit(&pilot, 0, "ripr pilot");
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("target/ripr/pilot/pilot-summary.json"))
            .map_err(|error| format!("read pilot summary: {error}"))?,
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(
        summary["top_actionable_seams"][0]["seam_id"], FIXTURE_SEAM,
        "precondition: pilot ranked the fixture seam: {summary}"
    );
    assert!(
        summary["next"]["repair_command"]
            .as_str()
            .is_some_and(|command| command.contains("--phase before")),
        "precondition: pilot recorded a repair start: {summary}"
    );

    // Control: the seam is still admitted, so status repeats the start.
    let before = run_ripr(root, &["status", "--root", &root_arg, "--json"])?;
    let before_text = stdout_text(&before);
    assert!(
        before_text.contains("--phase before") && !before_text.contains("repair_start_withheld"),
        "an admitted pilot start is kept:\n{before_text}"
    );

    // Strengthen the test with the exact boundary assertion.
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write boundary test: {error}"))?;
    let refused = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&refused, 3, "ripr repair on the now-gripped seam");

    let after = run_ripr(root, &["status", "--root", &root_arg, "--json"])?;
    let after_text = stdout_text(&after);
    assert!(
        !after_text.contains("--phase before")
            && after_text.contains("repair_start_withheld")
            && after_text.contains("already check it"),
        "status advertised a pilot start the same build refuses:\n{after_text}"
    );
    Ok(())
}

/// Run the advanced before phase, append `test` to the focused test file, add
/// a stray file outside the edit cage, and run the after phase, which the
/// cage refuses. Returns the attempt ID and root argument.
fn attempt_refused_by_stray_file(
    fixture: &Fixture,
    test: &str,
) -> Result<(String, String), String> {
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let before = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    assert_exit(&before, 0, "advanced before phase");
    let attempt_id = attempt_id_from_before(&before)?;
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(root.join("tests/pricing.rs"), format!("{pricing}{test}"))
        .map_err(|error| format!("write focused edit: {error}"))?;
    std::fs::write(root.join("stray.txt"), "outside the edit cage\n")
        .map_err(|error| format!("write stray file: {error}"))?;
    let after = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--attempt",
            &attempt_id,
            "--phase",
            "after",
        ],
    )?;
    assert!(
        !after.status.success(),
        "precondition: the stray file must violate the edit cage"
    );
    // #11597: a cage violation is exit 2, terminal, and typed apart from a
    // retryable missing edit.
    assert_exit(&after, 2, "edit-cage violation");
    assert_refusal_code(
        &after,
        "edit_cage_violation",
        "terminal",
        "edit-cage violation",
    );
    assert!(
        stderr_text(&after).contains("is terminal"),
        "the recovery must say the attempt is terminal:\n{}",
        stderr_text(&after)
    );
    Ok((attempt_id, root_arg))
}

/// #8766: the refusal an attempt recorded embeds a `--phase before` recipe.
/// When the repair gate refuses a new start, status projects the refusal
/// without that recipe (control: with the gap still open it keeps it).
#[test]
fn recorded_refusal_text_drops_the_start_recipe_when_the_gate_refuses() -> Result<(), String> {
    let refusal_reason = |fixture: &Fixture, root_arg: &str| -> Result<String, String> {
        let status = run_ripr(&fixture.root, &["status", "--root", root_arg, "--json"])?;
        let doc: serde_json::Value =
            serde_json::from_str(&stdout_text(&status)).map_err(|e| e.to_string())?;
        doc["repair_attempts"][0]["last_after_refusal"]["reason"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("no recorded refusal reason: {doc}"))
    };

    let open = Fixture::boundary("facade-refusal-open")?;
    let (_, open_arg) = attempt_refused_by_stray_file(&open, FIXTURE_OFF_BOUNDARY_TEST)?;
    let open_reason = refusal_reason(&open, &open_arg)?;
    assert!(
        open_reason.contains("--phase before"),
        "control: an admitted seam keeps the recorded recipe: {open_reason}"
    );

    let gripped = Fixture::boundary("facade-refusal-gripped")?;
    let (_, gripped_arg) = attempt_refused_by_stray_file(&gripped, FIXTURE_BOUNDARY_TEST)?;
    let gripped_reason = refusal_reason(&gripped, &gripped_arg)?;
    assert!(
        !gripped_reason.contains("--phase before")
            && gripped_reason.contains("a new attempt is not offered"),
        "a refused seam must not keep the recorded start recipe: {gripped_reason}"
    );
    Ok(())
}

/// #8766: the diverged-head recovery keeps its reset route and drops the
/// new-attempt route when the repair gate refuses a new start; the status
/// next command keeps the recovery (reset, then the after phase).
#[test]
fn diverged_head_recovery_drops_only_the_restart_when_the_gate_refuses() -> Result<(), String> {
    let amended_status =
        |fixture: &Fixture, test: &str| -> Result<(String, serde_json::Value), String> {
            let root = &fixture.root;
            let root_arg = root.to_string_lossy().into_owned();
            let before = run_ripr(
                root,
                &[
                    "agent",
                    "repair",
                    "--root",
                    &root_arg,
                    "--seam-id",
                    FIXTURE_SEAM,
                    "--phase",
                    "before",
                ],
            )?;
            assert_exit(&before, 0, "advanced before phase");
            let attempt_id = attempt_id_from_before(&before)?;
            let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
                .map_err(|error| format!("read pricing tests: {error}"))?;
            std::fs::write(root.join("tests/pricing.rs"), format!("{pricing}{test}"))
                .map_err(|error| format!("write focused edit: {error}"))?;
            run_git(
                root,
                &[
                    "-c",
                    "user.name=RIPR test",
                    "-c",
                    "user.email=ripr@example.invalid",
                    "commit",
                    "-a",
                    "--amend",
                    "--allow-empty",
                    "--no-edit",
                ],
            )?;
            let status = run_ripr(
                root,
                &[
                    "status",
                    "--root",
                    &root_arg,
                    "--attempt",
                    &attempt_id,
                    "--json",
                ],
            )?;
            let doc: serde_json::Value =
                serde_json::from_str(&stdout_text(&status)).map_err(|e| e.to_string())?;
            Ok((attempt_id, doc))
        };

    let open = Fixture::boundary("facade-diverged-open")?;
    let (_, doc) = amended_status(&open, FIXTURE_OFF_BOUNDARY_TEST)?;
    let recovery = &doc["attempt"]["diverged_recovery"];
    assert!(
        recovery["reset"].is_string()
            && recovery["restart"]
                .as_str()
                .is_some_and(|restart| restart.contains("--phase before")),
        "control: an admitted seam keeps both recovery routes: {doc}"
    );

    let gripped = Fixture::boundary("facade-diverged-gripped")?;
    let (attempt_id, doc) = amended_status(&gripped, FIXTURE_BOUNDARY_TEST)?;
    let recovery = &doc["attempt"]["diverged_recovery"];
    assert!(
        recovery["reset"].as_str().is_some_and(
            |reset| reset.contains("git reset --soft") && reset.contains("--phase after")
        ),
        "the reset route is kept: {doc}"
    );
    assert!(
        recovery["restart"].is_null(),
        "the new-attempt route is withheld: {doc}"
    );
    assert!(
        !doc.to_string().contains("--phase before"),
        "no start is printed anywhere in the attempt status: {doc}"
    );
    let next = &doc["next_action"];
    assert!(
        next["command"].as_str().is_some_and(
            |command| command.contains(&attempt_id) && command.contains("--phase after")
        ),
        "the recovery route stays the next action: {doc}"
    );
    Ok(())
}

/// #8766: `ripr continue` runs the after phase in process, and the recovery
/// narration of a refused after phase names a `--phase before` attempt. When
/// the repair gate refuses a new start, that recipe is not printed (control:
/// with the gap still open the narration keeps it).
#[test]
fn continue_after_phase_narration_drops_the_start_recipe_when_the_gate_refuses()
-> Result<(), String> {
    let narration = |label: &str, test: &str| -> Result<String, String> {
        let fixture = Fixture::boundary(label)?;
        let root = &fixture.root;
        let root_arg = root.to_string_lossy().into_owned();
        let before = run_ripr(
            root,
            &[
                "agent",
                "repair",
                "--root",
                &root_arg,
                "--seam-id",
                FIXTURE_SEAM,
                "--phase",
                "before",
            ],
        )?;
        assert_exit(&before, 0, "advanced before phase");
        let attempt_id = attempt_id_from_before(&before)?;
        let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
            .map_err(|error| format!("read pricing tests: {error}"))?;
        std::fs::write(root.join("tests/pricing.rs"), format!("{pricing}{test}"))
            .map_err(|error| format!("write focused edit: {error}"))?;
        std::fs::write(root.join("stray.txt"), "outside the edit cage\n")
            .map_err(|error| format!("write stray file: {error}"))?;
        let cont = run_ripr(
            root,
            &["continue", "--attempt", &attempt_id, "--root", &root_arg],
        )?;
        assert!(
            !cont.status.success(),
            "precondition: the stray file must violate the edit cage"
        );
        Ok(stderr_text(&cont))
    };

    let open = narration("facade-continue-open", FIXTURE_OFF_BOUNDARY_TEST)?;
    assert!(
        open.contains("--phase before"),
        "control: an admitted seam keeps the recovery recipe:\n{open}"
    );
    let gripped = narration("facade-continue-gripped", FIXTURE_BOUNDARY_TEST)?;
    assert!(
        !gripped.contains("--phase before") && gripped.contains("a new attempt is not offered"),
        "continue printed a start the same build refuses:\n{gripped}"
    );
    Ok(())
}

/// #8766 control: with no attempt at all and an eligible seam the auto
/// selector picks, the picked seam passes the shared gate and bare `continue`
/// still offers `ripr repair`.
#[test]
fn bare_continue_still_offers_ripr_repair_for_an_admitted_picked_seam() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-continue-picked")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let bare = run_ripr(root, &["continue", "--root", &root_arg])?;
    assert_exit(&bare, 3, "bare continue with nothing to continue");
    assert_refusal_code(&bare, "no_current_attempt", "not_started", "bare continue");
    let text = stderr_text(&bare);
    assert!(
        text.contains("start with `ripr repair --root"),
        "an admitted picked seam keeps the `ripr repair` start:\n{text}"
    );
    Ok(())
}

/// Negative control for #8766: while the repair gate still admits the seam
/// (the focused edit missed the boundary, so the gap stays open), `status`
/// keeps its restart command and prints no by-hand note.
#[test]
fn status_keeps_the_restart_when_the_repair_gate_admits_the_seam() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-kept-restart")?;
    let (_attempt_id, root_arg) = attempt_with_focused_edit(&fixture, FIXTURE_OFF_BOUNDARY_TEST)?;
    let root = &fixture.root;
    let status = run_ripr(root, &["status", "--root", &root_arg])?;
    let text = stdout_text(&status);
    assert!(
        text.contains("--phase before") && !text.contains("by hand"),
        "an admitted seam keeps its restart command:\n{text}"
    );
    Ok(())
}

// Trust-bound exclusion is demonstrated beside the selector
// (`app::task_first::tests::implicit_continue_skips_trust_bound_attempts`),
// not here: the attempt commitment forbids staging a binding by editing
// a manifest, and the full trust ceremony belongs to the binding
// authority's own suite (`python_repair_attempt.rs`).

#[path = "task_first_facade/inspection_cache_disclosure.rs"]
mod inspection_cache_disclosure;

/// #8872 review: the advanced `agent repair --phase before` spelling binds a
/// member-relative `file:line` selector to the invocation directory before
/// subject translation, so `quiet` never publishes an attempt at the sibling's
/// `gap/src/lib.rs:2`; the owning member still can.
#[cfg(unix)]
#[test]
fn advanced_agent_repair_member_selector_must_not_target_sibling() -> Result<(), String> {
    let fixture = Fixture::dir("advanced-member-selector")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let quiet = outer.join("quiet");
    let gap = outer.join("gap");
    for member in [&quiet, &gap] {
        std::fs::create_dir_all(member.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(member.join("tests")).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"quiet\", \"gap\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(gap.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(gap.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(gap.join("tests/pricing.rs"), FIXTURE_WEAK_TEST).map_err(|e| e.to_string())?;
    std::fs::write(
        quiet.join("Cargo.toml"),
        "[package]\nname = \"quiet_member\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        quiet.join("src/lib.rs"),
        "pub const NAME: &str = \"quiet\";\n\n\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "quiet", "gap"])?;
    git_commit(&outer, "two member selector fixture")?;
    let gap_before = tree_snapshot(&gap)?;
    let args = [
        "agent",
        "repair",
        "--phase",
        "before",
        "--seam-id",
        "src/lib.rs:2",
    ];

    let refused = run_ripr(&quiet, &args)?;
    assert_ne!(refused.status.code(), Some(0), "{}", stderr_text(&refused));
    assert!(
        attempt_ids(&outer).is_empty(),
        "no sibling attempt may be published"
    );
    assert_eq!(tree_snapshot(&gap)?, gap_before, "source files unchanged");

    // Positive control: the same selector typed from the member that owns it.
    let owned = run_ripr(&gap, &args)?;
    assert_exit(&owned, 0, "advanced repair from the owning member");
    assert_eq!(attempt_ids(&outer).len(), 1);
    Ok(())
}

/// #8872 review: an unresolved `rerun --changed-test` stays RIPR-SPEC-0123's
/// named limitation from a member directory, identical to the explicit-root
/// control, and `--json` keeps one parseable `ripr-targeted-rerun-v1` document.
#[cfg(unix)]
#[test]
fn member_rerun_missing_selector_matches_the_explicit_root_json_report() -> Result<(), String> {
    let fixture = Fixture::dir("member-rerun-missing-json")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("pkg");
    std::fs::create_dir_all(member.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(member.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(member.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "pkg"])?;
    git_commit(&outer, "missing test selector fixture")?;
    let root_arg = outer.to_string_lossy().into_owned();
    let selector = ["rerun", "--changed-test", "tests/missing.rs", "--json"];
    let explicit = run_ripr(&member, &[&selector[..], &["--root", &root_arg]].concat())?;
    let implicit = run_ripr(&member, &selector)?;
    for (label, output) in [("explicit", &explicit), ("implicit", &implicit)] {
        assert_exit(output, 0, label);
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("{label} stdout must be one JSON document: {e}"))?;
        assert_eq!(
            report["schema_version"], "ripr-targeted-rerun-v1",
            "{label}"
        );
        assert_eq!(report["state"], "limited", "{label}");
        assert!(
            stdout_text(output).contains("changed_test_unresolved")
                && stdout_text(output).contains("tests/missing.rs"),
            "{label}: {}",
            stdout_text(output)
        );
    }
    Ok(())
}

/// #8872 review: with `--diff`, a member-relative `file:line` whose file the
/// working tree no longer has is anchored to the invocation directory, so it
/// cannot suffix-match a sibling member's finding; with the file present the
/// owning member's own finding is explained.
#[cfg(unix)]
#[test]
fn member_explain_diff_replay_selector_never_reaches_a_sibling_finding() -> Result<(), String> {
    let fixture = Fixture::dir("member-explain-replay")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("pkg");
    let other = outer.join("other");
    for (dir, name) in [(&member, "boundary_gap_fixture"), (&other, "other_fixture")] {
        std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(dir.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\", \"other\"]\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "pkg", "other"])?;
    git_commit(&outer, "two member replay fixture")?;
    weaken_boundary_predicate(&member)?;
    weaken_boundary_predicate(&other)?;
    let sibling_only = run_git(&outer, &["diff", "--", "other"])?;
    let both = run_git(&outer, &["diff"])?;
    let sibling_patch = outer.join("sibling.patch");
    let both_patch = outer.join("both.patch");
    std::fs::write(&sibling_patch, sibling_only).map_err(|e| e.to_string())?;
    std::fs::write(&both_patch, both).map_err(|e| e.to_string())?;
    // The working tree no longer has the member's file the patch edits.
    std::fs::remove_file(member.join("src/lib.rs")).map_err(|e| e.to_string())?;
    let sibling_arg = sibling_patch.to_string_lossy().into_owned();
    let both_arg = both_patch.to_string_lossy().into_owned();

    let negative = run_ripr(
        &member,
        &["explain", "--diff", &sibling_arg, "src/lib.rs:2"],
    )?;
    assert!(
        !stdout_text(&negative).contains("other/src/lib.rs"),
        "a member selector must not explain the sibling's finding:\n{}",
        stdout_text(&negative)
    );
    assert_ne!(
        negative.status.code(),
        Some(0),
        "{}",
        stderr_text(&negative)
    );

    // A selector already typed workspace-relative is not prefixed twice.
    let relative = run_ripr(
        &member,
        &["explain", "--diff", &sibling_arg, "pkg/src/lib.rs:2"],
    )?;
    assert_ne!(
        relative.status.code(),
        Some(0),
        "{}",
        stderr_text(&relative)
    );
    assert!(
        stderr_text(&relative).contains("no finding matched \"pkg/src/lib.rs:2\""),
        "{}",
        stderr_text(&relative)
    );

    // `./` is normalized before the prefix check.
    let dotted = run_ripr(
        &member,
        &["explain", "--diff", &sibling_arg, "./pkg/src/lib.rs:2"],
    )?;
    assert_ne!(dotted.status.code(), Some(0), "{}", stderr_text(&dotted));
    assert!(
        stderr_text(&dotted).contains("no finding matched \"pkg/src/lib.rs:2\""),
        "{}",
        stderr_text(&dotted)
    );

    // Positive control: with the member's file back, the same selector explains
    // the member's own finding, never the sibling's.
    std::fs::write(member.join("src/lib.rs"), FIXTURE_LIB.replace(">=", ">"))
        .map_err(|e| e.to_string())?;
    let positive = run_ripr(&member, &["explain", "--diff", &both_arg, "src/lib.rs:2"])?;
    assert_exit(&positive, 0, "selector in the owning member");
    assert!(
        stdout_text(&positive).contains("pkg/src/lib.rs:2")
            && !stdout_text(&positive).contains("other/src/lib.rs"),
        "{}",
        stdout_text(&positive)
    );
    Ok(())
}

/// #8872 review: a member-relative `agent repair --seam-id` naming no file is
/// refused with exit 2 on both the before-phase route (driven from `cli::run`)
/// and the dispatched route, and publishes no attempt.
#[cfg(unix)]
#[test]
fn advanced_agent_repair_unbindable_selector_exits_2_on_both_routes() -> Result<(), String> {
    let fixture = Fixture::dir("advanced-unbindable-selector")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("pkg");
    std::fs::create_dir_all(member.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(member.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(member.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "pkg"])?;
    git_commit(&outer, "unbindable selector fixture")?;
    for phase in ["before", "after"] {
        let output = run_ripr(
            &member,
            &[
                "agent",
                "repair",
                "--phase",
                phase,
                "--seam-id",
                "src/nope.rs:2",
            ],
        )?;
        assert_exit(&output, 2, &format!("{phase} phase unbindable selector"));
        assert!(
            stderr_text(&output).contains("names no file under the invocation directory"),
            "{phase}:\n{}",
            stderr_text(&output)
        );
        assert!(attempt_ids(&outer).is_empty(), "{phase}: no attempt");
    }
    Ok(())
}

/// #8872 review: the shared `file:line` matcher accepts path suffixes, so a
/// selector bound to `pkg/src/lib.rs` would also match a workspace-root
/// package's `src/lib.rs` at the same line. Such a selector is refused for
/// `repair`, `agent repair` and `explain` whether the root package has the
/// only gap or both packages do, and nothing is published.
#[cfg(unix)]
#[test]
fn member_selector_shadowed_by_a_root_package_file_is_refused() -> Result<(), String> {
    for member_has_gap in [false, true] {
        let fixture = Fixture::dir("member-selector-root-shadow")?;
        let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
        let member = outer.join("pkg");
        for dir in [&outer, &member] {
            std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
        }
        // Root package (with the workspace) and one member, same src/lib.rs.
        std::fs::write(
            outer.join("Cargo.toml"),
            format!("{FIXTURE_CARGO_TOML}\n[workspace]\nmembers = [\"pkg\"]\n"),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(outer.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
        std::fs::write(outer.join("tests/pricing.rs"), FIXTURE_WEAK_TEST)
            .map_err(|e| e.to_string())?;
        std::fs::write(
            member.join("Cargo.toml"),
            "[package]\nname = \"member_pkg\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|e| e.to_string())?;
        let member_lib = if member_has_gap {
            FIXTURE_LIB
        } else {
            "pub const NAME: &str = \"member\";\n\n\n"
        };
        std::fs::write(member.join("src/lib.rs"), member_lib).map_err(|e| e.to_string())?;
        init_repo(&outer)?;
        run_git(&outer, &["add", "."])?;
        git_commit(&outer, "root and member share src/lib.rs")?;
        if member_has_gap {
            weaken_boundary_predicate(&member)?;
        }
        weaken_boundary_predicate(&outer)?;

        for args in [
            &["repair", "src/lib.rs:2"][..],
            &[
                "agent",
                "repair",
                "--phase",
                "before",
                "--seam-id",
                "src/lib.rs:2",
            ][..],
            &["explain", "--worktree", "src/lib.rs:2"][..],
        ] {
            let output = run_ripr(&member, args)?;
            let label = format!("member_has_gap={member_has_gap} {args:?}");
            assert_ne!(output.status.code(), Some(0), "{label}");
            assert!(
                stderr_text(&output).contains("also matches the workspace-root file"),
                "{label}:\n{}",
                stderr_text(&output)
            );
            assert!(
                !stdout_text(&output).contains("src/lib.rs:2"),
                "{label} must not explain either file:\n{}",
                stdout_text(&output)
            );
            assert!(attempt_ids(&outer).is_empty(), "{label}: no attempt");
        }
        // Control: `--root .` analyzes the member alone and is not refused as shadowed.
        let pinned = run_ripr(
            &member,
            &["explain", "--worktree", "src/lib.rs:2", "--root", "."],
        )?;
        assert!(
            !stderr_text(&pinned).contains("also matches the workspace-root file"),
            "{}",
            stderr_text(&pinned)
        );
        if member_has_gap {
            assert_exit(&pinned, 0, "`--root .` explains the member's own finding");
            assert!(
                stdout_text(&pinned).contains("src/lib.rs:2")
                    && !stdout_text(&pinned).contains("pkg/"),
                "{}",
                stdout_text(&pinned)
            );
        } else {
            assert_ne!(pinned.status.code(), Some(0), "member has no finding");
        }
    }
    Ok(())
}

/// #8872 review: the `--diff` replay arm re-anchors a selector whose file the
/// working tree lacks; it must still refuse when a proper suffix of the
/// anchored path names a real root file (`crates/pkg/src/lib.rs` vs the root
/// package directory `pkg/src/lib.rs`).
#[cfg(unix)]
#[test]
fn member_explain_replay_anchor_shadowed_by_a_root_directory_is_refused() -> Result<(), String> {
    let fixture = Fixture::dir("member-replay-shadow")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("crates/pkg");
    let shadow = outer.join("pkg");
    for (dir, name) in [(&member, "member_pkg"), (&shadow, "shadow_pkg")] {
        std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(dir.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/pkg\", \"pkg\"]\n",
    )
    .map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "."])?;
    git_commit(&outer, "member and root directory share a suffix")?;
    weaken_boundary_predicate(&member)?;
    weaken_boundary_predicate(&shadow)?;
    let patch = outer.join("both.patch");
    std::fs::write(&patch, run_git(&outer, &["diff"])?).map_err(|e| e.to_string())?;
    std::fs::remove_file(member.join("src/lib.rs")).map_err(|e| e.to_string())?;
    let patch_arg = patch.to_string_lossy().into_owned();
    let output = run_ripr(&member, &["explain", "--diff", &patch_arg, "src/lib.rs:2"])?;
    assert_ne!(output.status.code(), Some(0), "{}", stderr_text(&output));
    assert!(
        stderr_text(&output).contains("also matches the workspace-root file"),
        "{}",
        stderr_text(&output)
    );
    assert!(
        !stdout_text(&output).contains("pkg/src/lib.rs"),
        "{}",
        stdout_text(&output)
    );
    Ok(())
}

/// #8902: the artifact-consuming agent commands resolve the implicit root from
/// a workspace member directory like `check` (stderr disclosure, `--root .`
/// opt-out), so the loop `agent start` began under the workspace `target/ripr`
/// is read from there, and existing member-relative input files bind to the
/// directory they were typed in even when a sibling member collides.
#[cfg(unix)]
#[test]
fn member_directory_agent_artifact_commands_use_the_resolved_workspace_root() -> Result<(), String>
{
    let fixture = Fixture::dir("facade-member-agent-artifacts")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("pkg");
    let other = outer.join("other");
    for dir in [&member, &other] {
        std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(member.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        outer.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\", \"other\"]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(member.join("Cargo.toml"), FIXTURE_CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(member.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(member.join("tests/pricing.rs"), FIXTURE_WEAK_TEST)
        .map_err(|e| e.to_string())?;
    // A colliding sibling `src/lib.rs`: only the invocation-directory binding
    // selects pkg's file for the member-relative inputs below.
    std::fs::write(
        other.join("Cargo.toml"),
        "[package]\nname = \"other_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(other.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "Cargo.toml", "pkg", "other"])?;
    git_commit(&outer, "member artifact fixture")?;
    let disclosure = format!("ripr: resolved workspace root to {} ", outer.display());
    let json_stdout = |label: &str, output: &Output| -> Result<serde_json::Value, String> {
        serde_json::from_str(&stdout_text(output)).map_err(|e| {
            format!(
                "{label} stdout must be JSON: {e}\nstdout:\n{}\nstderr:\n{}",
                stdout_text(output),
                stderr_text(output)
            )
        })
    };

    // A member-relative `--files` binds to pkg even though `other` collides.
    let brief = run_ripr(
        &member,
        &["agent", "brief", "--files", "src/lib.rs", "--json"],
    )?;
    assert_exit(&brief, 0, "agent brief --files from a member directory");
    assert!(
        stderr_text(&brief).contains(&disclosure),
        "{}",
        stderr_text(&brief)
    );
    let brief_json = json_stdout("agent brief --files", &brief)?;
    assert_eq!(brief_json["root"], outer.to_string_lossy().as_ref());
    assert_eq!(brief_json["scope"], "working_set");
    // The only warning is the disclosure that the tail `if`/`else` branch values
    // (`pkg/src/lib.rs:3` and `:5`, strongly gripped `return_value` seams,
    // #14385) are configured off; binding adds none.
    let warnings = brief_json["warnings"].as_array().ok_or("no warnings")?;
    assert!(
        warnings.len() == 1
            && warnings
                .iter()
                .all(|warning| warning.as_str().is_some_and(|text| {
                    text.contains(" at pkg/src/lib.rs:3, ")
                        && text.contains(" at pkg/src/lib.rs:5 ")
                        && text.contains("configured off for strongly_gripped seams")
                })),
        "unexpected brief warnings: {warnings:?}"
    );
    let seams = brief_json["top_seams"].as_array().ok_or("no top_seams")?;
    assert!(
        !seams.is_empty() && seams.iter().all(|seam| seam["file"] == "pkg/src/lib.rs"),
        "the member-relative file must bind to pkg:\n{brief_json}"
    );
    let seam_id = seams[0]["seam_id"]
        .as_str()
        .ok_or("brief seam has no seam_id")?
        .to_string();

    // The loop's own first step writes the workspace artifacts the siblings read.
    let start = run_ripr(&member, &["agent", "start", "--seam-id", &seam_id])?;
    assert_exit(&start, 0, "agent start from a member directory");
    assert!(
        outer.join("target/ripr/workflow/workflow.json").exists(),
        "agent start must write under the workspace target/ripr"
    );
    for name in ["verify.json", "packet.json", "ledger.json"] {
        std::fs::write(member.join(name), "{}\n").map_err(|e| e.to_string())?;
    }
    std::fs::write(
        member.join("change.diff"),
        "diff --git a/pkg/src/lib.rs b/pkg/src/lib.rs\n--- a/pkg/src/lib.rs\n+++ b/pkg/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if amount > discount_threshold {\n+    if amount >= discount_threshold {\n",
    )
    .map_err(|e| e.to_string())?;

    let commands: Vec<(&str, Vec<&str>)> = vec![
        (
            "agent brief --seam-id",
            vec!["agent", "brief", "--seam-id", &seam_id, "--json"],
        ),
        (
            "agent brief --diff",
            vec!["agent", "brief", "--diff", "change.diff", "--json"],
        ),
        (
            "agent packet",
            vec!["agent", "packet", "--seam-id", &seam_id, "--json"],
        ),
        (
            "agent packet --gap-ledger",
            vec![
                "agent",
                "packet",
                "--gap-ledger",
                "ledger.json",
                "--gap-id",
                "gap:x",
                "--json",
            ],
        ),
        (
            "agent review-summary",
            vec!["agent", "review-summary", "--json"],
        ),
        (
            "agent receipt",
            vec![
                "agent",
                "receipt",
                "--verify-json",
                "verify.json",
                "--seam-id",
                &seam_id,
                "--json",
            ],
        ),
        (
            "agent verify-execute",
            vec![
                "agent",
                "verify-execute",
                "--packet",
                "packet.json",
                "--result-json",
                "target/ripr/result.json",
                "--authorize",
                "--json",
            ],
        ),
        (
            "context",
            vec!["context", "--worktree", "--at", "src/lib.rs:2"],
        ),
    ];
    let mut outputs = std::collections::BTreeMap::new();
    for (label, args) in &commands {
        let output = run_ripr(&member, args)?;
        assert!(
            stderr_text(&output).contains(&disclosure),
            "{label} must disclose the resolved root:\nstdout:\n{}\nstderr:\n{}",
            stdout_text(&output),
            stderr_text(&output)
        );
        assert!(
            !member.join("target/ripr").exists(),
            "{label} must not create a member-local target/ripr"
        );
        outputs.insert(*label, output);
    }

    // Positive reads: each command reaches the workspace state or the
    // member-relative file it was handed, not an empty member directory.
    let diff_brief = json_stdout("agent brief --diff", &outputs["agent brief --diff"])?;
    assert_eq!(diff_brief["root"], outer.to_string_lossy().as_ref());
    assert_eq!(diff_brief["scope"], "working_set");
    assert!(
        diff_brief["top_seams"]
            .as_array()
            .is_some_and(|seams| !seams.is_empty()
                && seams.iter().all(|seam| seam["file"] == "pkg/src/lib.rs")),
        "{diff_brief}"
    );
    let packet = &outputs["agent packet"];
    assert_exit(packet, 0, "agent packet from a member directory");
    let packet_json = json_stdout("agent packet", packet)?;
    assert_eq!(packet_json["packets_total"], 1, "{packet_json}");
    assert_eq!(
        packet_json["packets"][0]["file"], "pkg/src/lib.rs",
        "the packet must come from the workspace-rooted analysis:\n{packet_json}"
    );
    let summary = json_stdout("agent review-summary", &outputs["agent review-summary"])?;
    assert!(
        summary["ci_artifacts"]
            .as_array()
            .ok_or("no ci_artifacts")?
            .iter()
            .any(|artifact| artifact["name"] == "agent_workflow" && artifact["state"] == "present"),
        "review-summary must read the workspace workflow written by agent start:\n{summary}"
    );
    assert!(
        stderr_text(&outputs["agent receipt"]).contains("unsupported schema version"),
        "an existing member-relative verify JSON must bind and reach content validation:\n{}",
        stderr_text(&outputs["agent receipt"])
    );
    assert!(
        stderr_text(&outputs["agent packet --gap-ledger"]).contains("ledger.json is invalid"),
        "--gap-ledger is read as typed from the member directory:\n{}",
        stderr_text(&outputs["agent packet --gap-ledger"])
    );
    let execute = &outputs["agent verify-execute"];
    assert_exit(execute, 3, "agent verify-execute of a bound invalid packet");
    assert!(
        stdout_text(execute).contains("packet schema_version must be 0.5"),
        "an existing member-relative packet must bind and reach packet validation:\n{}",
        stdout_text(execute)
    );

    // Negative control: a packet naming no file is a wrong-root refusal, never
    // a read of some other member's file.
    let missing = run_ripr(
        &member,
        &[
            "agent",
            "verify-execute",
            "--packet",
            "nope.json",
            "--result-json",
            "target/ripr/result.json",
            "--authorize",
            "--json",
        ],
    )?;
    assert!(
        stdout_text(&missing).contains("verification_wrong_root"),
        "{}",
        stdout_text(&missing)
    );

    // Negative control: `--root .` keeps the member directory for every command.
    for (label, args) in &commands {
        let mut pinned = args.clone();
        pinned.extend(["--root", "."]);
        let output = run_ripr(&member, &pinned)?;
        assert!(
            !stderr_text(&output).contains("resolved workspace root"),
            "{label} --root . must keep the member directory:\n{}",
            stderr_text(&output)
        );
    }
    let pinned_summary = run_ripr(
        &member,
        &["agent", "review-summary", "--json", "--root", "."],
    )?;
    assert!(
        json_stdout("pinned review-summary", &pinned_summary)?["ci_artifacts"]
            .as_array()
            .ok_or("no ci_artifacts")?
            .iter()
            .any(|artifact| artifact["name"] == "agent_workflow" && artifact["state"] == "missing"),
        "`--root .` reads the member's own (empty) target/ripr"
    );

    // Positive binding with a colliding sibling: both members carry the same
    // weakened `src/lib.rs`, so only the invocation-directory binding makes
    // the member-relative `context` selector reach pkg's finding.
    weaken_boundary_predicate(&member)?;
    weaken_boundary_predicate(&other)?;
    let context = run_ripr(&member, &["context", "--worktree", "--at", "src/lib.rs:2"])?;
    assert_exit(&context, 0, "context of a member-relative selector");
    assert!(
        stdout_text(&context).contains("pkg/src/lib.rs")
            && !stdout_text(&context).contains("other/src/lib.rs"),
        "context must bind to the invocation directory's file:\n{}",
        stdout_text(&context)
    );
    Ok(())
}

/// #8902: a root-resolution failure of a `--json` artifact command is a
/// post-argv failure, so `agent brief`, `agent packet` and `context` still
/// write the #7331 refusal envelope on stdout, and `agent verify-execute`
/// still answers with its typed disposition, instead of exiting with empty
/// stdout.
#[cfg(unix)]
#[test]
fn member_directory_agent_artifact_root_failure_keeps_the_json_refusal_envelope()
-> Result<(), String> {
    let fixture = Fixture::dir("facade-artifact-root-envelope")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let project = outer.join("proj");
    std::fs::create_dir_all(&project).map_err(|e| e.to_string())?;
    std::fs::write(outer.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|e| e.to_string())?;
    init_repo(&project)?;
    let programs = outer.join("programs");
    std::fs::create_dir_all(&programs).map_err(|e| e.to_string())?;
    // A present, non-executable program is a launch failure, not missing Git.
    std::fs::write(programs.join("git"), "not executable\n").map_err(|e| e.to_string())?;
    let path = programs.to_str().ok_or("fixture PATH is not UTF-8")?;
    for args in [
        &["agent", "brief", "--seam-id", "x", "--json"][..],
        &["agent", "packet", "--seam-id", "x", "--json"][..],
        &["context", "--at", "src/lib.rs:2"][..],
        &[
            "agent",
            "verify-execute",
            "--packet",
            "p.json",
            "--result-json",
            "r.json",
            "--authorize",
            "--json",
        ][..],
    ] {
        let output = run_ripr_env(&project, args, &[("PATH", path), ("RIPR_CACHE_DIR", "")])?;
        assert_ne!(output.status.code(), Some(0), "{args:?}");
        let document: serde_json::Value = serde_json::from_str(&stdout_text(&output))
            .map_err(|e| format!("{args:?} stdout must be a JSON document: {e}"))?;
        assert!(
            document
                .to_string()
                .contains("cannot verify implicit Git root"),
            "{args:?}: {document}"
        );
        // The refusal envelope names its own schema version (the context
        // packet contract is 1.1; the agent artifacts are 0.1).
        if args[0] == "context" {
            assert_eq!(
                document["schema_version"].as_str(),
                Some("1.1"),
                "{document}"
            );
        } else if args[1] != "verify-execute" {
            assert!(
                document["schema_version"].is_string(),
                "{args:?} refusal must carry a schema_version: {document}"
            );
        }
        // brief, packet and context refuse with the root-unusable family;
        // verify-execute answers in its own typed disposition shape.
        if args[0] != "agent" || args[1] != "verify-execute" {
            assert!(
                document.to_string().contains("repository_root_unusable"),
                "{args:?} must refuse with the root-unusable family: {document}"
            );
        }
    }
    Ok(())
}

/// #8902: `context` shares the `explain` selector binding: a member-relative
/// `file:line` is refused when a workspace-root file with the same path suffix
/// exists, and with `--diff` a selector naming no file is anchored to the
/// invocation directory instead of suffix-matching another member.
#[cfg(unix)]
#[test]
fn member_context_selector_shadowed_by_a_root_package_file_is_refused() -> Result<(), String> {
    let fixture = Fixture::dir("member-context-root-shadow")?;
    let outer = fixture.root.canonicalize().map_err(|e| e.to_string())?;
    let member = outer.join("pkg");
    for dir in [&outer, &member] {
        std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        outer.join("Cargo.toml"),
        format!("{FIXTURE_CARGO_TOML}\n[workspace]\nmembers = [\"pkg\"]\n"),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(outer.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    std::fs::write(outer.join("tests/pricing.rs"), FIXTURE_WEAK_TEST).map_err(|e| e.to_string())?;
    std::fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"member_pkg\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(member.join("src/lib.rs"), FIXTURE_LIB).map_err(|e| e.to_string())?;
    init_repo(&outer)?;
    run_git(&outer, &["add", "."])?;
    git_commit(&outer, "root and member share src/lib.rs")?;
    weaken_boundary_predicate(&member)?;
    weaken_boundary_predicate(&outer)?;

    let refused = run_ripr(&member, &["context", "--worktree", "--at", "src/lib.rs:2"])?;
    assert_ne!(refused.status.code(), Some(0), "{}", stderr_text(&refused));
    assert!(
        stderr_text(&refused).contains("also matches the workspace-root file"),
        "{}",
        stderr_text(&refused)
    );
    // The binding failure keeps the JSON refusal envelope on stdout (no packet).
    let envelope: serde_json::Value = serde_json::from_str(&stdout_text(&refused))
        .map_err(|e| format!("shadowed context selector must emit a JSON refusal: {e}"))?;
    assert_eq!(
        envelope["schema_version"].as_str(),
        Some("1.1"),
        "{envelope}"
    );
    assert!(
        envelope
            .to_string()
            .contains("also matches the workspace-root file"),
        "{envelope}"
    );
    assert!(
        envelope.get("selected").is_none() && envelope.get("finding").is_none(),
        "must not emit a packet for either file:\n{envelope}"
    );
    // Control: `--root .` analyzes the member alone and is not refused.
    let pinned = run_ripr(
        &member,
        &[
            "context",
            "--worktree",
            "--at",
            "src/lib.rs:2",
            "--root",
            ".",
        ],
    )?;
    assert_exit(&pinned, 0, "`--root .` context of the member's own finding");

    // Replay anchoring: a selector naming no working-tree file is anchored to
    // the invocation directory, so the miss names `pkg/gone.rs:2`.
    std::fs::write(
        member.join("change.diff"),
        "diff --git a/pkg/src/lib.rs b/pkg/src/lib.rs\n--- a/pkg/src/lib.rs\n+++ b/pkg/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if amount >= discount_threshold {\n+    if amount > discount_threshold {\n",
    )
    .map_err(|e| e.to_string())?;
    let replay = run_ripr(
        &member,
        &["context", "--diff", "change.diff", "--at", "gone.rs:2"],
    )?;
    assert_ne!(replay.status.code(), Some(0));
    assert!(
        stderr_text(&replay).contains("pkg/gone.rs:2"),
        "the replay selector must be anchored to the invocation directory:\n{}",
        stderr_text(&replay)
    );
    Ok(())
}

#[path = "task_first_facade/brief_diff_status.rs"]
mod brief_diff_status;
#[path = "task_first_facade/field_snapshot.rs"]
mod field_snapshot;
#[path = "task_first_facade/no_tests_layout_stub_route.rs"]
mod no_tests_layout_stub_route;
#[path = "task_first_facade/panic_marker.rs"]
mod panic_marker;

/// #11598: `--quiet` (and `RIPR_QUIET`) on `repair` / `continue` drop the
/// phase narration and `wrote <path>` lines but never the results (attempt
/// id, next command) or refusal prose; `status` accepts the flag.
#[test]
fn quiet_drops_narration_and_keeps_results_and_refusals() -> Result<(), String> {
    let loud = Fixture::boundary("facade-quiet-loud")?;
    let quiet = Fixture::boundary("facade-quiet-quiet")?;
    let loud_arg = loud.root.to_string_lossy().into_owned();
    let quiet_arg = quiet.root.to_string_lossy().into_owned();

    let loud_start = run_ripr_env(
        &loud.root,
        &["repair", FIXTURE_SEAM, "--root", &loud_arg],
        &[("RIPR_QUIET", "0")],
    )?;
    assert_exit(&loud_start, 0, "loud repair start");
    let loud_err = stderr_text(&loud_start);
    assert!(
        loud_err.contains("ripr: wrote ")
            && loud_err.contains("ripr: agent repair --phase before for seam"),
        "control: the loud start narrates and reports written files:\n{loud_err}"
    );

    let quiet_start = run_ripr_env(
        &quiet.root,
        &["repair", FIXTURE_SEAM, "--root", &quiet_arg, "--quiet"],
        &[("RIPR_QUIET", "0")],
    )?;
    assert_exit(&quiet_start, 0, "quiet repair start");
    let quiet_err = stderr_text(&quiet_start);
    for dropped in ["ripr: wrote ", "agent repair --phase before for seam"] {
        assert!(
            !quiet_err.contains(dropped),
            "--quiet must drop `{dropped}`:\n{quiet_err}"
        );
    }
    // #13803: the result (attempt id and next command) is the stdout
    // `Next, after the test edit:` line, which quiet never drops.
    let quiet_next = printed_before_next_command(&quiet_start)?;
    assert!(
        quiet_next.starts_with("ripr continue ") && quiet_next.contains("--attempt "),
        "--quiet must keep the next command:\n{quiet_next}"
    );
    assert!(
        !stdout_text(&quiet_start).is_empty(),
        "--quiet leaves the stdout card in place"
    );
    assert_eq!(attempt_ids(&quiet.root).len(), 1, "one attempt started");

    // A refused continue: refusal prose is identical in kind, only the
    // phase narration is gone.
    let loud_refusal = run_ripr_env(
        &loud.root,
        &["continue", "--root", &loud_arg],
        &[("RIPR_QUIET", "0")],
    )?;
    assert_exit(&loud_refusal, 3, "loud continue before the edit");
    assert!(
        stderr_text(&loud_refusal).contains("consuming attempt manifest"),
        "control: loud continue narrates:\n{}",
        stderr_text(&loud_refusal)
    );
    // Oracle: the quiet refusal stderr equals the loud one once only the
    // suppressed phase narration is removed (roots and attempt ids differ per
    // workspace, so both are normalized).
    let loud_normalized = normalize_refusal_stderr(&stderr_text(&loud_refusal), &loud_arg, true);
    // Each variant refuses at the same ordinal as the loud control (the first
    // refusal of a fresh attempt): the retry-budget line only prints from the
    // second refusal of one attempt, so reusing one attempt would differ for a
    // reason unrelated to quiet mode.
    let env_quiet = Fixture::boundary("facade-quiet-env")?;
    let env_arg = env_quiet.root.to_string_lossy().into_owned();
    let env_start = run_ripr_env(
        &env_quiet.root,
        &["repair", FIXTURE_SEAM, "--root", &env_arg, "--quiet"],
        &[("RIPR_QUIET", "0")],
    )?;
    assert_exit(&env_start, 0, "env-quiet fixture repair start");
    for (label, root_arg, output) in [
        (
            "--quiet",
            quiet_arg.as_str(),
            run_ripr_env(
                &quiet.root,
                &["continue", "--root", &quiet_arg, "--quiet"],
                &[("RIPR_QUIET", "0")],
            )?,
        ),
        (
            "RIPR_QUIET=1",
            env_arg.as_str(),
            run_ripr_env(
                &env_quiet.root,
                &["continue", "--root", &env_arg],
                &[("RIPR_QUIET", "1")],
            )?,
        ),
    ] {
        assert_exit(&output, 3, &format!("{label} continue before the edit"));
        let stderr = stderr_text(&output);
        for dropped in [
            "consuming attempt manifest",
            "agent repair --phase after for attempt",
        ] {
            assert!(
                !stderr.contains(dropped),
                "{label} must drop `{dropped}`:\n{stderr}"
            );
        }
        for kept in ["still awaits the focused test edit", "to recover:"] {
            assert!(
                stderr.contains(kept),
                "{label} must keep refusal prose `{kept}`:\n{stderr}"
            );
        }
        assert_refusal_stderr_has_prefix(&stderr);
        assert_eq!(
            normalize_refusal_stderr(&stderr, root_arg, false),
            loud_normalized,
            "{label} must differ from loud only by the dropped narration:\n{stderr}"
        );
    }

    let status = run_ripr(&quiet.root, &["status", "--root", &quiet_arg, "--quiet"])?;
    assert_exit(&status, 0, "status accepts --quiet");
    let plain = run_ripr(&quiet.root, &["status", "--root", &quiet_arg])?;
    assert_eq!(
        stdout_text(&status),
        stdout_text(&plain),
        "status --quiet changes nothing"
    );
    Ok(())
}

/// Replaces the workspace root and attempt ids with placeholders and, for the
/// loud control only, drops the phase narration `--quiet` suppresses.
fn normalize_refusal_stderr(stderr: &str, root_arg: &str, drop_narration: bool) -> Vec<String> {
    stderr
        .lines()
        .filter(|line| {
            !(drop_narration
                && (line.starts_with("ripr: consuming attempt manifest")
                    || line.starts_with("ripr: agent repair --phase after for attempt")))
        })
        .map(|line| {
            // `ripr` prints the root with forward slashes, so on Windows the
            // native spelling alone never matches (#9272).
            let line = line
                .replace(root_arg, "<root>")
                .replace(&root_arg.replace('\\', "/"), "<root>");
            line.split_inclusive(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .map(|word| {
                    let bare =
                        word.trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-'));
                    if bare.starts_with("repair-attempt-") {
                        format!("<attempt>{}", &word[bare.len()..])
                    } else if bare.len() == 7 && bare.bytes().all(|b| b.is_ascii_hexdigit()) {
                        // The fixture repos commit at different times, so the
                        // short HEAD hash differs between workspaces.
                        format!("<head>{}", &word[bare.len()..])
                    } else {
                        word.to_string()
                    }
                })
                .collect::<String>()
        })
        .collect()
}

fn assert_refusal_stderr_has_prefix(stderr: &str) {
    assert!(
        stderr.lines().any(|line| line.starts_with("ripr: ")),
        "refusal prose keeps the `ripr:` prefix:\n{stderr}"
    );
}

/// #13382: genuine after-phase states own the card's next step.
#[test]
fn repair_loop_projection_tracks_real_attempt_states() -> Result<(), String> {
    for terminal in [false, true] {
        let fixture = Fixture::boundary("repair-loop-projection")?;
        let root = &fixture.root;
        run_git(root, &["checkout", "-b", "repair-loop-change"])?;
        weaken_boundary_predicate(root)?;
        run_git(root, &["add", "src/lib.rs"])?;
        git_commit(root, "change boundary behavior")?;
        let root_arg = root.to_string_lossy().into_owned();
        let start = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
        assert_exit(&start, 0, "start repair-loop fixture");
        let ids = attempt_ids(root);
        assert_eq!(ids.len(), 1);
        let id = &ids[0];
        assert_eq!(read_manifest(root, id)?["state"], "awaiting_edit");
        let text = stdout_text(&start);
        assert!(
            text.contains("Next, after the test edit: ripr continue"),
            "{text}"
        );
        assert!(!text.contains("Next: ripr agent packet"), "{text}");
        let card = run_ripr(
            root,
            &[
                "agent",
                "card",
                "--root",
                &root_arg,
                "--seam-id",
                FIXTURE_SEAM,
                "--json",
            ],
        )?;
        assert_exit(&card, 0, "awaiting card");
        let card: serde_json::Value =
            serde_json::from_slice(&card.stdout).map_err(|e| e.to_string())?;
        let action = card["canonical_next_action"].to_string();
        assert!(
            action.contains("ripr continue") && action.contains(id),
            "{action}"
        );
        assert!(!action.contains("ripr:agent:packet"), "{action}");
        let path = if terminal {
            "src/lib.rs"
        } else {
            "tests/pricing.rs"
        };
        let edit = if terminal {
            format!(
                "{}\n// outside the allowed surface\n",
                FIXTURE_LIB.replace(">=", ">")
            )
        } else {
            format!("{FIXTURE_WEAK_TEST}{FIXTURE_OFF_BOUNDARY_TEST}")
        };
        std::fs::write(root.join(path), edit).map_err(|e| e.to_string())?;
        let after = run_ripr(root, &["continue", "--root", &root_arg, "--attempt", id])?;
        assert_exit(&after, if terminal { 2 } else { 0 }, "real after phase");
        let manifest = read_manifest(root, id)?;
        assert_eq!(
            manifest["state"],
            if terminal {
                "failed"
            } else {
                "ready_to_finish"
            }
        );
        if terminal {
            let reason = manifest["last_after_refusal"]["reason"]
                .as_str()
                .ok_or("missing refusal")?;
            assert!(
                reason.contains("src/lib.rs") && reason.contains("tests/pricing.rs"),
                "{reason}"
            );
            assert!(
                !reason.contains("Src/lib.rs")
                    && !reason.contains("Tests/pricing.rs")
                    && !reason.contains(":."),
                "{reason}"
            );
        } else {
            assert!(stdout_text(&after).contains("Static grip did not improve"));
            assert!(stdout_text(&after).contains("Test run: none recorded"));
        }
        let card = run_ripr(
            root,
            &[
                "agent",
                "card",
                "--root",
                &root_arg,
                "--seam-id",
                FIXTURE_SEAM,
            ],
        )?;
        assert_exit(&card, 0, "ended card on an open gap");
        let text = stdout_text(&card);
        assert!(
            !text.contains("waiting for your test") && !text.contains("Repair in progress"),
            "{text}"
        );
        assert!(
            text.contains("ripr agent status") && text.contains(id),
            "{text}"
        );
        assert!(!text.contains("Next: ripr agent packet"), "{text}");
        if terminal {
            std::fs::write(root.join("src/lib.rs"), FIXTURE_LIB.replace(">=", ">"))
                .map_err(|e| e.to_string())?;
            std::fs::write(
                root.join("tests/pricing.rs"),
                format!("{FIXTURE_WEAK_TEST}\n#[test]\nfn current_boundary() {{ assert_eq!(discounted_total(100,100),100); }}\n"),
            )
            .map_err(|e| e.to_string())?;
            let start = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
            assert_exit(&start, 3, "gripped start is withheld");
            assert!(stderr_text(&start).contains("already check it"));
            let status = run_ripr(
                root,
                &[
                    "agent",
                    "status",
                    "--root",
                    &root_arg,
                    "--attempt",
                    id,
                    "--json",
                ],
            )?;
            assert_exit(&status, 0, "withheld selected status");
            let text = stdout_text(&status);
            assert!(text.contains("a new attempt is not offered"), "{text}");
            assert!(
                !text.contains("start a new attempt with") && !text.contains("--phase before"),
                "{text}"
            );
        }
    }
    Ok(())
}

/// #11600: `ripr status --attempt <bad>` is the façade the caller typed, so its
/// failure names `status`, never the `agent status` spelling of the shared body.
#[test]
fn status_attempt_with_a_malformed_id_names_status_not_agent_status() -> Result<(), String> {
    let root = unique_temp_workspace("status-bad-attempt");
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    init_repo(&root)?;
    let output = run_ripr(&root, &["status", "--attempt", "not-a-repair-attempt-id"])?;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        output.status.code(),
        Some(2),
        "a malformed id could not complete"
    );
    assert!(output.stdout.is_empty(), "stdout stays empty on exit 2");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("status --attempt: repair attempt ID must start with"),
        "{stderr}"
    );
    assert!(!stderr.contains("agent status"), "{stderr}");
    Ok(())
}

#[path = "task_first_facade/brief_line_ranges.rs"]
mod brief_line_ranges;
#[path = "task_first_facade/error_return_probe_id.rs"]
mod error_return_probe_id;
/// #11584: `ripr repair --json` prints the packet envelope with the additive
/// `repair_attempt.attempt_id` on stdout and nothing but that document; a
/// repeated start prints the existing attempt's status document; without
/// `--json` stdout is still the human summary and card.
#[test]
fn repair_json_prints_the_packet_with_the_attempt_id() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-repair-json")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let started = run_ripr(root, &["repair", "--root", &root_arg, "--json"])?;
    assert_exit(&started, 0, "repair --json start");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1, "exactly one attempt must be created");
    let document: serde_json::Value = serde_json::from_slice(&started.stdout)
        .map_err(|error| format!("stdout must be one JSON document: {error}"))?;
    assert_eq!(
        document.pointer("/repair_attempt/attempt_id"),
        Some(&serde_json::Value::String(ids[0].clone())),
        "the packet must carry the started attempt id:\n{document:#}"
    );
    // A repeated start resumes the attempt and prints its typed status.
    let repeated = run_ripr(root, &["repair", "--root", &root_arg, "--json"])?;
    assert_exit(&repeated, 0, "repeated repair --json");
    let status = run_ripr(
        root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &ids[0],
            "--json",
        ],
    )?;
    assert_exit(&status, 0, "status --json of the resumed attempt");
    // #13701: the resumed start carries the same `repair_start_scope` block
    // the first start did (this one-commit fixture has no readable change);
    // apart from it, the document is the attempt's status document.
    let mut repeated_doc: serde_json::Value = serde_json::from_slice(&repeated.stdout)
        .map_err(|error| format!("repeated stdout must be one JSON document: {error}"))?;
    assert_eq!(
        repeated_doc.get("repair_start_scope"),
        document.get("repair_start_scope"),
        "the resumed start must carry the first start's scope block:\n{repeated_doc:#}"
    );
    if let Some(object) = repeated_doc.as_object_mut() {
        object.remove("repair_start_scope");
    }
    let status_doc: serde_json::Value = serde_json::from_slice(&status.stdout)
        .map_err(|error| format!("status stdout must be one JSON document: {error}"))?;
    assert_eq!(
        repeated_doc, status_doc,
        "a resumed --json start must print the attempt's status document"
    );
    assert_eq!(attempt_ids(root), ids, "no second attempt may be created");

    // Negative control: without --json the stdout stays the human document.
    let human_fixture = Fixture::boundary("facade-repair-json-off")?;
    let human_root = &human_fixture.root;
    let human_arg = human_root.to_string_lossy().into_owned();
    let human = run_ripr(human_root, &["repair", "--root", &human_arg])?;
    assert_exit(&human, 0, "repair without --json");
    assert!(
        serde_json::from_slice::<serde_json::Value>(&human.stdout).is_err(),
        "without --json stdout must stay the human summary:\n{}",
        stdout_text(&human)
    );
    assert!(stdout_text(&human).contains("Next, after the test edit"));
    Ok(())
}

/// #11584: `ripr continue --json` prints the after-phase document, and an
/// already-complete attempt prints the same status JSON `ripr status --json`
/// prints.
#[test]
fn continue_json_prints_its_after_phase_document() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-continue-json")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let started = run_ripr(root, &["repair", "--root", &root_arg])?;
    assert_exit(&started, 0, "repair start");
    let ids = attempt_ids(root);
    assert_eq!(ids.len(), 1);
    let pricing = std::fs::read_to_string(root.join("tests/pricing.rs"))
        .map_err(|error| format!("read pricing tests: {error}"))?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{pricing}{FIXTURE_BOUNDARY_TEST}"),
    )
    .map_err(|error| format!("write focused edit: {error}"))?;
    let continued = run_ripr(root, &["continue", "--root", &root_arg, "--json"])?;
    assert_exit(&continued, 0, "continue --json");
    let document: serde_json::Value = serde_json::from_slice(&continued.stdout)
        .map_err(|error| format!("continue --json stdout must be JSON: {error}"))?;
    assert!(document.is_object(), "after-phase document:\n{document:#}");
    assert!(
        stdout_text(&continued).contains(&ids[0]),
        "the after-phase document must name the attempt:\n{}",
        stdout_text(&continued)
    );
    assert_eq!(read_manifest(root, &ids[0])?["state"], "ready_to_finish");

    let status = run_ripr(
        root,
        &[
            "status",
            "--root",
            &root_arg,
            "--attempt",
            &ids[0],
            "--json",
        ],
    )?;
    assert_exit(&status, 0, "status --json");
    let repeated = run_ripr(
        root,
        &[
            "continue",
            "--root",
            &root_arg,
            "--attempt",
            &ids[0],
            "--json",
        ],
    )?;
    assert_exit(&repeated, 0, "repeated continue --json");
    assert_eq!(
        stdout_text(&repeated),
        stdout_text(&status),
        "already-complete --json output must equal the attempt status JSON"
    );
    Ok(())
}

/// #11584: `--json` does not change refusal behavior: a facade refusal keeps
/// its exit code and stderr prose; since #14931 its stdout is the
/// `cli_refusal` document with the reason code. An unknown flag under the
/// explicit `--json` request writes the standalone `cli_refusal` document to
/// stdout (#6834 decision); its exit code 2 and stderr prose are unchanged.
#[test]
fn repair_and_continue_json_keep_refusals_prose_and_usage_errors_cli_refusal() -> Result<(), String>
{
    let fixture = Fixture::empty("facade-json-refusals")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    for argv in [
        vec![
            "repair",
            "--json",
            "--bogus-flag-11584",
            "--root",
            &root_arg,
        ],
        vec![
            "continue",
            "--json",
            "--bogus-flag-11584",
            "--root",
            &root_arg,
        ],
    ] {
        let output = run_ripr(root, &argv)?;
        assert_exit(&output, 2, &format!("usage error {argv:?}"));
        assert!(stderr_text(&output).contains("--bogus-flag-11584"));
        let document: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|error| {
            format!(
                "usage error {argv:?} under --json must print a cli_refusal document: {error}\n{}",
                stdout_text(&output)
            )
        })?;
        assert_eq!(document["schema_version"], "0.1", "{document:#}");
        assert_eq!(document["tool"], "ripr", "{document:#}");
        assert_eq!(document["status"], "refused", "{document:#}");
        assert_eq!(
            document["error"]["code"], "unknown_argument",
            "{document:#}"
        );
        assert_eq!(
            document["error"]["token"], "--bogus-flag-11584",
            "{document:#}"
        );
        assert_eq!(
            document["error"]["next"]["command"],
            format!("ripr {} --help", argv[0]),
            "{document:#}"
        );
        assert_eq!(
            document.as_object().map_or(0, serde_json::Map::len),
            4,
            "the cli_refusal document must stay minimal:\n{document:#}"
        );
    }
    // Negative control: without --json the same usage error keeps stdout empty.
    let prose = run_ripr(root, &["repair", "--bogus-flag-11584", "--root", &root_arg])?;
    assert_exit(&prose, 2, "usage error without --json");
    assert!(
        stdout_text(&prose).is_empty(),
        "usage error without --json must keep stdout empty:\n{}",
        stdout_text(&prose)
    );
    let refused = run_ripr(root, &["repair", "--root", &root_arg, "--json"])?;
    assert_exit(&refused, 3, "repair --json with no eligible gap");
    assert_refusal_code(
        &refused,
        "no_eligible_seam",
        "not_started",
        "no_eligible_seam",
    );
    // #14931: the typed refusal is also the `cli_refusal` document.
    let refused_doc: serde_json::Value = serde_json::from_slice(&refused.stdout)
        .map_err(|error| format!("repair --json refusal stdout: {error}"))?;
    assert_eq!(refused_doc["error"]["code"], "no_eligible_seam");
    let none = run_ripr(root, &["continue", "--root", &root_arg, "--json"])?;
    assert_exit(&none, 3, "continue --json with no attempt");
    let none_doc: serde_json::Value = serde_json::from_slice(&none.stdout)
        .map_err(|error| format!("continue --json refusal stdout: {error}"))?;
    assert_eq!(none_doc["error"]["code"], "no_current_attempt");
    assert!(stderr_text(&none).contains("no current attempt"));
    Ok(())
}

/// #14931: under `--json`, a typed façade refusal that stops before any check
/// writes the `cli_refusal` document with its reason code and disposition;
/// stderr keeps the prose and the `refusal code=` line, and without `--json`
/// stdout stays empty.
/// Unix-only for the marker-free unanchored directory, like the other
/// discovery-gate controls.
#[cfg(unix)]
#[test]
fn typed_facade_refusals_under_json_write_code_and_disposition() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-typed-refusal-json")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let unanchored = Fixture {
        root: marker_free_dir("facade-typed-refusal-unanchored")?,
    };
    let two = Fixture::two_seam("facade-typed-refusal-two-seam")?;
    let two_arg = two.root.to_string_lossy().into_owned();
    let cases: [(&Path, Vec<&str>, &str, &str); 5] = [
        (
            &two.root,
            vec!["repair", "--root", &two_arg],
            "several_eligible_seams",
            "needs_selection",
        ),
        (
            root,
            vec!["continue", "--root", &root_arg],
            "no_current_attempt",
            "not_started",
        ),
        (
            root,
            vec!["repair", "no-such-item", "--root", &root_arg],
            "item_names_no_seam",
            "not_started",
        ),
        // A caller-supplied item shaped like a command never becomes a
        // runnable `next` (the loop asserts `next` is null except for `no_current_attempt`).
        (
            root,
            vec![
                "repair",
                "ripr repair --root . && echo injected | sh",
                "--root",
                &root_arg,
            ],
            "item_names_no_seam",
            "not_started",
        ),
        (
            &unanchored.root,
            vec!["status"],
            "unanchored_root",
            "not_started",
        ),
    ];
    for (cwd, args, code, disposition) in cases {
        let mut json_args = args.clone();
        json_args.push("--json");
        let json = run_ripr(cwd, &json_args)?;
        assert_exit(&json, 3, &format!("{json_args:?}"));
        let document: serde_json::Value =
            serde_json::from_slice(&json.stdout).map_err(|error| {
                format!(
                    "{json_args:?}: stdout must be one JSON document: {error}\n{}",
                    stdout_text(&json)
                )
            })?;
        assert_eq!(document["status"], "refused", "{document:#}");
        assert_eq!(document["error"]["code"], code, "{document:#}");
        assert_eq!(
            document["error"]["disposition"], disposition,
            "{document:#}"
        );
        // #15260: only `no_current_attempt` names its one step, composed from
        // the bound root; every other typed refusal keeps `next` null.
        if code == "no_current_attempt" {
            assert_eq!(
                document["error"]["next"]["command"],
                format!("ripr status --root {root_arg}"),
                "{document:#}"
            );
        } else {
            assert_eq!(
                document["error"].get("next"),
                Some(&serde_json::Value::Null),
                "next must be present and null: {document:#}"
            );
        }
        let message = document["error"]["message"]
            .as_str()
            .filter(|message| !message.trim().is_empty())
            .ok_or_else(|| format!("message must be a nonempty string: {document:#}"))?;
        assert!(!message.contains("refusal code="), "{message}");
        let stderr = stderr_text(&json);
        assert!(
            stderr.contains(message),
            "the document message is the stderr prose:\n{stderr}"
        );
        assert!(
            stderr.contains(&format!(
                "ripr: refusal code={code} disposition={disposition}"
            )),
            "{stderr}"
        );
        // #14980: only a selection refusal carries its choices, and each
        // listed command is the one stderr prints, composed from a seam id.
        let choices = document["error"].get("choices");
        if code == "several_eligible_seams" {
            let choices =
                choices.ok_or_else(|| format!("selection lacks choices: {document:#}"))?;
            let items = choices["items"]
                .as_array()
                .ok_or_else(|| format!("choices.items must be an array: {document:#}"))?;
            assert!(items.len() >= 2, "{document:#}");
            assert_eq!(
                choices["total"].as_u64(),
                Some(items.len() as u64),
                "{document:#}"
            );
            for item in items {
                let command = item["command"].as_str().unwrap_or_default();
                assert!(command.starts_with("ripr repair "), "{item:#}");
                assert!(command.contains(" --root "), "{item:#}");
                assert!(
                    stderr.contains(command),
                    "stderr must print {command}:\n{stderr}"
                );
                let label = item["label"].as_str().unwrap_or_default();
                assert!(!label.trim().is_empty(), "{item:#}");
            }
        } else {
            assert_eq!(choices, None, "{code} carries no choices: {document:#}");
        }
        let plain = run_ripr(cwd, &args)?;
        assert_exit(&plain, 3, &format!("{args:?}"));
        assert!(
            stdout_text(&plain).is_empty(),
            "{args:?}: without --json stdout stays empty:\n{}",
            stdout_text(&plain)
        );
    }
    Ok(())
}

/// #15265: a selected external test file with uncommitted changes (usually
/// the test an earlier repair added) refuses the start up front with the same
/// typed refusal as an uncommitted inline target: exit 3, one `cli_refusal`
/// document under `--json`, no attempt, and a next step naming the file.
#[test]
fn repair_refuses_an_uncommitted_external_test_file_before_starting() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-uncommitted-external-test")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::write(
        root.join("tests/pricing.rs"),
        format!("{FIXTURE_WEAK_TEST}// helper notes kept beside the tests\n"),
    )
    .map_err(|e| e.to_string())?;

    let refused = run_ripr(root, &["repair", "--root", &root_arg, "--json"])?;
    assert_exit(&refused, 3, "repair over an uncommitted external test file");
    assert_refusal_code(
        &refused,
        "start_refused_uncommitted_target",
        "not_started",
        "uncommitted external test file",
    );
    let document: serde_json::Value = serde_json::from_str(&stdout_text(&refused))
        .map_err(|error| format!("stdout must be one cli_refusal document: {error}"))?;
    assert_eq!(document["status"], "refused", "{document:#}");
    assert_eq!(
        document["error"]["code"], "start_refused_uncommitted_target",
        "{document:#}"
    );
    assert_eq!(
        document["error"]["disposition"], "not_started",
        "{document:#}"
    );
    let message = document["error"]["message"]
        .as_str()
        .ok_or("refusal message missing")?;
    assert!(
        message.contains("`tests/pricing.rs` has uncommitted changes")
            && message.contains("commit or stash `tests/pricing.rs`"),
        "the refusal must name the held test file:\n{message}"
    );
    assert!(attempt_ids(root).is_empty(), "no attempt may be created");
    assert!(
        !root.join("target/ripr/workflow/workflow.json").exists(),
        "a refused start writes no workflow artifact"
    );
    assert!(
        message.contains(&format!("ripr repair {FIXTURE_SEAM} --root ")),
        "the facade start reruns the facade:\n{message}"
    );

    // The advanced start with an explicit store reruns that same spelling,
    // so the retried attempt lands in the store the caller chose.
    let store = root.join("chosen-store");
    let store_arg = store.to_string_lossy().into_owned();
    let advanced = run_ripr(
        root,
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--store",
            &store_arg,
            "--seam-id",
            FIXTURE_SEAM,
            "--phase",
            "before",
        ],
    )?;
    let advanced_err = stderr_text(&advanced);
    assert!(
        advanced_err.contains("ripr agent repair --root ")
            && advanced_err.contains(" --store ")
            && advanced_err.contains("chosen-store")
            && advanced_err.contains("--phase before")
            && advanced_err.contains("has uncommitted changes"),
        "the advanced refusal must rerun the advanced start with its store:\n{advanced_err}"
    );
    assert!(attempt_ids(root).is_empty(), "no attempt may be created");

    // Control: once the test file is committed, the same start proceeds.
    run_git(root, &["add", "tests/pricing.rs"])?;
    git_commit(root, "commit the test file edit")?;
    let started = run_ripr(root, &["repair", "--root", &root_arg, "--json"])?;
    assert_exit(&started, 0, "repair over a committed test file");
    assert_eq!(
        attempt_ids(root).len(),
        1,
        "the clean start creates one attempt"
    );
    Ok(())
}

/// #15265: uncommitted production source is a typed not-started start hold
/// too. `ripr repair --json` exits 3 with one `cli_refusal` document coded
/// `start_refused_dirty_premise` and keeps the commit-first prose,
/// instead of an operational exit 2 with empty stdout.
#[test]
fn repair_refuses_uncommitted_source_with_a_typed_json_refusal() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-uncommitted-source")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    std::fs::write(
        root.join("src/lib.rs"),
        format!("{FIXTURE_LIB}// an unrelated note\n"),
    )
    .map_err(|e| e.to_string())?;

    let refused = run_ripr(
        root,
        &["repair", FIXTURE_SEAM, "--root", &root_arg, "--json"],
    )?;
    assert_exit(&refused, 3, "repair over uncommitted production source");
    assert_refusal_code(
        &refused,
        "start_refused_dirty_premise",
        "not_started",
        "uncommitted production source",
    );
    let document: serde_json::Value = serde_json::from_str(&stdout_text(&refused))
        .map_err(|error| format!("stdout must be one cli_refusal document: {error}"))?;
    assert_eq!(document["status"], "refused", "{document:#}");
    assert_eq!(
        document["error"]["code"], "start_refused_dirty_premise",
        "{document:#}"
    );
    assert_eq!(
        document["error"]["disposition"], "not_started",
        "{document:#}"
    );
    let message = document["error"]["message"]
        .as_str()
        .ok_or("refusal message missing")?;
    assert!(
        message.contains("Uncommitted: src/lib.rs")
            && message.contains(&format!("ripr repair {FIXTURE_SEAM} --root ")),
        "the refusal names the file and the facade rerun:\n{message}"
    );
    assert!(attempt_ids(root).is_empty(), "no attempt may be created");
    assert!(
        !root.join("target/ripr/workflow/workflow.json").exists(),
        "a refused start writes no workflow artifact"
    );

    // Control: committing the source lets the same start proceed.
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "commit the source note")?;
    let started = run_ripr(root, &["repair", FIXTURE_SEAM, "--root", &root_arg])?;
    assert_exit(&started, 0, "repair over committed source");
    assert_eq!(
        attempt_ids(root).len(),
        1,
        "the clean start creates one attempt"
    );
    Ok(())
}

/// #15265: the dirty-premise hold also covers the exact premise check, which
/// the git-time preflight leaves test paths to. An uncommitted edit to a test
/// file other than the focused one is outside the allowed edit surface, so
/// the start refuses with the same typed code before writing anything.
#[test]
fn repair_refuses_an_off_target_test_edit_with_the_dirty_premise_code() -> Result<(), String> {
    let fixture = Fixture::boundary("facade-off-target-test-edit")?;
    let root = &fixture.root;
    let root_arg = root.to_string_lossy().into_owned();
    let other = "#[test]\nfn unrelated_smoke() {\n    assert_eq!(1 + 1, 2);\n}\n";
    std::fs::write(root.join("tests/shipping.rs"), other).map_err(|e| e.to_string())?;
    run_git(root, &["add", "tests/shipping.rs"])?;
    git_commit(root, "an unrelated test file")?;
    std::fs::write(
        root.join("tests/shipping.rs"),
        format!("{other}// an unrelated note\n"),
    )
    .map_err(|e| e.to_string())?;

    let refused = run_ripr(
        root,
        &["repair", FIXTURE_SEAM, "--root", &root_arg, "--json"],
    )?;
    assert_exit(&refused, 3, "repair over an off-target test edit");
    assert_refusal_code(
        &refused,
        "start_refused_dirty_premise",
        "not_started",
        "off-target test edit",
    );
    let document: serde_json::Value = serde_json::from_str(&stdout_text(&refused))
        .map_err(|error| format!("stdout must be one cli_refusal document: {error}"))?;
    assert_eq!(
        document["error"]["code"], "start_refused_dirty_premise",
        "{document:#}"
    );
    let message = document["error"]["message"]
        .as_str()
        .ok_or("refusal message missing")?;
    assert!(
        message.contains("tests/shipping.rs"),
        "the refusal names the off-target file:\n{message}"
    );
    assert!(attempt_ids(root).is_empty(), "no attempt may be created");
    assert!(
        !root.join("target/ripr/workflow/workflow.json").exists(),
        "a refused start writes no workflow artifact"
    );
    Ok(())
}
