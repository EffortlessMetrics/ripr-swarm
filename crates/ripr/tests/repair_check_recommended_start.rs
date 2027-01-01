//! #12831: when several repair starts are eligible for the change and
//! `ripr check` names one of them, bare `ripr repair` starts that one instead
//! of asking the user to repeat check's choice. Real-binary tests on feature
//! branches (so the change is scoped), with discriminating negatives.

#[path = "common/repair_start_fixture.rs"]
mod repair_start_fixture;

use repair_start_fixture::{CALLED_BASE, CALLED_NEW, LOYALTY_BASE, LOYALTY_NEW, LOYALTY_TEST};
use std::path::{Path, PathBuf};
use std::process::Output;

struct Repo {
    root: PathBuf,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
        ])
        .args(args)
        .output()
        .map_err(|error| format!("spawn git {args:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

/// Bare repair read without a diff scope. The fixtures that are not on a
/// feature branch commit the change on `main`; a bare repair there follows
/// check's last-commit rescope (#16082), so the unscoped read names the empty
/// range `HEAD..HEAD` explicitly.
const UNSCOPED_REPAIR: &[&str] = &["repair", "--base", "HEAD"];

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A repository whose `main` holds `base` and whose current branch holds
/// `changed` (`feature_branch`) or whose change is committed on `main`.
fn repo(
    label: &str,
    base: &str,
    changed: &str,
    test: &str,
    feature_branch: bool,
) -> Result<Repo, String> {
    repo_with_src_files(label, base, changed, test, feature_branch, &[])
}

/// [`repo`] plus extra files (`(path under the root, text)`), present in both
/// commits.
fn repo_with_src_files(
    label: &str,
    base: &str,
    changed: &str,
    test: &str,
    feature_branch: bool,
    src_files: &[(&str, &str)],
) -> Result<Repo, String> {
    let root = std::env::temp_dir().join(format!("ripr-recstart-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
    let repo = Repo { root: root.clone() };
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), base).map_err(|e| e.to_string())?;
    std::fs::write(root.join("tests/t.rs"), test).map_err(|e| e.to_string())?;
    for (name, text) in src_files {
        std::fs::write(root.join(name), text).map_err(|e| e.to_string())?;
    }
    git(&root, &["init", "-q"])?;
    git(&root, &["config", "core.autocrlf", "false"])?;
    git(&root, &["branch", "-M", "main"])?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    if feature_branch {
        git(&root, &["checkout", "-q", "-b", "feature"])?;
    }
    std::fs::write(root.join("src/lib.rs"), changed).map_err(|e| e.to_string())?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-q", "-m", "change"])?;
    Ok(repo)
}

/// The boundary change on a feature branch, for the contrast case.
fn repo_with(label: &str, base: &str, changed: &str, test: &str) -> Result<Repo, String> {
    repo(label, base, changed, test, true)
}

// `is_senior` is never changed: it is the second start an unscoped run has to
// offer, since a returned comparison has one start only (#23030).
const BOUNDARY_BASE: &str = "pub fn is_adult(age: u32) -> bool {\n    age > 18\n}\n\npub fn is_senior(age: u32) -> bool {\n    age >= 65\n}\n";
const BOUNDARY_NEW: &str = "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n\npub fn is_senior(age: u32) -> bool {\n    age >= 65\n}\n";
const BOUNDARY_TEST: &str = "use fx::is_adult;\n\n#[test]\nfn adult_far_above() {\n    assert!(is_adult(40));\n}\n\n#[test]\nfn senior_far_above() {\n    assert!(fx::is_senior(90));\n}\n";

const ERR_BASE: &str = "#[derive(Debug, PartialEq)]\npub enum ParseError {\n    Empty,\n    TooLong,\n}\n\npub fn parse(s: &str) -> Result<usize, ParseError> {\n    if s.is_empty() {\n        return Err(ParseError::Empty);\n    }\n    if s.len() > 10 {\n        return Err(ParseError::Empty);\n    }\n    Ok(s.len())\n}\n";
const ERR_TEST: &str = "use fx::parse;\n\n#[test]\nfn long_input_is_error() {\n    assert!(parse(\"abcdefghijklmnop\").is_err());\n}\n";

const FLIP_BASE: &str =
    "pub fn can_ship(stock: u32, blocked: bool) -> bool {\n    stock > 0 && !blocked\n}\n";
const FLIP_NEW: &str =
    "pub fn can_ship(stock: u32, blocked: bool) -> bool {\n    stock > 0 && blocked\n}\n";
const FLIP_TEST: &str = "use fx::can_ship;\n\n#[test]\nfn ships_when_in_stock() {\n    assert!(can_ship(3, false));\n}\n";

/// The seam id of the `ripr repair <id> --root ..` line check prints.
fn check_start_id(root: &Path) -> Result<Option<String>, String> {
    let check = ripr(root, &["check", "--base", "main"])?;
    Ok(text(&check.stdout).lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next() == Some("ripr") && words.next() == Some("repair"))
            .then(|| words.next().map(str::to_string))
            .flatten()
    }))
}

fn attempts(root: &Path) -> usize {
    std::fs::read_dir(root.join("target/ripr/repair-attempts"))
        .map(|dir| {
            dir.flatten()
                .filter(|entry| entry.path().join("attempt.json").is_file())
                .count()
        })
        .unwrap_or(0)
}

/// Precondition for the narrowing claim: the same change, read without a diff
/// scope, leaves more than one eligible start, so bare repair can only ask.
fn assert_several_eligible_without_scope(
    label: &str,
    base: &str,
    changed: &str,
    test: &str,
) -> Result<(), String> {
    let repo = repo(&format!("{label}-pre"), base, changed, test, false)?;
    let repair = ripr(&repo.root, UNSCOPED_REPAIR)?;
    let err = text(&repair.stderr);
    let listed = err
        .lines()
        .filter(|line| line.trim_start().starts_with("ripr repair "))
        .count();
    if repair.status.code() != Some(3) || listed < 2 {
        return Err(format!(
            "{label}: precondition needs more than one eligible start:\n{err}"
        ));
    }
    Ok(())
}

/// Contrast for a refusal on the scoped change: read without a diff scope,
/// the same change still starts a repair, so the scoped refusal comes from the
/// narrowing rather than from having nothing to repair.
fn assert_starts_without_scope(
    label: &str,
    base: &str,
    changed: &str,
    test: &str,
) -> Result<(), String> {
    let repo = repo(&format!("{label}-pre"), base, changed, test, false)?;
    let repair = ripr(&repo.root, UNSCOPED_REPAIR)?;
    let (out, err) = (text(&repair.stdout), text(&repair.stderr));
    if repair.status.code() != Some(0)
        || !out.contains("Ready to repair")
        || attempts(&repo.root) != 1
    {
        return Err(format!(
            "{label}: precondition needs a start without a diff scope:\n{out}\n{err}"
        ));
    }
    Ok(())
}

fn assert_starts_check_recommendation(repo: &Repo, label: &str) -> Result<(), String> {
    let root = &repo.root;
    let id = check_start_id(root)?.ok_or_else(|| format!("{label}: check printed no start"))?;
    let repair = ripr(root, &["repair"])?;
    let (out, err) = (text(&repair.stdout), text(&repair.stderr));
    if repair.status.code() != Some(0) {
        return Err(format!("{label}: bare repair must start:\n{out}\n{err}"));
    }
    if !out.contains("Ready to repair") || err.contains("several_eligible_seams") {
        return Err(format!("{label}: not a started repair:\n{out}\n{err}"));
    }
    if attempts(root) != 1 {
        return Err(format!(
            "{label}: expected one attempt, found {}",
            attempts(root)
        ));
    }
    // The started attempt is the seam check recommended, not another one.
    let attempt_dir = std::fs::read_dir(root.join("target/ripr/repair-attempts"))
        .map_err(|e| e.to_string())?
        .flatten()
        .find(|entry| entry.path().join("attempt.json").is_file())
        .ok_or_else(|| format!("{label}: no attempt directory"))?
        .path();
    let attempt = std::fs::read_to_string(attempt_dir.join("attempt.json"))
        .map_err(|e| format!("{label}: attempt.json: {e}"))?;
    if !attempt.contains(&id) {
        return Err(format!(
            "{label}: attempt does not name check's seam {id}:\n{attempt}"
        ));
    }
    Ok(())
}

