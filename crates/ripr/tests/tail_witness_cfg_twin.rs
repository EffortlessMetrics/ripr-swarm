//! #15198: non-constant whole-body direct-return tail witnesses must ask
//! the shared `owner_may_be_swapped` gate before crediting propagation.

use ripr::domain::StageState;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-tail-witness-cfg-twin-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"tail-witness-cfg\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write src/lib.rs failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn patch_replacing_line(items: &str, line: usize, old: &str, new: &str) -> String {
    let lines: Vec<&str> = items.lines().collect();
    let total = lines.len();
    let mut body = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{total} +1,{total} @@\n"
    );
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == line {
            let before = text.replace(new, old);
            body.push_str(&format!("-{before}\n+{text}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    body
}

fn finding_matching(
    findings: &[Finding],
    line: usize,
    expression_contains: &str,
) -> Result<Finding, String> {
    let mut matching = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue
            && finding.probe.location.line == line
            && finding.probe.expression.contains(expression_contains)
    });
    match (matching.next(), matching.next()) {
        (Some(finding), None) => Ok(finding.clone()),
        other => Err(format!(
            "premise: one return_value finding on line {line} matching {expression_contains:?}, got {other:?} in {findings:?}"
        )),
    }
}

fn analyze(
    production: &str,
    tests: &str,
    line: usize,
    needle: &str,
    old: &str,
    new: &str,
) -> Result<Finding, String> {
    let lib = format!("{production}\n{tests}");
    let patch = patch_replacing_line(production, line, old, new);
    let findings = TempRepo::create(&lib, &patch)?.findings()?;
    finding_matching(&findings, line, needle)
}

fn assert_credited(
    production: &str,
    tests: &str,
    line: usize,
    needle: &str,
    old: &str,
    new: &str,
) -> Result<(), String> {
    let finding = analyze(production, tests, line, needle, old, new)?;
    assert!(
        matches!(
            finding.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ),
        "{finding:?}"
    );
    assert_eq!(finding.ripr.propagate.state, StageState::Yes, "{finding:?}");
    Ok(())
}

fn assert_not_credited(
    production: &str,
    tests: &str,
    line: usize,
    needle: &str,
    old: &str,
    new: &str,
) -> Result<(), String> {
    let finding = analyze(production, tests, line, needle, old, new)?;
    assert!(
        !matches!(
            finding.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ),
        "{finding:?}"
    );
    assert_eq!(
        finding.ripr.propagate.state,
        StageState::Unknown,
        "{finding:?}"
    );
    assert!(
        finding.ripr.propagate.summary.contains("cfg_gated_owner"),
        "{finding:?}"
    );
    assert_eq!(finding.ripr.reach.state, StageState::Yes, "{finding:?}");
    assert_eq!(
        finding.class,
        ExposureClass::PropagationUnknown,
        "{finding:?}"
    );
    Ok(())
}

const FORMAT_TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_format_tail() {
        assert_eq!(ready(), \"a2\");
    }
}
";

const CONCAT_TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_concat_tail() {
        assert_eq!(ready(), \"a2\");
    }
}
";

const OK_TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_ok_tail() {
        assert_eq!(ready().unwrap(), 2);
    }
}
";

const EARLY_RETURN_TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_early_return() {
        assert_eq!(ready(true), 2);
    }
}
";

const PATH_TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_path_tail() {
        assert_eq!(ready(), u32::MAX);
    }
}
";

const MAP_TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_map_tail() {
        assert_eq!(ready(Ok(3)), Ok(6));
    }
}
";

#[test]
fn format_tail_plain_control_keeps_credit() -> Result<(), String> {
    let production = "pub fn ready() -> String {\n    format!(\"a{}\", 2)\n}";
    assert_credited(production, FORMAT_TESTS, 2, "format!", "1", "2")
}

#[test]
fn format_tail_cfg_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(not(test))]\npub fn ready() -> String {\n    format!(\"a{}\", 2)\n}\n\n#[cfg(test)]\npub fn ready() -> String {\n    format!(\"a{}\", 2)\n}";
    assert_not_credited(production, FORMAT_TESTS, 3, "format!", "1", "2")
}

#[test]
fn concat_tail_plain_control_keeps_credit() -> Result<(), String> {
    let production = "pub fn ready() -> &'static str {\n    concat!(\"a\", \"2\")\n}";
    assert_credited(production, CONCAT_TESTS, 2, "concat!", "1", "2")
}

#[test]
fn concat_tail_cfg_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(not(test))]\npub fn ready() -> &'static str {\n    concat!(\"a\", \"2\")\n}\n\n#[cfg(test)]\npub fn ready() -> &'static str {\n    concat!(\"a\", \"2\")\n}";
    assert_not_credited(production, CONCAT_TESTS, 3, "concat!", "1", "2")
}

#[test]
fn ok_tail_plain_control_keeps_credit() -> Result<(), String> {
    let production = "pub fn ready() -> Result<i32, ()> {\n    Ok(2)\n}";
    assert_credited(production, OK_TESTS, 2, "Ok(", "1", "2")
}

#[test]
fn ok_tail_cfg_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(not(test))]\npub fn ready() -> Result<i32, ()> {\n    Ok(2)\n}\n\n#[cfg(test)]\npub fn ready() -> Result<i32, ()> {\n    Ok(2)\n}";
    assert_not_credited(production, OK_TESTS, 3, "Ok(", "1", "2")
}

