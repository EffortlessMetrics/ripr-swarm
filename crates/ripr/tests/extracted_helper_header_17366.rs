//! #17366: extracting a helper out of a generic function leaves the old
//! function's header untouched, but git aligns that header with the new
//! helper. The old function's `where` clause then reads as added lines and
//! the helper's `fn` line as added while part of its body is context. Each
//! seeded a `static_unknown` probe no test can close, so `verify` stayed
//! refused with `gaps=0` and the agent loop could never reach DONE.
//!
//! Base source now decides both: a header whose tokens match the base
//! function of the same name is unchanged, and a function base source does
//! not hold has a new header. A real bound change and a changed signature of
//! a function that exists at base keep their probes.
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

const TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn doubles() {
        assert_eq!(scaled(3u32), 6);
    }
}
";

const BASE: &str = "pub fn scaled<T>(value: T) -> u64
where
    T: Into<u64>,
{
    let v: u64 = value.into();
    v * 2
}
";

/// #17432: git aligns the old `scaled` header with the new helper when the
/// helper is inserted above the original function.
const EXTRACTED_ABOVE: &str = "pub fn scaled_by<T>(value: T, factor: u64) -> u64
where
    T: Into<u64>,
{
    let v: u64 = value.into();
    v * factor
}

pub fn scaled<T>(value: T) -> u64
where
    T: Into<u64>,
{
    scaled_by(value, 2)
}
";

const EXTRACTED: &str = "pub fn scaled<T>(value: T) -> u64
where
    T: Into<u64>,
{
    scaled_by(value, 2)
}

pub fn scaled_by<T>(value: T, factor: u64) -> u64
where
    T: Into<u64>,
{
    let v: u64 = value.into();
    v * factor
}
";

struct Scratch(PathBuf);

/// The agent format's `#ripr` header and `verify=` line, and the
/// `(line, expression)` of every `static_unknown` finding.
type Report = (String, String, Vec<(u64, String)>);