#[test]
fn boundary_change_starts_the_seam_check_recommends() -> Result<(), String> {
    assert_several_eligible_without_scope("boundary", BOUNDARY_BASE, BOUNDARY_NEW, BOUNDARY_TEST)?;
    let repo = repo("boundary", BOUNDARY_BASE, BOUNDARY_NEW, BOUNDARY_TEST, true)?;
    assert_starts_check_recommendation(&repo, "boundary-weak")
}

/// Guard: in scoped mode the unchanged `Err(Empty)` seam is already left off
/// the list, so this passes without the narrowing too.
#[test]
fn error_variant_change_starts_the_changed_branch_check_recommends() -> Result<(), String> {
    let changed = ERR_BASE.replace(
        "if s.len() > 10 {\n        return Err(ParseError::Empty);",
        "if s.len() > 10 {\n        return Err(ParseError::TooLong);",
    );
    assert_several_eligible_without_scope("errvariant", ERR_BASE, &changed, ERR_TEST)?;
    let repo = repo("errvariant", ERR_BASE, &changed, ERR_TEST, true)?;
    assert_starts_check_recommendation(&repo, "error-variant-weak")
}

/// #12849: check reads one finding as noticed (the returned value is pinned)
/// and the other as unknown, and offers no start. Bare repair agrees: it lists
/// no start, says why for both spots, and starts no attempt. Without a diff
/// scope the same change still starts a repair (the discriminating contrast).
/// Since #14872 that unscoped read offers one start, not two: the `stock > 0`
/// boundary sits under `blocked`, which no test holds true, so a boundary row
/// alone cannot tell the change apart and is not offered as a start.
#[test]
fn a_change_check_reads_as_noticed_and_unknown_lists_no_start() -> Result<(), String> {
    assert_starts_without_scope("flip", FLIP_BASE, FLIP_NEW, FLIP_TEST)?;
    let repo = repo("flip", FLIP_BASE, FLIP_NEW, FLIP_TEST, true)?;
    let root = &repo.root;
    if let Some(id) = check_start_id(root)? {
        return Err(format!(
            "precondition: check must offer no start, offered {id}"
        ));
    }
    let repair = ripr(root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3)
        || !err.contains("code=no_eligible_seam")
        || err.contains("several_eligible_seams")
        || err.contains("Pick one")
    {
        return Err(format!("must refuse without listing starts:\n{err}"));
    }
    // The boundary spot says why too: since #14872 it is not an eligible
    // start (no test holds `blocked` true at the boundary), so its reason is
    // the unreached input rather than check's unknown read.
    if !err.contains("already noticed by a test")
        || !(err.contains("cannot tell from reading")
            || err.contains("cannot show that its input reaches the changed branch"))
    {
        return Err(format!("must say why for both spots:\n{err}"));
    }
    if attempts(root) != 0 {
        return Err("no attempt may start".to_string());
    }
    Ok(())
}

/// Guard (passes with or without the narrowing): with an empty range
/// ([`UNSCOPED_REPAIR`]) there is no diff to scope to, so check's recommendation does not apply to bare repair
/// and the prompt stays.
#[test]
fn an_unscoped_change_keeps_the_selection() -> Result<(), String> {
    let repo = repo(
        "unscoped",
        BOUNDARY_BASE,
        BOUNDARY_NEW,
        BOUNDARY_TEST,
        false,
    )?;
    let root = &repo.root;
    let repair = ripr(root, UNSCOPED_REPAIR)?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3) || !err.contains("code=several_eligible_seams") {
        return Err(format!("unscoped bare repair must keep the prompt:\n{err}"));
    }
    if attempts(root) != 0 {
        return Err("no attempt may start without a selection".to_string());
    }
    Ok(())
}

const FIELD_BASE: &str = "pub struct Config {\n    pub retries: u32,\n    pub verbose: bool,\n}\n\npub fn default_config() -> Config {\n    Config {\n        retries: 3,\n        verbose: false,\n    }\n}\n";
const FIELD_NEW: &str = "pub struct Config {\n    pub retries: u32,\n    pub verbose: bool,\n}\n\npub fn default_config() -> Config {\n    Config {\n        retries: 5,\n        verbose: false,\n    }\n}\n";
/// A refusing field fixture: the only test reads a sibling field straight off
/// the owner call. Binding the result first (`let c = default_config();
/// assert!(!c.verbose);`) is the #13700 unread-field shape, which now starts
/// (`tests/unread_owner_result_field_repair_start.rs`), so these refusal
/// tests keep the unbound spelling that still refuses for the same reason.
const FIELD_TEST: &str = "use fx::default_config;\n\n#[test]\nfn default_config_is_quiet() {\n    assert!(!default_config().verbose);\n}\n";

/// #12861: a scoped change with open spots that cannot start closes on the
/// per-spot reasons, not on a repository tour that sends the reader back to
/// check. The unscoped no-tests refusal keeps the repository route.
#[test]
fn open_spots_on_the_change_close_on_the_per_spot_reasons() -> Result<(), String> {
    let scoped = repo("nx-scoped", FLIP_BASE, FLIP_NEW, FLIP_TEST, true)?;
    let repair = ripr(&scoped.root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3)
        || !err.contains("Next: each changed spot below says what it still needs")
        || err.contains("explores the whole repository")
        || !err.contains("code=no_eligible_seam")
    {
        return Err(format!("scoped refusal must close on the reasons:\n{err}"));
    }
    let unscoped = repo("nx-unscoped", FLIP_BASE, FLIP_NEW, FLIP_TEST, false)?;
    let repair = ripr(&unscoped.root, UNSCOPED_REPAIR)?;
    let (out, err) = (text(&repair.stdout), text(&repair.stderr));
    if repair.status.code() != Some(0)
        || out.contains("each changed spot below says")
        || err.contains("each changed spot below says")
    {
        return Err(format!(
            "unscoped read must not use the new step:\n{out}\n{err}"
        ));
    }
    // The unscoped FLIP fixture starts a repair instead of refusing, so the
    // old-route contrast uses a refusing fixture read without a diff scope.
    let field = repo("nx-field", FIELD_BASE, FIELD_NEW, FIELD_TEST, false)?;
    let repair = ripr(&field.root, UNSCOPED_REPAIR)?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3)
        || !err.contains("code=no_eligible_seam")
        || !err.contains("explores the whole repository")
        || err.contains("each changed spot below says")
    {
        return Err(format!("unscoped refusal keeps the old route:\n{err}"));
    }
    Ok(())
}

/// Unchanged code beside the FLIP change: a repairable boundary, a field
/// read that cannot start, and a gripped doubling, each outside the change.
const OUTSIDE_SPOTS: &str = "\npub fn is_adult(age: u32) -> bool {\n    age > 18\n}\n\npub struct Config {\n    pub retries: u32,\n    pub verbose: bool,\n}\n\npub fn default_config() -> Config {\n    Config {\n        retries: 3,\n        verbose: false,\n    }\n}\n\npub fn doubled(x: i32) -> i32 {\n    x * 2\n}\n";
const OUTSIDE_TESTS: &str = "\n#[test]\nfn adult_far_above() {\n    assert!(fx::is_adult(40));\n}\n\n#[test]\nfn default_config_is_quiet() {\n    assert!(!fx::default_config().verbose);\n}\n\n#[test]\nfn doubled_works() {\n    assert_eq!(fx::doubled(2), 4);\n}\n";

