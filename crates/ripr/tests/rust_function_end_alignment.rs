//! #21997 (RIPR-SPEC-0001): code appended after an edited function can take
//! the function's unchanged end (`}`, `Ok(())`) as its own in Git's diff. The
//! edit then reports what it reports without the appended code. Each case is
//! a real Git commit pair read through `check_workspace`.
//!
//! #22053, #22051: the opening line of an added `impl` block or `match` gets
//! no finding beside the findings of what it opens.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .map_err(|error| format!("git {args:?} did not start: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

struct Checked {
    /// The (new-side line, expression) of every finding, in order.
    probes: Vec<(usize, String)>,
    /// The new-side numbers of the lines Git reports as added.
    added: Vec<usize>,
}

/// The findings for the commit that turns `before` into `after`.
fn checked(before: &str, after: &str) -> Result<Checked, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-function-end-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    // `create_dir` refuses a path that already exists, so a directory or link
    // someone else placed there is neither written nor cleaned up.
    std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
    std::fs::create_dir(&root).map_err(|error| format!("create {}: {error}", root.display()))?;
    let repo = TempRepo { root };
    let root = &repo.root;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    write(
        "Cargo.toml",
        "[package]\nname = \"function-end\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", before)?;
    git(root, &["init", "-q"])?;
    git(root, &["config", "core.autocrlf", "false"])?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-q", "-m", "before"])?;
    write("src/lib.rs", after)?;
    git(root, &["commit", "-q", "-a", "-m", "after"])?;
    let patch = git(root, &["diff", "-U99999", "HEAD~1", "HEAD"])?;
    let mut line = 0;
    let mut added = Vec::new();
    for text in patch.lines().skip_while(|text| !text.starts_with("@@")) {
        if text.starts_with('+') || text.starts_with(' ') {
            line += 1;
        }
        if text.starts_with('+') {
            added.push(line);
        }
    }
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: Some("HEAD~1".to_string()),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let mut probes = output
        .findings
        .iter()
        .map(|finding| {
            (
                finding.probe.location.line,
                finding.probe.expression.clone(),
            )
        })
        .collect::<Vec<_>>();
    probes.sort();
    Ok(Checked { probes, added })
}

const METHOD: &str = "pub struct V(pub u64);\nimpl V {\n    pub fn scaled(&self) -> u64 {\n        self.0 * 2\n    }\n}\n";
const FREE: &str = "pub fn twice(x: u64) -> u64 {\n    x * 2\n}\n";
const RESULT: &str = "pub struct P(pub u64);\nimpl P {\n    pub fn set(&mut self, x: u64) -> Result<(), String> {\n        self.0 = x + 2;\n        Ok(())\n    }\n}\n";

fn edited(before: &str) -> String {
    before
        .replace("* 2", "* 3")
        .replace("+ 2", "+ 3")
        .replace("+= 2", "+= 3")
}

/// `before` edited alone, and edited with `appended` after it, report the
/// same findings. `end` is a line of the function's own end that Git must
/// report as added, so each case keeps reproducing the fault.
fn assert_append_adds_nothing(before: &str, appended: &str, end: usize) -> Result<(), String> {
    let after = edited(before);
    let alone = checked(before, &after)?;
    let with = checked(before, &format!("{after}{appended}"))?;
    if !with.added.contains(&end) {
        return Err(format!("git did not report line {end}: {:?}", with.added));
    }
    if alone.probes.is_empty() || alone.probes != with.probes {
        return Err(format!(
            "edited alone {:?}, with appended code {:?}",
            alone.probes, with.probes
        ));
    }
    Ok(())
}

/// The issue's shape, and the same with a blank line and a helper.
#[test]
fn a_test_module_after_an_edited_method_adds_no_finding() -> Result<(), String> {
    let module = "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn scales() {\n        let v = V(2);\n        let got = v.scaled();\n        assert_eq!(got, 6);\n    }\n}\n";
    assert_append_adds_nothing(METHOD, module, 5)?;
    assert_append_adds_nothing(METHOD, &format!("\n{module}"), 5)?;
    let helper = module.replace(
        "    #[test]",
        "    fn make() -> V {\n        V(2)\n    }\n    #[test]",
    );
    assert_append_adds_nothing(METHOD, &helper, 5)?;
    // A test is often named after what it tests.
    let named = module.replace("fn scales()", "fn scaled()");
    assert_append_adds_nothing(METHOD, &named, 5)?;
    let other_type = "pub struct W(pub u64);\nimpl W {\n    pub fn scaled(&self) -> u64 {\n        self.0 + 7\n    }\n}\n";
    let found = checked(METHOD, &format!("{}{other_type}", edited(METHOD)))?;
    if found.added.contains(&5) && found.probes.iter().all(|(line, _)| *line != 5) {
        return Ok(());
    }
    Err(format!("{:?}, git added {:?}", found.probes, found.added))
}