#[test]
fn early_return_plain_control_keeps_credit() -> Result<(), String> {
    let production =
        "pub fn ready(flag: bool) -> i32 {\n    if flag {\n        return 2;\n    }\n    7\n}";
    assert_credited(production, EARLY_RETURN_TESTS, 3, "return", "1", "2")
}

#[test]
fn early_return_cfg_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(not(test))]\npub fn ready(flag: bool) -> i32 {\n    if flag {\n        return 2;\n    }\n    7\n}\n\n#[cfg(test)]\npub fn ready(flag: bool) -> i32 {\n    if flag {\n        return 2;\n    }\n    7\n}";
    assert_not_credited(production, EARLY_RETURN_TESTS, 4, "return", "1", "2")
}

#[test]
fn path_tail_plain_control_keeps_credit() -> Result<(), String> {
    let production = "pub fn ready() -> u32 {\n    u32::MAX\n}";
    assert_credited(production, PATH_TESTS, 2, "u32::", "MIN", "MAX")
}

/// Main read this one `exposed` although the test runs the other twin.
#[test]
fn path_tail_cfg_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(not(test))]\npub fn ready() -> u32 {\n    u32::MAX\n}\n\n#[cfg(test)]\npub fn ready() -> u32 {\n    u32::MAX\n}";
    assert_not_credited(production, PATH_TESTS, 3, "u32::", "MIN", "MAX")
}

#[test]
fn result_map_tail_plain_control_keeps_credit() -> Result<(), String> {
    let production = "pub fn ready(x: Result<u32, u32>) -> Result<u32, u32> {\n    x.map(double)\n}\n\nfn double(v: u32) -> u32 {\n    v * 2\n}\n\nfn triple(v: u32) -> u32 {\n    v * 3\n}";
    assert_credited(production, MAP_TESTS, 2, "map", "triple", "double")
}

#[test]
fn result_map_tail_cfg_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(not(test))]\npub fn ready(x: Result<u32, u32>) -> Result<u32, u32> {\n    x.map(double)\n}\n\n#[cfg(test)]\npub fn ready(x: Result<u32, u32>) -> Result<u32, u32> {\n    x.map(double)\n}\n\nfn double(v: u32) -> u32 {\n    v * 2\n}\n\nfn triple(v: u32) -> u32 {\n    v * 3\n}";
    assert_not_credited(production, MAP_TESTS, 3, "map", "triple", "double")
}

const COMPUTED_TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pins_computed_tail() {
        assert_eq!(ready(3), 5);
    }
}
";

#[test]
fn computed_tail_plain_control_keeps_credit() -> Result<(), String> {
    let production = "pub fn ready(x: u32) -> u32 {\n    x + 2\n}";
    assert_credited(production, COMPUTED_TESTS, 2, "x + 2", "x + 1", "x + 2")
}

#[test]
fn computed_tail_cfg_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(not(test))]\npub fn ready(x: u32) -> u32 {\n    x + 2\n}\n\n#[cfg(test)]\npub fn ready(x: u32) -> u32 {\n    x + 2\n}";
    assert_not_credited(production, COMPUTED_TESTS, 3, "x + 2", "x + 1", "x + 2")
}

/// A gated owner with no twin in its file: nothing can run in its place, so
/// the gate alone does not withdraw a computed tail's reading. A same-named
/// function on another path is not a twin either.
#[test]
fn computed_tail_without_a_same_path_twin_keeps_credit() -> Result<(), String> {
    let production = "#[cfg(unix)]\npub fn ready(x: u32) -> u32 {\n    x + 2\n}\n\npub mod other {\n    pub fn ready(x: u32) -> u32 {\n        x + 9\n    }\n}";
    assert_credited(production, COMPUTED_TESTS, 3, "x + 2", "x + 1", "x + 2")
}

/// `From<A>` and `From<crate::A>` are one path: the twin impl is found
/// although its header is spelled differently.
#[test]
fn computed_tail_in_a_differently_spelled_twin_impl_is_not_credited() -> Result<(), String> {
    let production = "pub struct A(pub u32);\n#[cfg(not(test))]\nimpl From<A> for u32 {\n    fn from(x: A) -> u32 {\n        x.0 + 2\n    }\n}\n#[cfg(test)]\nimpl From<crate::A> for u32 {\n    fn from(x: crate::A) -> u32 {\n        x.0 + 2\n    }\n}";
    let tests = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts() {
        assert_eq!(u32::from(A(3)), 5);
    }
}
";
    assert_not_credited(production, tests, 5, "x.0 + 2", "x.0 + 1", "x.0 + 2")
}