/// #15615: when the changed spot cannot start and several spots outside the
/// change are counted, the capped reason list names the changed spot first
/// and folds the outside counts into one row, instead of hiding the changed
/// spot behind an "(and 1 more)" remainder.
#[test]
fn the_changed_spot_is_listed_before_the_outside_counts() -> Result<(), String> {
    let base = format!("{FLIP_BASE}{OUTSIDE_SPOTS}");
    let changed = format!("{FLIP_NEW}{OUTSIDE_SPOTS}");
    let test = format!("{FLIP_TEST}{OUTSIDE_TESTS}");
    let repo = repo("changed-first", &base, &changed, &test, true)?;
    let repair = ripr(&repo.root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3) || !err.contains("code=no_eligible_seam") {
        return Err(format!("the change must refuse:\n{err}"));
    }
    let why: Vec<&str> = err
        .lines()
        .skip_while(|line| *line != "Why:")
        .skip(1)
        .take_while(|line| line.starts_with("  "))
        .collect();
    let changed_row = why
        .iter()
        .position(|row| row.contains("src/lib.rs:2"))
        .ok_or_else(|| format!("the changed spot must be listed:\n{err}"))?;
    let outside_row = why
        .iter()
        .position(|row| row.contains("outside your changed lines"))
        .ok_or_else(|| format!("the outside spots must still be counted:\n{err}"))?;
    // The outside counts fold into one row, which ends the capped list of
    // spots. The changed line `stock > 0 && blocked` holds three spots: one
    // per operand and one for the whole condition (#16996). The cap shows
    // two of them and discloses the third as a changed-line remainder, never
    // as an outside one.
    let bullets = why.iter().filter(|row| row.starts_with("  - ")).count();
    if bullets != 3
        || outside_row != 2
        || !why[outside_row].starts_with("  - outside your changed lines, ")
        || why.len() != 4
        || !why[3].starts_with("  (and 1 more on your changed lines; ")
    {
        return Err(format!(
            "the outside counts must fold into the last row:\n{err}"
        ));
    }
    if changed_row > outside_row
        || !err.contains("none is ready for an automatic repair on your changed lines.")
        || !err.contains("Next: each changed spot below says what it still needs")
    {
        return Err(format!(
            "the changed spot must lead the outside counts:\n{err}"
        ));
    }
    if attempts(&repo.root) != 0 {
        return Err("no attempt may start".to_string());
    }
    Ok(())
}

/// A boundary module the test includes by `#[path]`, so `ripr check` cannot
/// tie its call to the owner and reads the changed boundary as unknown.
const PATH_MODULE_BASE: &str = "pub fn digits(v: u32) -> u32 {\n    if v >= 1000 {\n        4\n    } else {\n        3\n    }\n}\n";
const PATH_MODULE_NEW: &str = "pub fn digits(v: u32) -> u32 {\n    if v > 1000 {\n        4\n    } else {\n        3\n    }\n}\n";
const MIXED_BASE: &str = "pub mod m;\n\npub fn doubled(x: i32) -> i32 {\n    x * 2\n}\n\npub fn is_adult(age: u32) -> bool {\n    age > 18\n}\n\npub fn halved(x: i32) -> i32 {\n    x / 2\n}\n";
const MIXED_TEST: &str = "#[path = \"../src/m.rs\"]\nmod m;\n\n#[test]\nfn four_digits() {\n    assert_eq!(m::digits(5000), 4);\n}\n\n#[test]\nfn doubles() {\n    assert_eq!(fx::doubled(2), 6);\n}\n\n#[test]\nfn adult() {\n    assert!(fx::is_adult(40));\n}\n\n#[test]\nfn halves() {\n    assert_eq!(fx::halved(4), 2);\n}\n";

/// #16216 review: a change with one already-gripped spot and one repair
/// candidate that `ripr check` reads as unknown is still open, so the refusal
/// must not take the already-checked shortcut ("Nothing to do"), and it keeps
/// the counts of the spots outside the change.
#[test]
fn a_gripped_spot_beside_an_unknown_candidate_is_not_called_checked() -> Result<(), String> {
    let changed = MIXED_BASE.replace("x * 2", "x * 3");
    let repo = repo_with_src_files(
        "mixed-unknown",
        MIXED_BASE,
        &changed,
        MIXED_TEST,
        true,
        &[("src/m.rs", PATH_MODULE_BASE)],
    )?;
    let root = &repo.root;
    std::fs::write(root.join("src/m.rs"), PATH_MODULE_NEW).map_err(|e| e.to_string())?;
    git(root, &["commit", "-q", "-am", "boundary"])?;
    let repair = ripr(root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3) || !err.contains("code=no_eligible_seam") {
        return Err(format!("the change must refuse:\n{err}"));
    }
    for expected in [
        "the code at src/m.rs:2 `v > 1000`: `ripr check` cannot tell from reading the code",
        "1 other part of your changed lines is already noticed by existing tests",
        "none is ready for an automatic repair on your changed lines.",
        "outside your changed lines",
    ] {
        if !err.contains(expected) {
            return Err(format!("the refusal must carry {expected:?}:\n{err}"));
        }
    }
    if err.contains("Nothing to do for this change") {
        return Err(format!("an unknown candidate is not checked:\n{err}"));
    }
    if attempts(root) != 0 {
        return Err("no attempt may start".to_string());
    }
    Ok(())
}

/// A changed flip a test pins (check reads it as noticed) beside a changed
/// doubling a test already grips, with spots outside the change.
const NOTICED_BASE: &str = "pub fn open(blocked: bool) -> bool {\n    !blocked\n}\n\npub fn doubled(x: i32) -> i32 {\n    x * 2\n}\n\npub fn is_adult(age: u32) -> bool {\n    age > 18\n}\n\npub fn halved(x: i32) -> i32 {\n    x / 2\n}\n";
const NOTICED_TEST: &str = "use fx::*;\n\n#[test]\nfn open_when_not_blocked() {\n    assert!(open(false));\n}\n\n#[test]\nfn doubles() {\n    assert_eq!(doubled(2), 6);\n}\n\n#[test]\nfn adult() {\n    assert!(is_adult(40));\n}\n\n#[test]\nfn halves() {\n    assert_eq!(halved(4), 2);\n}\n";

/// #16216 review, the mirror of the unknown case: when check closes every
/// changed candidate as noticed beside an already-gripped changed spot, the
/// change is already checked. The refusal says nothing to do, names the
/// gripped spot directly, and lists no spot outside the change.
#[test]
fn a_gripped_spot_beside_a_noticed_candidate_is_already_checked() -> Result<(), String> {
    let changed = NOTICED_BASE
        .replace("    !blocked\n", "    blocked\n")
        .replace("x * 2", "x * 3");
    let repo = repo("mixed-noticed", NOTICED_BASE, &changed, NOTICED_TEST, true)?;
    let repair = ripr(&repo.root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3) || !err.contains("code=no_eligible_seam") {
        return Err(format!("the change must refuse:\n{err}"));
    }
    for expected in [
        "Nothing to do for this change",
        "`blocked`: `ripr check` reads this changed code as already noticed by a test",
        "the code at src/lib.rs:6 `x * 3`: existing tests already check it",
    ] {
        if !err.contains(expected) {
            return Err(format!("the refusal must carry {expected:?}:\n{err}"));
        }
    }
    if err.contains("outside your changed lines") || err.contains("different check") {
        return Err(format!(
            "an already-checked change lists no outside spot and no open check:\n{err}"
        ));
    }
    if attempts(&repo.root) != 0 {
        return Err("no attempt may start".to_string());
    }
    Ok(())
}

/// #15926: a new function no workspace code calls. `ripr check` prints its
/// `ripr repair <id>` line, and every other surface agrees that it is a repair
/// start: the repair card's next action runs a command, `ripr pilot` prints the
/// same seam's start, and bare `ripr repair` starts that seam.
#[test]
fn an_unreferenced_new_function_starts_on_every_surface() -> Result<(), String> {
    let repo = repo("loyalty", LOYALTY_BASE, LOYALTY_NEW, LOYALTY_TEST, true)?;
    let root = &repo.root;
    let id = check_start_id(root)?.ok_or("check printed no repair start")?;
    let card = ripr(root, &["agent", "card", "--seam-id", &id, "--json"])?;
    let card_json: serde_json::Value =
        serde_json::from_slice(&card.stdout).map_err(|e| format!("card json: {e}"))?;
    let action = card_json
        .pointer("/canonical_next_action/action_class")
        .and_then(serde_json::Value::as_str);
    if action != Some("run_command") {
        return Err(format!(
            "the card must offer the route, not a limitation: {action:?}\n{}",
            text(&card.stdout)
        ));
    }
    let pilot = ripr(root, &["pilot"])?;
    let pilot_out = text(&pilot.stdout);
    if !pilot_out.contains(&format!("--seam-id {id} --phase before")) {
        return Err(format!("pilot must print the same start:\n{pilot_out}"));
    }
    assert_starts_check_recommendation(&repo, "loyalty")
}

/// Unchanged code that calls `checkout`. Without it nothing calls `checkout`,
/// and its changed return value is a repair start of its own (#20755). It
/// returns nothing, so it is not a start either.
const CHECKOUT_CALLER: &str =
    "\npub fn show(amount: u64) {\n    println!(\"{}\", checkout(amount));\n}\n";