/// The free function's old line `x * 2` was also reported beside its edit.
#[test]
fn a_test_after_an_edited_free_function_adds_no_finding() -> Result<(), String> {
    let test = "\n#[test]\nfn doubles() {\n    let got = twice(2);\n    assert_eq!(got, 6);\n}\n";
    assert_append_adds_nothing(FREE, test, 3)?;
    let module = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn doubles() {\n        assert_eq!(twice(2), 6);\n    }\n}\n";
    assert_append_adds_nothing(FREE, module, 3)
}

/// A test that returns a `Result` also ends with `Ok(())`.
#[test]
fn an_unchanged_ok_tail_is_not_a_changed_return() -> Result<(), String> {
    let module = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn sets() -> Result<(), String> {\n        let mut p = P(0);\n        p.set(1)?;\n        assert_eq!(p.0, 4);\n        Ok(())\n    }\n}\n";
    assert_append_adds_nothing(RESULT, module, 5)
}

/// Git spells the carriage return of a CRLF file in its added lines.
#[test]
fn a_crlf_file_reads_the_same() -> Result<(), String> {
    let module = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn scales() {\n        assert_eq!(super::V(2).scaled(), 6);\n    }\n}\n";
    assert_append_adds_nothing(
        &METHOD.replace('\n', "\r\n"),
        &module.replace('\n', "\r\n"),
        5,
    )
}

/// The appended function's end is the new code, so its `Ok(())` is reported
/// in place of the edited function's.
#[test]
fn an_appended_production_function_keeps_its_own_end() -> Result<(), String> {
    let before = "pub fn a(x: &mut u64) -> Result<(), String> {\n    *x += 2;\n    Ok(())\n}\n";
    let after = format!(
        "{}\npub fn b(x: &mut u64) -> Result<(), String> {{\n    *x -= 1;\n    Ok(())\n}}\n",
        edited(before)
    );
    let found = checked(before, &after)?;
    let lines = found
        .probes
        .iter()
        .map(|(line, _)| *line)
        .collect::<Vec<_>>();
    if !found.added.contains(&3) || lines != [2, 7, 8] {
        return Err(format!(
            "added {:?}, probes {:?}",
            found.added, found.probes
        ));
    }
    Ok(())
}

fn assert_reports(before: &str, after: &str, line: usize) -> Result<(), String> {
    let found = checked(before, after)?;
    if found.probes.iter().any(|(probed, _)| *probed == line) {
        return Ok(());
    }
    Err(format!("line {line} is not reported: {:?}", found.probes))
}

/// Control: `log();` was deleted from `go`, and Git matches the old one with
/// the test's own `log();`. No removed line shows the deletion, so the added
/// end of `go` is the only sign of it.
#[test]
fn a_deleted_statement_the_test_repeats_is_still_reported() -> Result<(), String> {
    let before = "fn log() {}\npub fn go(x: &mut u64) {\n    *x += 1;\n    log();\n}\n";
    let after = "fn log() {}\npub fn go(x: &mut u64) {\n    *x += 1;\n}\n\n#[test]\nfn t() {\n    let mut a = 1;\n    go(&mut a);\n    log();\n}\n";
    assert_reports(before, after, 4)
}

/// Control: a value deleted at the end of a method, with new code after it
/// that shares a word with it (`self`).
#[test]
fn a_deleted_last_value_is_still_reported() -> Result<(), String> {
    let before = "#[derive(Copy)]\npub struct V(pub u64);\nimpl Clone for V {\n    fn clone(&self) -> Self {\n        *self\n    }\n}\n";
    let after = format!(
        "{}\npub struct W(pub u64);\nimpl W {{\n    pub fn zero(&self) -> bool {{\n        match self.0 {{\n            0 => true,\n            _ => false,\n        }}\n    }}\n}}\n",
        before.replace("        *self\n", "")
    );
    let found = checked(before, &after)?;
    if !found.added.contains(&5) || !found.probes.contains(&(5, "*self".to_string())) {
        return Err(format!(
            "added {:?}, probes {:?}",
            found.added, found.probes
        ));
    }
    Ok(())
}

