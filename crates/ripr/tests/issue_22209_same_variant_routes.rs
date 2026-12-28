//! Repro and regression for #22209: exact error pins must stay `weakly_exposed`
//! when the test input takes another exit returning the same variant.

use ripr::{
    CheckInput, CheckOutput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"issue22209\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[workspace]\n";

fn forward_lib() -> &'static str {
    r#"#[derive(Debug, PartialEq)]
pub enum E {
    Bad,
    Worse,
}

pub fn check(x: i32) -> Result<i32, E> {
    if x == 98 {
        return Err(E::Bad);
    }
    if x == 2 {
        return Err(E::Bad);
    }
    Ok(x)
}

pub fn run(x: i32) -> Result<i32, E> {
    check(x)
}
"#
}

fn receiver_lib() -> &'static str {
    r#"#[derive(Debug, PartialEq, Default)]
pub struct P {
    pub q: i32,
}

#[derive(Debug, PartialEq)]
pub enum E {
    Bad,
    Worse,
}

impl P {
    pub fn check(&self, x: i32) -> Result<i32, E> {
        if x == 98 {
            return Err(E::Bad);
        }
        if x == 2 {
            return Err(E::Bad);
        }
        Ok(x)
    }
}
"#
}

fn integration_test(assertion: &str) -> String {
    format!(
        "use issue22209::{{check, run, E, P}};\n\n#[test]\nfn rejects() {{\n    {assertion}\n}}\n"
    )
}

const FORWARD_CHANGED_LINE: usize = 12;
const RECEIVER_CHANGED_LINE: usize = 18;
const OLD_LINE: &str = "        return Err(E::Worse);";

fn single_line_diff(source: &str, changed_line: usize) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut body = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index + 1 == changed_line {
            body.push_str(&format!("-{OLD_LINE}\n+{line}\n"));
        } else {
            body.push_str(&format!(" {line}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{body}",
        count = lines.len()
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn with_workspace(lib: &str, test: &str, changed_line: usize) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-issue-22209-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("mkdir tests: {error}"))?;
        std::fs::write(root.join("Cargo.toml"), MANIFEST)
            .map_err(|error| format!("write manifest: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write lib: {error}"))?;
        std::fs::write(root.join("tests/t.rs"), test)
            .map_err(|error| format!("write test: {error}"))?;
        std::fs::write(root.join("diff.patch"), single_line_diff(lib, changed_line))
            .map_err(|error| format!("write diff: {error}"))?;
        Ok(Self { root })
    }

    fn check(&self) -> Result<CheckOutput, String> {
        check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn finding_at(
    output: &CheckOutput,
    line: usize,
    family: ProbeFamily,
) -> Result<&ripr::Finding, String> {
    output
        .findings
        .iter()
        .find(|finding| finding.probe.location.line == line && finding.probe.family == family)
        .ok_or_else(|| format!("no {family:?} finding on line {line}"))
}

fn assert_weakly_exposed(
    output: &CheckOutput,
    line: usize,
    family: ProbeFamily,
    label: &str,
) -> Result<(), String> {
    let finding = finding_at(output, line, family)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{label}: expected weakly_exposed, got {:?} discriminate={:?}",
        finding.class,
        finding.ripr.reveal.discriminate
    );
    Ok(())
}

fn assert_exposed(
    output: &CheckOutput,
    line: usize,
    family: ProbeFamily,
    label: &str,
) -> Result<(), String> {
    let finding = finding_at(output, line, family)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{label}: expected exposed, got {:?}",
        finding.class
    );
    Ok(())
}

#[test]
fn direct_call_control_is_weakly_exposed() -> Result<(), String> {
    let repo = TempRepo::with_workspace(
        forward_lib(),
        &integration_test("assert_eq!(check(98), Err(E::Bad));"),
        FORWARD_CHANGED_LINE,
    )?;
    let output = repo.check()?;
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        assert_weakly_exposed(&output, FORWARD_CHANGED_LINE, family, "direct check(98)")?;
    }
    Ok(())
}

#[test]
fn reversed_assert_eq_operand_order_is_weakly_exposed() -> Result<(), String> {
    let repo = TempRepo::with_workspace(
        forward_lib(),
        &integration_test("assert_eq!(Err(E::Bad), run(98));"),
        FORWARD_CHANGED_LINE,
    )?;
    let output = repo.check()?;
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        assert_weakly_exposed(
            &output,
            FORWARD_CHANGED_LINE,
            family,
            "reversed assert_eq Err, run(98)",
        )?;
    }
    Ok(())
}

#[test]
fn forwarding_caller_is_weakly_exposed() -> Result<(), String> {
    let repo = TempRepo::with_workspace(
        forward_lib(),
        &integration_test("assert_eq!(run(98), Err(E::Bad));"),
        FORWARD_CHANGED_LINE,
    )?;
    let output = repo.check()?;
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        assert_weakly_exposed(&output, FORWARD_CHANGED_LINE, family, "forwarding run(98)")?;
    }
    Ok(())
}

#[test]
fn built_receiver_is_weakly_exposed() -> Result<(), String> {
    let repo = TempRepo::with_workspace(
        receiver_lib(),
        &integration_test("assert_eq!(P::default().check(98), Err(E::Bad));"),
        RECEIVER_CHANGED_LINE,
    )?;
    let output = repo.check()?;
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        assert_weakly_exposed(
            &output,
            RECEIVER_CHANGED_LINE,
            family,
            "P::default().check(98)",
        )?;
    }
    Ok(())
}

#[test]
fn forwarding_caller_changed_exit_stays_exposed() -> Result<(), String> {
    let repo = TempRepo::with_workspace(
        forward_lib(),
        &integration_test("assert_eq!(run(2), Err(E::Bad));"),
        FORWARD_CHANGED_LINE,
    )?;
    let output = repo.check()?;
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        assert_exposed(&output, FORWARD_CHANGED_LINE, family, "forwarding run(2)")?;
    }
    Ok(())
}

#[test]
fn built_receiver_changed_exit_stays_exposed() -> Result<(), String> {
    let repo = TempRepo::with_workspace(
        receiver_lib(),
        &integration_test("assert_eq!(P::default().check(2), Err(E::Bad));"),
        RECEIVER_CHANGED_LINE,
    )?;
    let output = repo.check()?;
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        assert_exposed(
            &output,
            RECEIVER_CHANGED_LINE,
            family,
            "P::default().check(2)",
        )?;
    }
    Ok(())
}