/// A new function that other workspace code calls, but no test reaches, stays
/// a refusal: only a function nothing in the workspace calls is admitted. Its
/// reason says no test reaches the code instead of "cannot tell from reading".
#[test]
fn a_called_but_unreached_new_function_refuses_with_the_no_path_reason() -> Result<(), String> {
    let repo = repo(
        "loyalty-called",
        &format!("{CALLED_BASE}{CHECKOUT_CALLER}"),
        &format!("{CALLED_NEW}{CHECKOUT_CALLER}"),
        LOYALTY_TEST,
        true,
    )?;
    let repair = ripr(&repo.root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3) || !err.contains("code=no_eligible_seam") {
        return Err(format!("the change must refuse:\n{err}"));
    }
    if !err.contains("  - the code at src/lib.rs:10 `member_years >= 5`: `ripr check` finds no test that reaches this changed code") {
        return Err(format!("the called function's gap must carry the no-path reason:\n{err}"));
    }
    if err.contains("cannot tell from reading the code") {
        return Err(format!("a no-path gap is not unknown:\n{err}"));
    }
    if attempts(&repo.root) != 0 {
        return Err("no attempt may start".to_string());
    }
    Ok(())
}

#[test]
fn an_explicit_base_is_used_by_selection_and_before_phase() -> Result<(), String> {
    let repo = repo(
        "loyalty-explicit-base",
        &format!("{CALLED_BASE}{CHECKOUT_CALLER}"),
        &format!("{CALLED_NEW}{CHECKOUT_CALLER}"),
        LOYALTY_TEST,
        true,
    )?;
    let root = &repo.root;
    let refused = ripr(root, &["repair", "--base", "main"])?;
    let reason = text(&refused.stderr);
    assert_eq!(refused.status.code(), Some(3), "{reason}");
    assert!(reason.contains("no test that reaches"), "{reason}");
    assert_eq!(attempts(root), 0);

    // This comparison is empty. The automatic selector can choose the
    // unscoped candidate, and the before phase must use that same base.
    let started = ripr(root, &["repair", "--base", "HEAD", "--json"])?;
    assert_eq!(started.status.code(), Some(0), "{}", text(&started.stderr));
    let packet: serde_json::Value =
        serde_json::from_slice(&started.stdout).map_err(|error| format!("repair JSON: {error}"))?;
    let id = packet["repair_attempt"]["attempt_id"]
        .as_str()
        .ok_or("missing attempt id")?;
    let status = ripr(root, &["status", "--attempt", id, "--json"])?;
    assert_eq!(status.status.code(), Some(0), "{}", text(&status.stderr));
    let status: serde_json::Value =
        serde_json::from_slice(&status.stdout).map_err(|error| format!("status JSON: {error}"))?;
    assert_eq!(status["attempt"]["seam_id"], "b00649b71c24c956", "{status}");
    assert_eq!(status["attempt"]["state"], "awaiting_edit", "{status}");
    assert_eq!(attempts(root), 1);
    Ok(())
}

/// #12867 / #13203 A0: a seam whose repair target is only a producer-owned
/// proposed new test file now starts (bare and by id) when the producer names
/// the workspace, while a seam the producer admits no proposal for (here a
/// private owner: no integration proposal, no inline module) is still refused
/// up front and leaves no attempt behind.
#[test]
fn a_start_whose_card_cannot_be_produced_creates_no_attempt() -> Result<(), String> {
    const PRIVATE_BASE: &str = "fn is_adult(age: u32) -> bool {\n    age > 18\n}\n";
    const PRIVATE_NEW: &str = "fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n";
    let unit = repo("nocard", PRIVATE_BASE, PRIVATE_NEW, "", false)?;
    let root = &unit.root;
    let repair = ripr(root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3)
        || !err.contains("code=no_eligible_seam")
        || !err.contains("disposition=not_started")
        || err.contains("handoff card is unavailable")
    {
        return Err(format!("bare repair must refuse up front:\n{err}"));
    }
    // Precondition: the exposure fixture produced the boundary seam and no
    // test reaches it, and the producer admits no proposal for a private owner.
    let exposure = ripr(
        root,
        &["check", "--mode", "draft", "--format", "repo-exposure-json"],
    )?;
    let json: serde_json::Value = serde_json::from_slice(&exposure.stdout)
        .map_err(|error| format!("exposure JSON: {error}"))?;
    let seam = json["seams"]
        .as_array()
        .and_then(|seams| {
            seams.iter().find(|seam| {
                seam["kind"] == "predicate_boundary" && seam["expression"] == "age >= 18"
            })
        })
        .ok_or_else(|| "precondition: the boundary seam must exist".to_string())?;
    if seam["related_tests_total"] != 0 {
        return Err(format!("precondition: no test may reach the seam: {seam}"));
    }
    let seam_id = seam["seam_id"]
        .as_str()
        .ok_or_else(|| "precondition: the seam has an id".to_string())?
        .to_string();
    let by_id = ripr(root, &["repair", &seam_id])?;
    let err = text(&by_id.stderr);
    if by_id.status.code() != Some(3)
        || !err.contains("code=seam_not_repair_eligible")
        || !err.contains("disposition=not_started")
        || err.contains("handoff card is unavailable")
    {
        return Err(format!("start by id must refuse up front:\n{err}"));
    }
    if attempts(root) != 0 {
        return Err("no attempt may exist when the card cannot be produced".to_string());
    }
    // The check screen agrees from the other side: no start is offered and
    // the static-limited finding stays silent about the no-card refusal (the
    // Silent branch of `check_repair_route`).
    let scoped = repo("nocard-check", PRIVATE_BASE, PRIVATE_NEW, "", true)?;
    let check = ripr(&scoped.root, &["check", "--base", "main"])?;
    let screen = text(&check.stdout);
    if check_start_id(&scoped.root)?.is_some()
        || screen.contains("ripr repair ")
        || screen.contains("not complete enough to name a safe test target")
        || !screen.contains("Why no path")
    {
        return Err(format!(
            "check must offer no start and stay silent:\n{screen}"
        ));
    }
    // Contrast 1: with an existing test to extend, the same change starts.
    let with_test = repo_with("hascard", BOUNDARY_BASE, BOUNDARY_NEW, BOUNDARY_TEST)?;
    assert_starts_check_recommendation(&with_test, "existing test target")?;
    // Contrast 2 (#13203 A0): a public owner with no test but an established
    // `tests/` layout has a producer-owned proposed integration file, so
    // `ripr repair <id>` starts it. #15926: the owner is a function nothing
    // in the workspace calls, so its `no path` finding is a test-side gap and
    // check prints that same start instead of staying silent (F3, #12888).
    let proposed = repo("proposed", BOUNDARY_BASE, BOUNDARY_NEW, "", true)?;
    assert_check_prints_the_start_repair_takes(&proposed, "producer-owned proposal")?;
    Ok(())
}

const BUILDER_BASE: &str = "pub struct Req {\n    pub url: String,\n    pub timeout: u32,\n}\n\nimpl Req {\n    pub fn new(url: &str) -> Self {\n        Req {\n            url: url.to_string(),\n            timeout: 30,\n        }\n    }\n\n    pub fn timeout(mut self, t: u32) -> Self {\n        self.timeout = t;\n        self\n    }\n}\n";
const BUILDER_TEST: &str = "use fx::Req;\n\n#[test]\nfn builder_sets_url() {\n    let r = Req::new(\"http://x\").timeout(10);\n    assert_eq!(r.url, \"http://x\");\n}\n";