/// Control: a brace that moved existing code into a branch.
#[test]
fn a_moved_branch_end_is_still_reported() -> Result<(), String> {
    let before = "fn b() {}\nfn c() {}\npub fn g(a: bool) {\nif a {\nb();\n}\nc();\n}\n";
    let after = "fn b() {}\nfn c() {}\npub fn g(a: bool) {\nif a {\nb();\nc();\n}\n}\n#[test]\nfn t() {\ng(true);\n}\n";
    assert_reports(before, after, 8)?;
    let before =
        "pub fn g(a: bool, n: &mut u8) {\n    if a {\n        *n += 1;\n    }\n    *n += 2;\n}\n";
    let after = "pub fn g(a: bool, n: &mut u8) {\n    if a {\n        *n += 1;\n    } else {\n    *n += 2;\n    }\n}\n#[test]\nfn t() {\n    let mut n = 0;\n    if n == 0 {\n        g(true, &mut n);\n    }\n}\n";
    assert_reports(before, after, 4)?;
    assert_reports(before, after, 6)
}

const KIND: &str = "pub enum V {\n    Red,\n    Blue,\n    Num(u32),\n}\n";

fn lines_reported(before: &str, after: &str) -> Result<Vec<usize>, String> {
    let mut lines = checked(before, after)?
        .probes
        .into_iter()
        .map(|(line, _)| line)
        .collect::<Vec<_>>();
    lines.dedup();
    Ok(lines)
}

fn assert_lines(before: &str, after: &str, expected: &[usize]) -> Result<(), String> {
    let found = lines_reported(before, after)?;
    if found == expected {
        return Ok(());
    }
    Err(format!(
        "expected {expected:?}, found {found:?} in:\n{after}"
    ))
}

/// The arms are reported on their own lines, tested or not.
#[test]
fn an_added_impl_and_match_report_only_what_they_open() -> Result<(), String> {
    let method = "impl V {\n    pub fn code(&self) -> u32 {\n        match self {\n            V::Red => 2,\n            _ => 9,\n        }\n    }\n}\n";
    assert_lines(KIND, &format!("{KIND}{method}"), &[9, 10])?;
    let test = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn codes() {\n        assert_eq!(V::Red.code(), 2);\n        assert_eq!(V::Blue.code(), 9);\n    }\n}\n";
    assert_lines(KIND, &format!("{KIND}{method}{test}"), &[9, 10])?;
    let by_value = method.replace("match self", "match *self");
    assert_lines(KIND, &format!("{KIND}{by_value}"), &[9, 10])?;
    // One `match` inside another, each on a line of its own.
    let nested = "pub fn pick(a: u8, b: u8) -> u8 {\n    match a {\n        0 => {\n            match b {\n                0 => 1,\n                _ => 2,\n            }\n        }\n        _ => 3,\n    }\n}\n";
    assert_lines(KIND, &format!("{KIND}{nested}"), &[8, 10, 11, 14])
}