impl Scratch {
    /// A crate whose committed `src/lib.rs` is `BASE` and whose worktree
    /// holds `after`, both followed by the same test module.
    fn create_with_base(base: &str, after: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-extracted-helper-header-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let git = |args: &[&str]| {
            common::fixture_git::fixture_git_ok(&root, args)
                .map_err(|error| format!("fixture git {args:?}: {error}"))
        };
        git(&["init", "-q"])?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), format!("{base}{TESTS}"))
            .map_err(|error| error.to_string())?;
        git(&["add", "-A"])?;
        git(&[
            "-c",
            "user.name=ripr",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-q",
            "-m",
            "base",
        ])?;
        std::fs::write(root.join("src/lib.rs"), format!("{after}{TESTS}"))
            .map_err(|error| error.to_string())?;
        Ok(Self(root))
    }

    fn create(after: &str) -> Result<Self, String> {
        Self::create_with_base(BASE, after)
    }

    fn check(&self) -> Result<Report, String> {
        let run = |format: &str| {
            Command::new(env!("CARGO_BIN_EXE_ripr"))
                .args(["check", "--root"])
                .arg(&self.0)
                .args(["--worktree", "--base", "HEAD", "--format", format])
                .output()
                .map_err(|error| format!("ripr check: {error}"))
                .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        };
        let agent = run("agent")?;
        let line = |prefix: &str| {
            agent
                .lines()
                .find(|line| line.starts_with(prefix))
                .map(str::to_owned)
                .ok_or_else(|| format!("no `{prefix}` line in:\n{agent}"))
        };
        let json: serde_json::Value =
            serde_json::from_str(&run("json")?).map_err(|error| error.to_string())?;
        let unknown = json["findings"]
            .as_array()
            .ok_or("no findings array")?
            .iter()
            .filter(|finding| finding["classification"] == "static_unknown")
            .map(|finding| {
                (
                    finding["probe"]["line"].as_u64().unwrap_or_default(),
                    finding["probe"]["expression"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                )
            })
            .collect();
        Ok((line("#ripr agent")?, line("verify=")?, unknown))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn extracting_a_helper_above_the_original_fn_reaches_verify_complete() -> Result<(), String> {
    let (header, verify, unknown) = Scratch::create(EXTRACTED_ABOVE)?.check()?;
    assert_eq!(unknown, Vec::new(), "{header}");
    assert!(header.contains("findings=2 gaps=0 exposed=2"), "{header}");
    assert!(verify.starts_with("verify=complete|"), "{verify}");
    Ok(())
}

#[test]
fn extracting_a_helper_from_a_generic_fn_reaches_verify_complete() -> Result<(), String> {
    let (header, verify, unknown) = Scratch::create(EXTRACTED)?.check()?;
    assert_eq!(unknown, Vec::new(), "{header}");
    assert!(header.contains("findings=2 gaps=0 exposed=2"), "{header}");
    assert!(verify.starts_with("verify=complete|"), "{verify}");
    Ok(())
}

#[test]
fn a_real_bound_change_in_the_extracted_shape_keeps_its_probes() -> Result<(), String> {
    let after = EXTRACTED.replacen("T: Into<u64>,", "T: Into<u64> + Copy,", 1);
    let (header, verify, unknown) = Scratch::create(&after)?.check()?;
    assert!(
        unknown.contains(&(3, "T: Into<u64> + Copy,".to_string())),
        "{unknown:?}"
    );
    assert!(verify.starts_with("verify=refused|"), "{header}\n{verify}");
    Ok(())
}

#[test]
fn a_changed_signature_of_a_function_that_exists_at_base_keeps_its_probe() -> Result<(), String> {
    let after = EXTRACTED
        .replacen("(value: T) -> u64", "(value: T, _unused: u8) -> u64", 1)
        .replace("scaled(3u32)", "scaled(3u32, 0)");
    let (header, verify, unknown) = Scratch::create(&after)?.check()?;
    assert!(
        unknown
            .iter()
            .any(|(line, text)| *line == 1 && text.contains("_unused: u8")),
        "{unknown:?}"
    );
    assert!(verify.starts_with("verify=refused|"), "{header}\n{verify}");
    Ok(())
}

#[test]
fn a_callee_argument_that_only_substring_matches_the_removed_literal_keeps_its_probe()
-> Result<(), String> {
    let after = EXTRACTED_ABOVE.replace("scaled_by(value, 2)", "scaled_by(value, 20)");
    let (header, verify, unknown) = Scratch::create(&after)?.check()?;
    assert!(
        unknown.iter().any(|(_, text)| text.contains("v * 2")),
        "{unknown:?}"
    );
    assert!(header.contains("static_unknown=1"), "{header}");
    assert!(
        !verify.starts_with("verify=complete|"),
        "substring-matched callee arguments must not clear verify: {verify}"
    );
    Ok(())
}

#[test]
fn a_genuinely_deleted_literal_not_passed_to_the_helper_keeps_its_probe() -> Result<(), String> {
    let after = EXTRACTED_ABOVE.replace("scaled_by(value, 2)", "scaled_by(value, factor)");
    let (_, verify, unknown) = Scratch::create(&after)?.check()?;
    assert!(
        unknown.iter().any(|(_, text)| text.contains("v * 2")),
        "{unknown:?}"
    );
    assert!(verify.starts_with("verify=refused|"), "{verify}");
    Ok(())
}

#[test]
fn ambiguous_duplicate_function_names_keep_header_probes() -> Result<(), String> {
    let after = format!(
        "{EXTRACTED_ABOVE}
pub fn scaled_by<T>(value: T, factor: u64) -> u64
where
    T: Into<u64>,
{{
    value.into().saturating_mul(factor)
}}
"
    );
    let (_, verify, unknown) = Scratch::create(&after)?.check()?;
    assert!(
        unknown
            .iter()
            .any(|(line, text)| *line == 1 && text.contains("scaled_by")),
        "{unknown:?}"
    );
    assert!(verify.starts_with("verify=refused|"), "{verify}");
    Ok(())
}

#[test]
fn a_removed_inner_block_closer_is_not_treated_as_a_relocated_function_closer() -> Result<(), String>
{
    const WITH_IF: &str = "pub fn scaled<T>(value: T) -> u64
where
    T: Into<u64>,
{
    let v: u64 = value.into();
    if v > 0 {
        v * 2
    } else {
        0
    }
}
";
    const CONSTANT_ZERO: &str = "pub fn scaled<T>(value: T) -> u64
where
    T: Into<u64>,
{
    let v: u64 = value.into();
    0
}
";
    let scratch = Scratch::create_with_base(WITH_IF, CONSTANT_ZERO)?;
    let (_, verify, unknown) = scratch.check()?;
    assert!(
        unknown.iter().any(|(_, text)| text.contains("v * 2")),
        "{unknown:?}"
    );
    assert!(verify.starts_with("verify=refused|"), "{verify}");
    Ok(())
}

#[test]
fn a_renamed_function_keeps_its_signature_probe() -> Result<(), String> {
    // `rescaled` does not exist at base, but the removed `fn scaled` line
    // beside its header shows a rename, not a new function.
    let after = BASE
        .replace("pub fn scaled<", "pub fn rescaled<")
        .replace("v * 2", "v * 3");
    let scratch = Scratch::create(&after)?;
    std::fs::write(
        scratch.0.join("src/lib.rs"),
        format!(
            "{after}{}",
            TESTS.replace("scaled(3u32), 6", "rescaled(3u32), 9")
        ),
    )
    .map_err(|error| error.to_string())?;
    let (_, _, unknown) = scratch.check()?;
    assert!(
        unknown
            .iter()
            .any(|(line, text)| *line == 1 && text.contains("rescaled")),
        "{unknown:?}"
    );
    Ok(())
}

/// #17431: a brand-new generic function's `where` clause has no base bound
/// to differ from, so once a test observes its body the loop is done.
#[test]
fn a_new_generic_function_with_an_observing_test_reaches_verify_complete() -> Result<(), String> {
    let after = format!(
        "{BASE}
pub fn tripled<T>(value: T) -> u64
where
    T: Into<u64>,
{{
    value.into() * 3
}}

#[cfg(test)]
mod tripled_tests {{
    use super::*;
    #[test]
    fn triples() {{
        assert_eq!(tripled(3u32), 9);
    }}
}}
"
    );
    let (header, verify, unknown) = Scratch::create(&after)?.check()?;
    assert_eq!(unknown, Vec::new(), "{header}");
    assert!(header.contains("findings=1 gaps=0 exposed=1"), "{header}");
    assert!(verify.starts_with("verify=complete|"), "{verify}");
    Ok(())
}