/// #12959: a refused changed-field seam names its next step: the working stub
/// command, or the stub's own reason when it cannot write one. Nothing new
/// starts, and a refusal with other missing facts keeps the bare label.
#[test]
fn a_refused_field_seam_names_the_stub_or_why_there_is_none() -> Result<(), String> {
    let field = repo("field hint", FIELD_BASE, FIELD_NEW, FIELD_TEST, true)?;
    let repair = ripr(&field.root, &["repair"])?;
    let err = text(&repair.stderr);
    let stub_line = err
        .lines()
        .find(|line| line.contains("`retries: 5`") && line.contains("--kind field_construction"))
        .ok_or_else(|| format!("field seam must name the stub route:\n{err}"))?;
    if repair.status.code() != Some(3) || !err.contains("code=no_eligible_seam") {
        return Err(format!("still a refusal, no start:\n{err}"));
    }
    // The named command works. It is split like a shell would (the root may
    // hold spaces, so the bound root arrives quoted).
    let command = stub_line
        .split('`')
        .find(|part| part.starts_with("ripr agent stub"))
        .ok_or_else(|| format!("no stub command in: {stub_line}"))?;
    let words = shell_split(command)?;
    let args: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    if !args.iter().any(|arg| arg.contains("field hint")) {
        return Err(format!("the root must keep its space: {args:?}"));
    }
    let stub = ripr(&field.root, &args)?;
    if stub.status.code() != Some(0) || !text(&stub.stdout).contains("default_config") {
        return Err(format!(
            "the named stub command must work:\n{}",
            text(&stub.stderr)
        ));
    }
    // By-value setter: the stub refuses, and the refusal says why.
    let changed = BUILDER_BASE.replace("self.timeout = t;", "self.timeout = t * 2;");
    let builder = repo("builderhint", BUILDER_BASE, &changed, BUILDER_TEST, true)?;
    let repair = ripr(&builder.root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3)
        || !err.contains("ripr cannot write a fill-in skeleton here because the change sets a field of a by-value `self`")
        || err.contains("--kind field_construction")
    {
        return Err(format!("builder must say why there is no stub:\n{err}"));
    }
    // Two field seams in one state with different next steps (a stub
    // command for the constructor, the stub's refusal for the by-value
    // setter) group, and the group line says the others may differ.
    let both = changed.replace("timeout: 30,", "timeout: 31,");
    let mixed = repo("buildermixed", BUILDER_BASE, &both, BUILDER_TEST, true)?;
    let err = text(&ripr(&mixed.root, &["repair"])?.stderr);
    let grouped = err.lines().any(|line| {
        line.contains(
            "other gaps in the same state; the next step may differ for them, see `ripr check`",
        )
    });
    if !grouped {
        return Err(format!("mixed hints must be flagged in the group:\n{err}"));
    }
    // Same hint kind: no flag.
    if text(&ripr(&builder.root, &["repair"])?.stderr).contains("may differ for them") {
        return Err("identical hints must not claim they differ".to_string());
    }
    // A field seam with no tests at all: the missing test home is no longer
    // a dead end, because `ripr agent stub` adds the inline module (#15279).
    // The route names that stub after the bare label; its skeleton compiles
    // and fails on its `todo!` until the field is asserted.
    let bare = repo("fieldbare", FIELD_BASE, FIELD_NEW, "", true)?;
    // No test file at all (the helper writes an empty one): no test home.
    std::fs::remove_file(bare.root.join("tests/t.rs")).map_err(|e| e.to_string())?;
    git(&bare.root, &["add", "-A"])?;
    git(
        &bare.root,
        &["commit", "-q", "-m", "drop the empty test file"],
    )?;
    let err = text(&ripr(&bare.root, &["repair"])?.stderr);
    if !err.contains("`retries: 5`: repair route not ready (missing evidence: a test assertion that checks the changed field value; safe test target")
        || !err.contains("--at src/lib.rs:8 --kind field_construction")
    {
        return Err(format!("a field seam with no test home names the stub:\n{err}"));
    }
    // Negative: a refusal about something else keeps its own label.
    let notest = repo("fieldneg", BOUNDARY_BASE, BOUNDARY_NEW, "", true)?;
    let err = text(&ripr(&notest.root, &["repair"])?.stderr);
    if err.contains("field_construction") {
        return Err(format!(
            "unrelated refusal must not name the field stub:\n{err}"
        ));
    }
    Ok(())
}

const WRITE_BASE: &str = "pub struct Counter {\n    pub count: u32,\n    pub other: u32,\n}\n\nimpl Counter {\n    pub fn new() -> Self {\n        Counter { count: 0, other: 0 }\n    }\n\n    pub fn bump(&mut self) {\n        self.count = 1;\n    }\n}\n";

fn write_test(body: &str) -> String {
    format!("use fx::Counter;\n\n#[test]\nfn t() {{\n{body}\n}}\n")
}

/// The classification of every finding `ripr check --format json` reports.
fn finding_classes(root: &Path) -> Result<Vec<String>, String> {
    let check = ripr(root, &["check", "--base", "main", "--format", "json"])?;
    let json: serde_json::Value =
        serde_json::from_slice(&check.stdout).map_err(|e| format!("check json: {e}"))?;
    Ok(json["findings"]
        .as_array()
        .ok_or("check json has no findings")?
        .iter()
        .filter_map(|f| f["classification"].as_str().map(str::to_string))
        .collect())
}

/// No start anywhere: check offers none, bare repair is refused and starts no
/// attempt. Returns what repair printed. `class` is the one finding the
/// change must produce (so a fixture that analyzed nothing cannot pass).
fn assert_no_write_start(
    label: &str,
    base: &str,
    changed: &str,
    test: &str,
    class: &str,
) -> Result<String, String> {
    let repo = repo(label, base, changed, test, true)?;
    let classes = finding_classes(&repo.root)?;
    if classes != [class] {
        return Err(format!(
            "{label}: expected one `{class}` finding, found {classes:?}"
        ));
    }
    if let Some(id) = check_start_id(&repo.root)? {
        return Err(format!("{label}: check must offer no start, offered {id}"));
    }
    let repair = ripr(&repo.root, &["repair"])?;
    let err = text(&repair.stderr);
    if repair.status.code() != Some(3) || attempts(&repo.root) != 0 {
        return Err(format!("{label}: repair must start nothing:\n{err}"));
    }
    Ok(err)
}