/// Controls: the probe on the opening line is the only one the rest of that
/// line has, or an arm has none of its own.
#[test]
fn an_opening_line_that_holds_more_is_still_reported() -> Result<(), String> {
    for added in [
        // The arm `4` has no other finding, so `match a` stays with it.
        "pub fn f(a: u8, b: u8) -> u8 {\n    match a {\n        4 => match b {\n            0 => 11,\n            _ => 12,\n        },\n        _ => 30,\n    }\n}\n",
        "pub fn f(t: &mut u8, k: u8) {\n    *t += match k {\n        0 => 3,\n        _ => 4,\n    };\n}\n",
        "pub fn f(k: u8) -> u8 {\n    let x = match k {\n        0 => 3,\n        _ => 4,\n    };\n    x\n}\n",
        // The arm `4` holds only a finding about what its body does.
        "pub fn f(a: u8, b: u8) -> u8 {\n    match a {\n        #[cfg(not(feature = \"z\"))]\n        4 => if b == 0 { 11 } else { 12 },\n        _ => 30,\n    }\n}\n",
        "pub fn f(a: u8, b: u8) -> u8 {\n    match a {\n        4 => return match b {\n            0 => 11,\n            _ => 12,\n        },\n        _ => 30,\n    }\n}\n",
        // The scrutinee computes inside its path.
        "pub fn f() -> usize {\n    match <[u8; 2 * 3]>::LEN {\n        6 => 1,\n        _ => 2,\n    }\n}\n",
        // Two arms on one line: one finding cannot speak for both.
        "pub fn f(k: u8) -> u8 {\n    match k {\n        0 => 10, 1 => 11,\n        _ => 12,\n    }\n}\n",
    ] {
        assert_reports(KIND, &format!("{KIND}{added}"), 7)?;
    }
    let nested = "pub fn f(a: u8, b: u8) -> u8 {\n    match a {\n        4 => match b {\n            0 => 11,\n            _ => 12,\n        },\n        _ => 30,\n    }\n}\n";
    assert_reports(KIND, &format!("{KIND}{nested}"), 8)?;
    let gated = "impl V {\n    #![cfg(feature = \"z\")]\n    pub fn a(&self) -> u32 {\n        11\n    }\n}\n";
    assert_reports(KIND, &format!("{KIND}{gated}"), 6)?;
    let items = "impl V {\n    pub fn a(&self) -> u32 { 11 } pub fn b(&self) -> u32 { 22 }\n}\n";
    assert_reports(KIND, &format!("{KIND}{items}"), 6)
}

/// Controls: the opening line can carry a change of its own.
#[test]
fn an_opening_line_that_can_change_a_result_is_still_reported() -> Result<(), String> {
    let chosen = |name: &str| {
        format!(
            "pub fn f(a: u8, b: u8) -> u8 {{\n    match {name} {{\n        0 => 1,\n        _ => 2,\n    }}\n}}\n"
        )
    };
    // The scrutinee of an existing function changed.
    assert_lines(&chosen("a"), &chosen("b"), &[2])?;
    // It changed while the function moved below another one.
    let other = "pub fn one(q: &str) -> usize {\n    q.len() + 77\n}\npub fn two(q: &str) -> usize {\n    q.len() + 78\n}\n";
    let before = format!("{}{other}", chosen("a"));
    let after = format!("{other}{}", chosen("b"));
    assert_reports(&before, &after, 8)?;
    // It computes something.
    assert_reports(KIND, &format!("{KIND}{}", chosen("a / 2")), 7)?;
    let through = "pub fn f(a: Box<u8>) -> u8 {\n    match *a {\n        0 => 1,\n        _ => 2,\n    }\n}\n";
    assert_reports(KIND, &format!("{KIND}{through}"), 7)?;
    let sized = "pub struct Buffer<const N: usize>;\n";
    let block = "impl Buffer<{ 2 * 3 }> {\n    pub fn one(&self) -> u32 {\n        1\n    }\n}\n";
    assert_reports(sized, &format!("{sized}{block}"), 2)?;
    // The block implements a trait, or wraps a function that was there.
    let dropped =
        "impl Drop for V {\n    fn drop(&mut self) {\n        println!(\"x\");\n    }\n}\n";
    assert_reports(KIND, &format!("{KIND}{dropped}"), 6)?;
    let free = "pub struct A;\npub fn go(a: u8) -> u8 {\n    a + 1\n}\n";
    let wrapped = "pub struct A;\nimpl A {\npub fn go(a: u8) -> u8 {\n    a + 1\n}\n}\n";
    assert_reports(free, wrapped, 2)
}