/// #11870: a changed `self.f = ..` write whose related test calls the owner
/// directly and reads the written field only with a relational check starts a
/// repair, and `ripr check` names the same start. Shared policy: the strong
/// read stays "nothing to do", and a read the policy cannot place (no read, a
/// sibling field, another binding, a later write, a by-value owner, an
/// equality, a skipped test) starts nothing in either command.
#[test]
fn a_weak_read_of_a_written_field_starts_the_repair_check_recommends() -> Result<(), String> {
    let changed = WRITE_BASE.replace("self.count = 1;", "self.count = 2;");
    let run = "    let mut c = Counter::new();\n    c.bump();\n";
    let weak = write_test(&format!("{run}    assert!(c.count > 0);"));
    let repo = repo("writeweak", WRITE_BASE, &changed, &weak, true)?;
    if finding_classes(&repo.root)? != ["weakly_exposed"] {
        return Err("the weak read must stay one weakly_exposed finding".to_string());
    }
    assert_starts_check_recommendation(&repo, "written-field-weak-read")?;
    // The started packet asks for the written field's FieldValue check.
    let packet: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(repo.root.join("target/ripr/workflow/agent-packet.json"))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let missing = &packet["packets"][0]["missing_discriminators"][0];
    if missing["value"] != "count"
        || !missing["reason"]
            .as_str()
            .is_some_and(|r| r.contains("written field `count` is read only by a weak check"))
    {
        return Err(format!(
            "the packet must carry the FieldValue fact:\n{missing}"
        ));
    }
    if packet["packets"][0]["assertion_shape"]["kind"] != "field_equality" {
        return Err("the packet must ask for a field equality".to_string());
    }
    // Strong read: already checked, repair says so.
    let strong = write_test(&format!("{run}    assert_eq!(c.count, 2);"));
    let err = assert_no_write_start("writestrong", WRITE_BASE, &changed, &strong, "exposed")?;
    if !err.contains("Nothing to do") {
        return Err(format!("a strong read is nothing to do:\n{err}"));
    }
    // Checks that reach the field without an assertion fact: the weak
    // assertion is present in each, the exact check is not an assertion on
    // the field, and the start is still withheld (#11870 review).
    let verify = "fn verify(c: &Counter) {\n    assert_eq!(c.count, 2);\n}\n";
    for (label, body, tail) in [
        (
            "writealias",
            "    assert!(c.count > 0);\n    let n = c.count;\n    assert_eq!(n, 2);",
            "",
        ),
        (
            "writehelper",
            "    assert!(c.count > 0);\n    verify(&c);",
            verify,
        ),
        (
            "writedestructure",
            "    assert!(c.count > 0);\n    let Counter { count, .. } = c;\n    assert_eq!(count, 2);",
            "",
        ),
        (
            "writerefalias",
            "    assert!(c.count > 0);\n    let r = &c.count;\n    assert_eq!(*r, 2);",
            "",
        ),
        (
            "writeformat",
            "    assert!(c.count > 0);\n    assert_eq!(format!(\"{c:?}\"), \"Counter { count: 2, other: 0 }\");",
            "",
        ),
        (
            "writeformatplain",
            "    assert!(c.count > 0);\n    assert_eq!(format!(\"{c:#?}\"), \"x\");",
            "",
        ),
        (
            "writeifpanic",
            "    assert!(c.count > 0);\n    if c.count != 2 {\n        panic!(\"bad\");\n    }",
            "",
        ),
    ] {
        let test = format!("{}{tail}", write_test(&format!("{run}{body}")));
        assert_no_write_start(label, WRITE_BASE, &changed, &test, "static_unknown")?;
    }
    // A `Drop` that may exit while a failed assertion unwinds: no repair.
    let drop_impl = "\nimpl Drop for Counter {\n    fn drop(&mut self) {\n        std::process::exit(1);\n    }\n}\n";
    let (drop_base, drop_new) = (
        format!("{WRITE_BASE}{drop_impl}"),
        format!("{changed}{drop_impl}"),
    );
    let drop_repo = repo_with("writedrop", &drop_base, &drop_new, &weak)?;
    if check_start_id(&drop_repo.root)?.is_some() {
        return Err("a non-plain Drop owner type must start nothing".to_string());
    }
    // The related-test set is the same for `check` and `repair`: an exact
    // check in a second test withholds the start in both commands.
    let two = format!(
        "{}\n#[test]\nfn u() {{\n{run}    let n = c.count;\n    assert_eq!(n, 2);\n}}\n",
        write_test(&format!("{run}    assert!(c.count > 0);"))
    );
    assert_no_write_start("writetwo", WRITE_BASE, &changed, &two, "static_unknown")?;
    // The field is written and only other fields are read: a gap
    // (RIPR-SPEC-0228 example 4), but nothing weak to strengthen, so no start.
    for (label, body) in [
        ("writeonly", format!("{run}    assert!(c.other == 0);")),
        ("writesibling", format!("{run}    assert!(c.other > 0);")),
    ] {
        assert_no_write_start(
            label,
            WRITE_BASE,
            &changed,
            &write_test(&body),
            "weakly_exposed",
        )?;
    }
    for (label, base, new, body) in [
        (
            "writeotherbinding",
            WRITE_BASE,
            changed.clone(),
            "    let mut c = Counter::new();\n    let d = Counter::new();\n    c.bump();\n    assert!(d.count > 0);".to_string(),
        ),
        (
            "writelate",
            WRITE_BASE,
            changed.clone(),
            format!("{run}    c.count = 9;\n    assert!(c.count > 0);"),
        ),
        (
            "writeeq",
            WRITE_BASE,
            changed.clone(),
            format!("{run}    assert!(c.count == 2);"),
        ),
        (
            "writecompound",
            WRITE_BASE,
            changed.clone(),
            format!("{run}    assert!(c.count > 0);\n    assert_eq!(c.count, 2);"),
        ),
    ] {
        assert_no_write_start(label, base, &new, &write_test(&body), "static_unknown")?;
    }
    // A by-value owner writes a moved copy: a read of the binding sees nothing.
    let by_value_base = WRITE_BASE.replace(
        "pub fn bump(&mut self) {\n        self.count = 1;\n    }",
        "pub fn bump(mut self) -> Self {\n        self.count = 1;\n        self\n    }",
    );
    let by_value_new = by_value_base.replace("self.count = 1;", "self.count = 2;");
    assert_no_write_start(
        "writebyvalue",
        &by_value_base,
        &by_value_new,
        &weak,
        "static_unknown",
    )?;
    // `cargo test` never runs an ignored test, so it reads as no assertion.
    // The read of a `should_panic` test may be the panic it expects.
    for (label, attr, class) in [
        ("writeignored", "#[ignore]", "reachable_unrevealed"),
        ("writepanics", "#[should_panic]", "static_unknown"),
    ] {
        let skipped = weak.replace("#[test]", &format!("#[test]\n{attr}"));
        assert_no_write_start(label, WRITE_BASE, &changed, &skipped, class)?;
    }
    Ok(())
}

/// #11870 remainder: a private or `pub(crate)` field written by a changed
/// setter starts a repair from a weak read only where the related test can
/// name the field and repair can edit the test: an inline test module. A
/// private field read from a child module file, a `pub(crate)` field read from
/// `tests/` (its own crate) and every read the policy cannot place start
/// nothing in either command.
#[test]
fn a_weak_read_of_a_private_or_crate_field_starts_only_where_the_test_can_name_it()
-> Result<(), String> {
    let private = WRITE_BASE.replace("pub count", "count");
    let crate_visible = WRITE_BASE.replace("pub count", "pub(crate) count");
    let inline = |lib: &str, read: &str| {
        format!(
            "{lib}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        let mut c = Counter::new();\n        c.bump();\n{read}\n    }}\n}}\n"
        )
    };
    let weak = "        assert!(c.count > 0);";
    let bump = |lib: &str| lib.replace("self.count = 1;", "self.count = 2;");
    for (label, lib) in [("privinline", &private), ("crateinline", &crate_visible)] {
        let (base, new) = (inline(lib, weak), inline(&bump(lib), weak));
        let started = repo(label, &base, &new, "", true)?;
        if finding_classes(&started.root)? != ["weakly_exposed"] {
            return Err(format!("{label}: expected one weakly_exposed finding"));
        }
        assert_starts_check_recommendation(&started, label)?;
        // The same write read exactly, through a getter, sibling or not at
        // all, starts nothing.
        for (variant, read) in [
            ("strong", "        assert_eq!(c.count, 2);"),
            ("sibling", "        assert!(c.other > 0);"),
            ("none", "        assert!(c.other == 0);"),
            ("eq", "        assert!(c.count == 2);"),
            (
                "alias",
                "        assert!(c.count > 0);\n        let n = c.count;\n        assert_eq!(n, 2);",
            ),
        ] {
            let (base, new) = (inline(lib, read), inline(&bump(lib), read));
            let none = repo(&format!("{label}{variant}"), &base, &new, "", true)?;
            if check_start_id(&none.root)?.is_some() {
                return Err(format!("{label} {variant}: must start nothing"));
            }
            ripr(&none.root, &["repair"])?;
            if attempts(&none.root) != 0 {
                return Err(format!("{label} {variant}: repair started an attempt"));
            }
        }
    }
    // A private field observed through a getter in an inline test: no read of
    // the field, so no seam and no start.
    let getter_lib = private.replace(
        "    pub fn bump",
        "    pub fn count(&self) -> u32 {\n        self.count\n    }\n\n    pub fn bump",
    );
    let getter = "        assert!(c.count() > 0);";
    let (base, new) = (
        inline(&getter_lib, getter),
        inline(&bump(&getter_lib), getter),
    );
    let repo_getter = repo("privgetter", &base, &new, "", true)?;
    if check_start_id(&repo_getter.root)?.is_some() {
        return Err("a getter read of a private field must start nothing".to_string());
    }
    // A test the field is out of reach for: private from a child module file,
    // `pub(crate)` from the integration crate.
    let tests_mod = "use super::*;\n\n#[test]\nfn t() {\n    let mut c = Counter::new();\n    c.bump();\n    assert!(c.count > 0);\n}\n";
    let child = |lib: &str| format!("{lib}\n#[cfg(test)]\nmod tests;\n");
    let (base, new) = (child(&private), child(&bump(&private)));
    let private_child = repo_with_src_files(
        "privchild",
        &base,
        &new,
        "",
        true,
        &[("src/tests.rs", tests_mod)],
    )?;
    if check_start_id(&private_child.root)?.is_some() {
        return Err("a private field read from a child module file must start nothing".to_string());
    }
    let (base, new) = (child(&crate_visible), child(&bump(&crate_visible)));
    let crate_child = repo_with_src_files(
        "cratechild",
        &base,
        &new,
        "",
        true,
        &[("src/tests.rs", tests_mod)],
    )?;
    // The field is nameable there, but a child module file is no test surface
    // repair may edit, so check offers no start either.
    if check_start_id(&crate_child.root)?.is_some() {
        return Err("a child module test file is no editable test surface".to_string());
    }
    let integration =
        write_test("    let mut c = Counter::new();\n    c.bump();\n    assert!(c.count > 0);");
    let crate_integration = repo(
        "crateintegration",
        &crate_visible,
        &bump(&crate_visible),
        &integration,
        true,
    )?;
    if check_start_id(&crate_integration.root)?.is_some() {
        return Err("a pub(crate) field read from tests/ must start nothing".to_string());
    }
    Ok(())
}

/// #11870 review: one test reads the written field weakly and another test of
/// the same owner observes the write exactly through a route that names
/// neither the field nor the first test's binding (a getter, `Display` or
/// `Debug`). The write is already checked exactly, so neither command starts a
/// repair, for a private field (inline tests) and a plain `pub` field alike.
#[test]
fn a_second_test_that_observes_the_write_another_way_withholds_the_start() -> Result<(), String> {
    let extras = "\nimpl Counter {\n    pub fn value(&self) -> u32 {\n        self.count\n    }\n}\n\nimpl std::fmt::Display for Counter {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(f, \"{}\", self.count)\n    }\n}\n\nimpl std::fmt::Debug for Counter {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(f, \"Counter({})\", self.count)\n    }\n}\n";
    let run = "    let mut c = Counter::new();\n    c.bump();\n";
    let weak = format!("#[test]\nfn a() {{\n{run}    assert!(c.count > 0);\n}}\n");
    let observers = [
        ("getter", "    assert_eq!(c.value(), 2);"),
        ("display", "    assert_eq!(c.to_string(), \"2\");"),
        ("capture", "    assert_eq!(format!(\"{c}\"), \"2\");"),
        (
            "debug",
            "    assert_eq!(format!(\"{c:?}\"), \"Counter(2)\");",
        ),
    ];
    for (visibility, field_line) in [("priv", "count"), ("pub", "pub count")] {
        let lib = |text: &str| {
            text.replace("pub count", field_line).replacen(
                "}\n\nimpl Counter",
                &format!("}}\n{extras}\nimpl Counter"),
                1,
            )
        };
        let (base, new) = (
            lib(WRITE_BASE),
            lib(&WRITE_BASE.replace("self.count = 1;", "self.count = 2;")),
        );
        // Control: the weak test alone starts (so the withholding below is
        // the second test's doing).
        let alone = if visibility == "priv" {
            let wrap = |lib: &str| {
                format!(
                    "{lib}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    {}}}\n",
                    weak.replace('\n', "\n    ")
                )
            };
            repo(
                &format!("mixed{visibility}alone"),
                &wrap(&base),
                &wrap(&new),
                "",
                true,
            )?
        } else {
            let test = format!("use fx::Counter;\n\n{weak}");
            repo(&format!("mixed{visibility}alone"), &base, &new, &test, true)?
        };
        assert_starts_check_recommendation(&alone, &format!("{visibility} alone"))?;
        for (name, read) in observers {
            let second = format!("#[test]\nfn b() {{\n{run}{read}\n}}\n");
            let label = format!("mixed{visibility}{name}");
            let mixed = if visibility == "priv" {
                let wrap = |lib: &str| {
                    format!(
                        "{lib}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    {}\n    {}}}\n",
                        weak.replace('\n', "\n    "),
                        second.replace('\n', "\n    ")
                    )
                };
                repo(&label, &wrap(&base), &wrap(&new), "", true)?
            } else {
                let test = format!("use fx::Counter;\n\n{weak}\n{second}");
                repo(&label, &base, &new, &test, true)?
            };
            if check_start_id(&mixed.root)?.is_some() {
                return Err(format!("{label}: check must offer no start"));
            }
            ripr(&mixed.root, &["repair"])?;
            if attempts(&mixed.root) != 0 {
                return Err(format!("{label}: repair started an attempt"));
            }
        }
    }
    Ok(())
}

/// #11870 review round 3: the start fires only when every test that runs the
/// owner is itself a placed weak read. A second test that reaches or observes
/// the write some way the lexical rules do not place (an assertion held in a
/// helper, an `if`/`panic!` or `Err` check, an aliased, iterated or closure
/// receiver, a non-direct call through a helper) withholds, for a private field
/// (inline tests) and a plain `pub` field (`tests/`) alike.
#[test]
fn every_test_that_runs_the_owner_must_be_a_placed_weak_read() -> Result<(), String> {
    let extras = "\nimpl Counter {\n    pub fn value(&self) -> u32 {\n        self.count\n    }\n}\n\nimpl std::fmt::Display for Counter {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(f, \"{}\", self.count)\n    }\n}\n\npub fn make() -> Counter {\n    Counter::new()\n}\n";
    let weak = "#[test]\nfn a() {\n    let mut c = Counter::new();\n    c.bump();\n    assert!(c.count > 0);\n}\n";
    // (label, helper items, second test signature, second test body)
    let cases: [(&str, &str, &str, &str); 7] = [
        (
            "helper",
            "fn check(c: &Counter) {\n    assert_eq!(c.value(), 2);\n}\n",
            "fn b()",
            "    let mut c = Counter::new();\n    c.bump();\n    check(&c);",
        ),
        (
            "ifpanic",
            "",
            "fn b()",
            "    let mut c = Counter::new();\n    c.bump();\n    if c.value() != 2 {\n        panic!(\"bad\");\n    }",
        ),
        (
            "result",
            "",
            "fn b() -> Result<(), String>",
            "    let mut c = Counter::new();\n    c.bump();\n    if c.value() != 2 {\n        return Err(\"bad\".to_string());\n    }\n    Ok(())",
        ),
        (
            "alias",
            "",
            "fn b()",
            "    let mut c = Counter::new();\n    let r = &mut c;\n    r.bump();\n    assert_eq!(c.value(), 2);",
        ),
        (
            "iterated",
            "",
            "fn b()",
            "    let mut cs = vec![Counter::new()];\n    for c in cs.iter_mut() {\n        c.bump();\n    }\n    assert_eq!(cs[0].value(), 2);",
        ),
        (
            "closure",
            "",
            "fn b()",
            "    let mut c = Counter::new();\n    let f = |x: &mut Counter| x.bump();\n    f(&mut c);\n    assert_eq!(c.value(), 2);",
        ),
        (
            "indirect",
            "fn run(c: &mut Counter) {\n    c.bump();\n}\n",
            "fn b()",
            "    let mut c = Counter::new();\n    run(&mut c);\n    assert_eq!(c.to_string(), \"2\");",
        ),
    ];
    let mut escapes: Vec<String> = Vec::new();
    for (visibility, field_line) in [("priv", "count"), ("pub", "pub count")] {
        let lib = |text: &str| {
            text.replace("pub count", field_line).replacen(
                "}\n\nimpl Counter",
                &format!("}}\n{extras}\nimpl Counter"),
                1,
            )
        };
        let base = lib(WRITE_BASE);
        let new = lib(&WRITE_BASE.replace("self.count = 1;", "self.count = 2;"));
        let indent = |text: &str| text.replace('\n', "\n    ");
        for (label, helpers, signature, body) in cases {
            let second = format!("#[test]\n{signature} {{\n{body}\n}}\n");
            let name = format!("every{visibility}{label}");
            let repo_case = if visibility == "priv" {
                let wrap = |lib: &str| {
                    format!(
                        "{lib}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    {}\n    {}\n    {}}}\n",
                        indent(helpers),
                        indent(weak),
                        indent(&second)
                    )
                };
                repo(&name, &wrap(&base), &wrap(&new), "", true)?
            } else {
                let test = format!("use fx::Counter;\n\n{helpers}\n{weak}\n{second}");
                repo(&name, &base, &new, &test, true)?
            };
            if check_start_id(&repo_case.root)?.is_some() {
                escapes.push(format!("{name}: check offered a start"));
            }
            ripr(&repo_case.root, &["repair"])?;
            if attempts(&repo_case.root) != 0 {
                escapes.push(format!("{name}: repair started an attempt"));
            }
        }
        // Runners in another file, found only by the owner's name.
        let other_files: [(&str, &str); 6] = [
            (
                "ufcs",
                "use fx::Counter as C;\n\n#[test]\nfn b() {\n    let mut c = C::new();\n    C::bump(&mut c);\n    assert_eq!(c.value(), 2);\n}\n",
            ),
            (
                "inferred",
                "#[test]\nfn b() {\n    let mut c = fx::make();\n    c.bump();\n    assert_eq!(c.value(), 2);\n}\n",
            ),
            (
                "turbofish",
                "#[test]\nfn b() {\n    let mut c = fx::make();\n    c.bump::<u8>();\n    assert_eq!(c.value(), 2);\n}\n",
            ),
            (
                "foreach",
                "use fx::Counter;\n\n#[test]\nfn b() {\n    let mut v = vec![Counter::new()];\n    v.iter_mut().for_each(Counter::bump);\n    assert_eq!(v[0].value(), 2);\n}\n",
            ),
            (
                "chain",
                "use fx::Counter;\n\nfn h1(c: &mut Counter) {\n    h2(c)\n}\nfn h2(c: &mut Counter) {\n    h3(c)\n}\nfn h3(c: &mut Counter) {\n    h4(c)\n}\nfn h4(c: &mut Counter) {\n    c.bump()\n}\n\n#[test]\nfn b() {\n    let mut c = Counter::new();\n    h1(&mut c);\n    assert_eq!(c.to_string(), \"2\");\n}\n",
            ),
            (
                "macro",
                "use fx::Counter;\n\nmacro_rules! go {\n    ($c:expr) => {\n        $c.bump()\n    };\n}\n\n#[test]\nfn b() {\n    let mut c = Counter::new();\n    go!(c);\n    assert_eq!(c.value(), 2);\n}\n",
            ),
        ];
        for (label, other) in other_files {
            let name = format!("every{visibility}file{label}");
            let case = if visibility == "priv" {
                let wrap = |lib: &str| {
                    format!(
                        "{lib}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    {}}}\n",
                        indent(weak)
                    )
                };
                repo_with_src_files(
                    &name,
                    &wrap(&base),
                    &wrap(&new),
                    "",
                    true,
                    &[("tests/b.rs", other)],
                )?
            } else {
                let test = format!("use fx::Counter;\n\n{weak}");
                repo_with_src_files(&name, &base, &new, &test, true, &[("tests/b.rs", other)])?
            };
            if check_start_id(&case.root)?.is_some() {
                escapes.push(format!("{name}: check offered a start"));
            }
            ripr(&case.root, &["repair"])?;
            if attempts(&case.root) != 0 {
                escapes.push(format!("{name}: repair started an attempt"));
            }
        }
    }
    if escapes.is_empty() {
        Ok(())
    } else {
        Err(escapes.join("; "))
    }
}