/// Controls: what happens after the last arm is no arm's finding. Each line
/// here opens a `match` that something else continues.
#[test]
fn a_finding_on_what_follows_the_arms_is_kept() -> Result<(), String> {
    let base =
        "fn pa(s: &str) -> Result<u8, String> {\n    s.parse().map_err(|_| s.to_string())\n}\n";
    for (added, kept) in [
        (
            "pub fn f(k: bool, s: &str) -> Result<u8, String> {\n    let v = match k {\n        true => pa(s),\n        false => pa(\"4\"),\n    }?;\n    Ok(v)\n}\n",
            "}?",
        ),
        (
            "pub fn f(k: u8, n: u8) -> bool {\n    let over = match k {\n        0 => 10,\n        _ => 20,\n    } >= n;\n    over\n}\n",
            "} >= n",
        ),
        (
            "pub fn f(k: u8, a: &mut Vec<u8>, b: &mut Vec<u8>) -> u8 {\n    match k {\n        0 => a,\n        _ => b,\n    }.push(k);\n    k\n}\n",
            "}.push(k)",
        ),
    ] {
        let found = checked(base, &format!("{base}{added}"))?.probes;
        if !found
            .iter()
            .any(|(line, text)| *line == 5 && text.contains(kept))
        {
            return Err(format!("no finding holds `{kept}`: {found:?}"));
        }
    }
    Ok(())
}

/// Control: `A::code` was edited and copied to `B`. Git matches the old text
/// with the copy, so the edited one reads as wholly added, however its name is
/// spelled and also when the edited one was renamed.
#[test]
fn an_edited_method_with_a_copy_beside_it_keeps_its_match() -> Result<(), String> {
    let method = |owner: &str, name: &str, value: &str| {
        format!(
            "impl {owner} {{\n    pub fn {name}(a: u8, b: u8) -> u8 {{\n        match {value} {{\n            0 => 1,\n            _ => 2,\n        }}\n    }}\n}}\n"
        )
    };
    let types = "pub struct A;\npub struct B;\n";
    for (old, new) in [
        ("code", "code"),
        ("code", "r#code"),
        ("r#type", "r#type"),
        ("code", "renamed"),
    ] {
        let before = format!("{types}{}", method("A", old, "a"));
        let after = format!(
            "{types}{}\n{}",
            method("B", old, "a"),
            method("A", new, "b")
        );
        let found = checked(&before, &after)?;
        if !found.added.contains(&14) || !found.probes.contains(&(14, "match b".to_string())) {
            return Err(format!(
                "{old} to {new}: added {:?}, probes {:?}",
                found.added, found.probes
            ));
        }
    }
    Ok(())
}

/// Control: the old text of `store` went to a second `store`, and the first is
/// empty now. Its own opening line is the only sign of that.
#[test]
fn a_function_emptied_beside_a_new_namesake_is_still_reported() -> Result<(), String> {
    let store = |target: &str, body: &str| {
        format!("#[cfg({target})]\npub fn store(c: &std::cell::Cell<u64>, x: u64) {{\n{body}}}\n")
    };
    let full = |factor: u8| format!("    let v = x + 1;\n    c.set(v * {factor});\n");
    let before = store("unix", &full(2));
    let after = format!("{}{}", store("windows", &full(3)), store("unix", ""));
    assert_reports(&before, &after, 7)?;
    // An unchanged test of the same name is neither of the two.
    let test = "#[cfg(test)]\nmod tests {\n    #[wasm_bindgen_test]\n    fn store() {\n        super::store(&std::cell::Cell::new(1), 2);\n    }\n}\n";
    assert_reports(&format!("{before}{test}"), &format!("{after}{test}"), 7)
}

/// The old text went to a function of the same name in another place, and its
/// own function is empty below, under its old name or a new one.
#[test]
fn a_function_emptied_below_a_namesake_elsewhere_is_still_reported() -> Result<(), String> {
    let store = |owner: &str, name: &str, body: &str| {
        format!("{owner} {{\n    fn {name}() {{\n{body}    }}\n}}\n")
    };
    let full = |factor: u8| format!("        let n = 2;\n        crate::bump(n * {factor});\n");
    let types = "pub struct A;\npub struct B;\n";
    let before = format!("{types}{}", store("impl A", "store", &full(3)));
    for name in ["store", "save"] {
        let empty = store("impl A", name, "");
        let other = store("impl B", "store", &full(4));
        assert_reports(&before, &format!("{types}{other}{empty}"), 10)?;
        let test = other
            .replace("impl B {", "#[cfg(test)]\nmod tests {")
            .replace("    fn", "    #[test]\n    fn");
        assert_reports(&before, &format!("{types}{test}{empty}"), 12)?;
        let of_trait = |text: &str| text.replace("impl ", "pub trait T");
        let after = of_trait(&format!("{types}{other}{empty}"));
        assert_reports(&of_trait(&before), &after, 10)?;
    }
    Ok(())
}