/// Splits a command line the way the bound-root quoting writes it, in either
/// host form the renderer emits (`agent::loop_commands::shell_arg_for`):
///
/// - POSIX: single quotes group and `'\''` is a literal quote;
/// - Windows console (`windows_console_quote`): double quotes group, an
///   interior `""` is a literal quote, and a backslash run doubled before the
///   closing quote is halved.
///
/// Whitespace outside quotes separates. #9272: the POSIX-only form fused a
/// double-quoted Windows root with its own space into two broken words.
fn shell_split(command: &str) -> Result<Vec<String>, String> {
    #[derive(Clone, Copy, PartialEq)]
    enum Quote {
        None,
        Single,
        Double,
    }
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote = Quote::None;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (Quote::None, '\'') => {
                quote = Quote::Single;
                started = true;
            }
            (Quote::Single, '\'') => quote = Quote::None,
            (Quote::None, '"') => {
                quote = Quote::Double;
                started = true;
            }
            (Quote::Double, '"') => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current.push('"');
                } else {
                    quote = Quote::None;
                }
            }
            (Quote::Double, '\\') => {
                let mut run = 1;
                while chars.peek() == Some(&'\\') {
                    chars.next();
                    run += 1;
                }
                let closes = chars.peek() == Some(&'"') && {
                    let mut ahead = chars.clone();
                    ahead.next();
                    ahead.peek() != Some(&'"')
                };
                let kept = if closes { run / 2 } else { run };
                current.push_str(&"\\".repeat(kept));
            }
            (Quote::None, '\\') if chars.peek() == Some(&'\'') => {
                chars.next();
                current.push('\'');
                started = true;
            }
            (Quote::None, c) if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (_, c) => {
                current.push(c);
                started = true;
            }
        }
    }
    if quote != Quote::None {
        return Err(format!("unbalanced quote in: {command}"));
    }
    if started {
        words.push(current);
    }
    Ok(words)
}

/// The splitter reads both host forms the renderer writes for a spaced root.
#[test]
fn shell_split_reads_both_bound_root_quoting_forms() -> Result<(), String> {
    let expect = |command: &str, words: &[&str]| -> Result<(), String> {
        let split = shell_split(command)?;
        if split == words {
            Ok(())
        } else {
            Err(format!(
                "{command:?} split into {split:?}, expected {words:?}"
            ))
        }
    };
    // The examples keep `example.test` spellings: a real drive path here is a
    // local-context finding (check-local-context scans test sources too).
    expect(
        "ripr agent stub --root '/tmp/field hint-1' --at src/lib.rs:8",
        &[
            "ripr",
            "agent",
            "stub",
            "--root",
            "/tmp/field hint-1",
            "--at",
            "src/lib.rs:8",
        ],
    )?;
    expect(
        r#"ripr agent stub --root "//example.test/target/ripr-recstart-field hint-2816" --at src/lib.rs:8"#,
        &[
            "ripr",
            "agent",
            "stub",
            "--root",
            "//example.test/target/ripr-recstart-field hint-2816",
            "--at",
            "src/lib.rs:8",
        ],
    )?;
    expect(r"--root 'it'\''s here'", &["--root", "it's here"])?;
    expect(r#"--root "a""b c""#, &["--root", r#"a"b c"#])?;
    expect(
        r#"--root "//work/dir pair\\" next"#,
        &["--root", r"//work/dir pair\", "next"],
    )?;
    expect(
        r#"--root "//work/dir pair/sub""#,
        &["--root", r"//work/dir pair/sub"],
    )?;
    // `windows_console_quote` doubles only the trailing run, so the halving
    // applies only before the closing quote: an interior run, a run before a
    // doubled (literal) quote, and an odd trailing run all keep their count.
    expect(
        r#"--root "//server/share pair\\""#,
        &["--root", r"//server/share pair\"],
    )?;
    expect(r#"--root "a\""b c""#, &["--root", r#"a\"b c"#])?;
    expect(r#"--root "x y\\\\\\""#, &["--root", r"x y\\\"])?;
    expect(r#"--root "a""" next"#, &["--root", r#"a""#, "next"])?;
    if shell_split(r#"--root "unterminated"#).is_ok() {
        return Err("an unterminated double quote must be refused".to_string());
    }
    Ok(())
}

/// #13203 A0: the inline counterpart. A private owner whose file holds one
/// governed `#[cfg(test)]` module (no test in it) has a producer-owned inline
/// proposal. #15926: the owner is a function nothing in the workspace calls,
/// so check prints the same `ripr repair <id>` start that repair takes.
#[test]
fn an_inline_proposal_starts_from_checks_repair_line() -> Result<(), String> {
    const MODULE: &str = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n}\n";
    let base = format!("fn is_adult(age: u32) -> bool {{\n    age > 18\n}}\n{MODULE}");
    let changed = format!("fn is_adult(age: u32) -> bool {{\n    age >= 18\n}}\n{MODULE}");
    let inline = repo("inline-proposal", &base, &changed, "", true)?;
    assert_check_prints_the_start_repair_takes(&inline, "inline proposal")
}

/// Check offers no repair line for the static-limited finding, yet the seam it
/// would have named starts by id.
fn assert_check_prints_the_start_repair_takes(repo: &Repo, label: &str) -> Result<(), String> {
    let root = &repo.root;
    let screen = text(&ripr(root, &["check", "--base", "main"])?.stdout);
    let id = check_start_id(root)?
        .ok_or_else(|| format!("{label}: check must print the repair start:\n{screen}"))?;
    if !screen.contains("Why no path") {
        return Err(format!(
            "{label}: the finding must stay `no path`:\n{screen}"
        ));
    }
    let exposure = ripr(
        root,
        &["check", "--mode", "draft", "--format", "repo-exposure-json"],
    )?;
    let json: serde_json::Value = serde_json::from_slice(&exposure.stdout)
        .map_err(|error| format!("{label}: exposure JSON: {error}"))?;
    let seam_id = json["seams"]
        .as_array()
        .and_then(|seams| seams.iter().find_map(|seam| seam["seam_id"].as_str()))
        .ok_or_else(|| format!("{label}: no seam"))?;
    if seam_id != id {
        return Err(format!(
            "{label}: check's start {id} is not the seam {seam_id}"
        ));
    }
    let started = ripr(root, &["repair", &id])?;
    let (out, err) = (text(&started.stdout), text(&started.stderr));
    if started.status.code() != Some(0) || !out.contains("Ready to repair") || attempts(root) != 1 {
        return Err(format!("{label}: repair by id must start:\n{out}\n{err}"));
    }
    Ok(())
}
