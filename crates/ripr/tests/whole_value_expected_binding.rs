//! Public-path and independently valued runtime controls for SPEC-0225 example 5.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::{Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SOURCE: &str = include_str!(
    "../../../fixtures/rust-verdict-corpus/subjects/authored-spec0225-5/src/lib.rs.txt"
);
const MANIFEST: &str =
    include_str!("../../../fixtures/rust-verdict-corpus/subjects/authored-spec0225-5/Cargo.toml");
const DIFF: &str =
    include_str!("../../../fixtures/rust-verdict-corpus/cases/spec0225-wv-expected-binding.diff");

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-expected-binding-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
        std::fs::create_dir(&root).map_err(|error| error.to_string())?;
        Ok(Self(root))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn source(body: &str) -> Result<String, String> {
    let (production, _) = SOURCE
        .split_once("#[cfg(test)]")
        .ok_or("missing retained tests")?;
    Ok(format!(
        "{}#[cfg(test)]\nmod tests {{\nuse super::*;\n#[test]\nfn builds_config() {{\n{body}\n}}\n}}\n",
        production.replace("retries: n + 1,", "retries: 1 + n,")
    ))
}

const STREAM_LIMIT: u64 = 64 * 1024;

fn read_bounded_stream(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(STREAM_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > STREAM_LIMIT {
        return Err(format!(
            "stream {} exceeds {STREAM_LIMIT} bytes",
            path.display()
        ));
    }
    Ok(bytes)
}

// File-backed streams avoid pipe backpressure. The shared process owner
// terminates and reaps on timeout before Scratch removes its owned directory.
fn run_bounded(
    mut command: Command,
    root: &Path,
    label: &str,
    budget: Duration,
) -> Result<Output, String> {
    let stdout = root.join(format!("{label}.stdout"));
    let stderr = root.join(format!("{label}.stderr"));
    command
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&stdout).map_err(|error| error.to_string())?)
        .stderr(std::fs::File::create(&stderr).map_err(|error| error.to_string())?);
    let mut child =
        ripr::process_owner::OwnedProcess::spawn(command).map_err(|error| error.to_string())?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() >= budget {
            child.terminate_tree()?;
            return Err(format!(
                "{label} exceeded its {budget:?} budget; owned process terminated and reaped"
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Ok(Output {
        status,
        stdout: read_bounded_stream(&stdout)?,
        stderr: read_bounded_stream(&stderr)?,
    })
}

fn runtime(source: &str, fails: bool, label: &str) -> Result<(), String> {
    // Runtime sources live outside the analyzed root; the index sees only the
    // one intended lib.rs and cannot borrow a mutant's or duplicate test's oracle.
    let scratch = Scratch::create()?;
    let input = scratch.0.join("runtime.rs");
    let binary = scratch
        .0
        .join(format!("runtime{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&input, source).map_err(|error| error.to_string())?;
    let mut compile = Command::new("rustc");
    compile
        .args(["--edition=2024", "--test"])
        .arg(&input)
        .arg("-o")
        .arg(&binary);
    let compiled = run_bounded(compile, &scratch.0, "compile", Duration::from_mins(2))?;
    assert!(
        compiled.status.success(),
        "{label}: compile failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut execute = Command::new(&binary);
    execute.args(["--exact", "tests::builds_config"]);
    let result = run_bounded(execute, &scratch.0, "execute", Duration::from_secs(10))?;
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("running 1 test"),
        "{label}: nonempty executed test: {stdout}"
    );
    assert_eq!(result.status.success(), !fails, "{label}: {stdout}");
    Ok(())
}

fn classification(source: &str, exposed: bool, label: &str) -> Result<(), String> {
    let scratch = Scratch::create()?;
    std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let diff = scratch.0.join("change.diff");
    std::fs::write(&diff, DIFF).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(
        findings.len(),
        1,
        "{label}: one anchored field subject: {json}"
    );
    let finding = &findings[0];
    assert_eq!(
        finding["probe"]["file"]
            .as_str()
            .ok_or("missing probe path")?
            .trim_start_matches("./"),
        "src/lib.rs",
        "{label}"
    );
    assert_eq!(finding["probe"]["line"], 11, "{label}");
    assert_eq!(finding["probe"]["family"], "field_construction", "{label}");
    let tests = finding["related_tests"]
        .as_array()
        .ok_or("missing related tests")?;
    assert_eq!(
        tests.len(),
        if label == "split_field_observers" {
            2
        } else {
            1
        },
        "{label}: related assertion rows: {json}"
    );
    assert!(
        tests.iter().all(|test| test["file"] == "src/lib.rs"),
        "{label}"
    );
    assert_eq!(finding["canonical_gap"]["owner"], "build", "{label}");
    assert_eq!(
        finding["classification"] == "exposed",
        exposed,
        "{label}: {json}"
    );
    let missing = finding["missing_discriminators"]
        .as_array()
        .ok_or("missing discriminator facts")?;
    let misses_field = missing.iter().any(|fact| {
        fact["flow_sink"]["kind"] == "struct_field"
            && fact["flow_sink"]["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("retries:"))
    });
    if label == "split_field_observers" {
        // Activation recognizes the relational field read, but reveal must
        // not combine its weak oracle with the sibling field's strong one.
        assert!(!misses_field, "{label}: field read is present: {json}");
        assert!(
            finding["ripr"]["discriminate"]["summary"]
                .as_str()
                .is_some_and(|summary| summary.contains("oracle_confirmation_mixed")),
            "{label}: {json}"
        );
    } else {
        assert_eq!(
            misses_field, !exposed,
            "{label}: exact changed field credit: {json}"
        );
    }
    if !exposed && !matches!(label, "uncalled" | "shadowed_macro") {
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{label}: {json}"
        );
    }
    if exposed {
        assert_eq!(finding["classification"], "exposed", "{label}");
        assert_eq!(finding["oracle_strength"], "strong", "{label}");
    }
    Ok(())
}

#[test]
fn independent_expected_binding_observes_the_changed_field() -> Result<(), String> {
    for (label, body) in [
        (
            "direct_retries_field",
            "let c = build(3);\nassert_eq!(c.retries, 4);",
        ),
        (
            "retained",
            "let c = build(3);\nlet e = Config { retries: 4, name: \"x\".into() };\nassert_eq!(c, e);",
        ),
        (
            "inline",
            "let c = build(3);\nassert_eq!(c, Config { retries: 4, name: \"x\".into() });",
        ),
        (
            "reversed",
            "let c = build(3);\nlet e = Config { retries: 4, name: \"x\".into() };\nassert_eq!(e, c);",
        ),
        (
            "direct_owner",
            "let e = Config { retries: 4, name: \"x\".into() };\nassert_eq!(build(3), e);",
        ),
        (
            "typed",
            "let c = build(3);\nlet e: Config = Config { retries: 4, name: \"x\".into() };\nassert_eq!(c, e);",
        ),
    ] {
        let source = source(body)?;
        runtime(&source, false, label)?;
        for value in ["n + 2", "n"] {
            let mutant = source.replacen("retries: 1 + n,", &format!("retries: {value},"), 1);
            assert_ne!(mutant, source, "{label}: targeted mutation");
            runtime(&mutant, true, label)?;
        }
        classification(&source, true, label)?;
    }
    Ok(())
}

#[test]
fn dependent_or_replaced_expected_bindings_keep_conservative_credit() -> Result<(), String> {
    for (label, body) in [
        (
            "split_field_observers",
            "let c = build(3);\nassert_eq!(c.name, \"x\");\nassert!(c.retries > 0);",
        ),
        (
            "dependent",
            "let c = build(3);\nlet e = Config { retries: c.retries, name: \"x\".into() };\nassert_eq!(c, e);",
        ),
        (
            "indirect",
            "let c = build(3);\nlet r = c.retries;\nlet e = Config { retries: r, name: \"x\".into() };\nassert_eq!(c, e);",
        ),
        ("self", "let c = build(3);\nassert_eq!(c, c.clone());"),
        (
            "owner_overwritten",
            "let mut c = build(3);\nc.retries = 4;\nlet e = Config { retries: 4, name: \"x\".into() };\nassert_eq!(c, e);",
        ),
        (
            "expected_overwritten",
            "let c = build(3);\nlet mut e = Config { retries: 4, name: \"x\".into() };\ne.retries = c.retries;\nassert_eq!(c, e);",
        ),
        (
            "expected_shadowed",
            "let c = build(3);\nlet e = Config { retries: 4, name: \"x\".into() };\nlet e = c.clone();\nassert_eq!(c, e);",
        ),
        (
            "raw_shadow",
            "let c = build(3);\nlet e = Config { retries: 4, name: \"x\".into() };\nlet r#e = c.clone();\nassert_eq!(c, e);",
        ),
        (
            "uncalled",
            "let c = build(3);\nlet _check = || { let e = Config { retries: 4, name: \"x\".into() }; assert_eq!(c, e); };",
        ),
        (
            "shadowed_macro",
            "macro_rules! assert_eq { ($($t:tt)*) => {} }\nlet c = build(3);\nlet e = Config { retries: 4, name: \"x\".into() };\nassert_eq!(c, e);",
        ),
        (
            "functional_update",
            "let c = build(3);\nlet e = Config { name: \"x\".into(), ..c.clone() };\nassert_eq!(c, e);",
        ),
        (
            "helper_from_owner",
            "fn expected(c: &Config) -> Config { c.clone() }\nlet c = build(3);\nlet e = expected(&c);\nassert_eq!(c, e);",
        ),
        ("sibling", "let c = build(3);\nassert_eq!(c.name, \"x\");"),
        (
            "inequality",
            "let c = build(3);\nlet e = Config { retries: 9, name: \"x\".into() };\nassert_ne!(c, e);",
        ),
    ] {
        let source = source(body)?;
        runtime(&source, false, label)?;
        for value in ["n + 2", "n"] {
            let mutant = source.replacen("retries: 1 + n,", &format!("retries: {value},"), 1);
            assert_ne!(mutant, source);
            runtime(&mutant, false, label)?;
        }
        classification(&source, false, label)?;
    }
    let manual = source(
        "let c = build(3);\nlet e = Config { retries: 4, name: \"x\".into() };\nassert_eq!(c, e);",
    )?
    .replace(
        "#[derive(Debug, Clone, PartialEq)]",
        "#[derive(Debug, Clone)]",
    ) + "impl PartialEq for Config { fn eq(&self, other: &Self) -> bool { self.name == other.name } }\n";
    runtime(&manual, false, "manual_eq")?;
    for value in ["n + 2", "n"] {
        runtime(
            &manual.replacen("retries: 1 + n,", &format!("retries: {value},"), 1),
            false,
            "manual_eq",
        )?;
    }
    classification(&manual, false, "manual_eq")?;
    {
        let body = "#[cfg(any())]\nlet e = Config { retries: 4, name: String::new() };\nassert_eq!(build(3), e);";
        // Both runtime operands follow the mutant through the outer constant;
        // a cfg-elided or out-of-scope literal cannot supply independence.
        let source = source(body)?
            .replace("pub fn build", "pub const fn build")
            .replace("\"x\".into()", "String::new()")
            + "const e: Config = build(3);\n";
        runtime(&source, false, "outer_computed_expected")?;
        for value in ["n + 2", "n"] {
            runtime(
                &source.replacen("retries: 1 + n,", &format!("retries: {value},"), 1),
                false,
                "outer_computed_expected",
            )?;
        }
        classification(&source, false, "outer_computed_expected")?;
    }
    let sibling = source(
        "let e = build(3);\n{ let e = Config { retries: 4, name: \"x\".into() }; }\nassert_eq!(build(3), e);",
    )?;
    runtime(&sibling, false, "sibling_block")?;
    for value in ["n + 2", "n"] {
        runtime(
            &sibling.replacen("retries: 1 + n,", &format!("retries: {value},"), 1),
            false,
            "sibling_block",
        )?;
    }
    classification(&sibling, false, "sibling_block")?;
    let helper = source(
        "let e = Config { retries: expected_retries(), name: \"x\".into() };\nassert_eq!(build(3), e);",
    )? + "fn expected_retries() -> u32 { build(3).retries }\n";
    runtime(&helper, false, "helper_field_from_owner")?;
    for value in ["n + 2", "n"] {
        runtime(
            &helper.replacen("retries: 1 + n,", &format!("retries: {value},"), 1),
            false,
            "helper_field_from_owner",
        )?;
    }
    classification(&helper, false, "helper_field_from_owner")?;
    Ok(())
}

/// The repo-exposure grip class of `build`'s `retries:` field seam, read
/// through the built binary with no diff (#7894 review).
fn repo_field_grip(source: &str, label: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .args(["check", "--root"])
        .arg(&scratch.0)
        .args([
            "--mode",
            "draft",
            "--format",
            "repo-exposure-json",
            "--quiet",
        ])
        .env("RIPR_CACHE_DIR", scratch.0.join("cache"));
    let output = run_bounded(command, &scratch.0, "repo_exposure", Duration::from_mins(2))?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err(format!(
            "{label}: instrument: ripr exited {:?}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let seams = json["seams"].as_array().ok_or("missing seams")?;
    let mut found = seams.iter().filter(|seam| {
        seam["kind"] == "field_construction"
            && seam["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with("build"))
            && seam["expression"]
                .as_str()
                .is_some_and(|text| text.starts_with("retries:"))
    });
    let (Some(seam), None) = (found.next(), found.next()) else {
        return Err(format!(
            "{label}: premise: exactly one retries seam: {json}"
        ));
    };
    Ok(seam["grip_class"]
        .as_str()
        .ok_or("missing grip class")?
        .to_string())
}

#[test]
fn repo_field_seam_withholds_a_pinned_value_the_owner_does_not_compute() -> Result<(), String> {
    let pinned = |value: u32| {
        source(&format!(
            "let c = build(3);\nlet e = Config {{ retries: {value}, name: \"x\".into() }};\nassert_eq!(c, e);"
        ))
    };
    // The owner computes `retries: 4` for `build(3)`: the adjacent binding
    // passes and kills each mutant, and the repo seam grips strongly.
    let correct = pinned(4)?;
    runtime(&correct, false, "repo_correct")?;
    for value in ["n + 2", "n"] {
        let mutant = correct.replacen("retries: 1 + n,", &format!("retries: {value},"), 1);
        assert_ne!(mutant, correct);
        runtime(&mutant, true, "repo_correct")?;
    }
    assert_eq!(
        repo_field_grip(&correct, "repo_correct")?,
        "strongly_gripped"
    );
    // A pinned value the current owner does not compute does not pass on the
    // code as it stands, so it is no discriminator for the field.
    for value in [5, 99] {
        let label = format!("repo_wrong_{value}");
        let wrong = pinned(value)?;
        runtime(&wrong, true, &label)?;
        let grip = repo_field_grip(&wrong, &label)?;
        assert_ne!(grip, "strongly_gripped", "{label}");
        // The supplied-diff reading refuses the same pin: neither version
        // of the changed initializer computes the pinned value.
        classification(&wrong, false, &label)?;
    }
    Ok(())
}

/// The `source` owner returning `Result<Config, String>`, so a test binds
/// its payload through `.expect("..")` or `.unwrap()`.
fn result_source(body: &str) -> Result<String, String> {
    let plain = source(body)?;
    let owner = "pub fn build(n: u32) -> Config {\n    Config {\n        retries: 1 + n,\n        name: \"x\".into(),\n    }\n}";
    let wrapped = "pub fn build(n: u32) -> Result<Config, String> {\n    Ok(Config {\n        retries: 1 + n,\n        name: \"x\".into(),\n    })\n}";
    if !plain.contains(owner) {
        return Err("premise: the retained owner is the plain `Config` builder".into());
    }
    Ok(plain.replacen(owner, wrapped, 1))
}

#[test]
fn repo_field_seam_withholds_an_unwrapped_pinned_value_the_owner_does_not_compute()
-> Result<(), String> {
    // #7894 review: the bound initializer keeps its unwrap wrapper; the
    // field check reads the owner call the binding resolved through it.
    for (wrapper, tag) in [(".expect(\"config\")", "expect"), (".unwrap()", "unwrap")] {
        let pinned = |value: u32| {
            result_source(&format!(
                "let c = build(3){wrapper};\nlet e = Config {{ retries: {value}, name: \"x\".into() }};\nassert_eq!(c, e);"
            ))
        };
        let label = format!("repo_{tag}_correct");
        let correct = pinned(4)?;
        assert!(correct.contains("-> Result<Config, String>"), "{label}");
        runtime(&correct, false, &label)?;
        for value in ["n + 2", "n"] {
            let mutant = correct.replacen("retries: 1 + n,", &format!("retries: {value},"), 1);
            assert_ne!(mutant, correct);
            runtime(&mutant, true, &label)?;
        }
        assert_eq!(
            repo_field_grip(&correct, &label)?,
            "strongly_gripped",
            "{label}"
        );
        let label = format!("repo_{tag}_wrong_99");
        let wrong = pinned(99)?;
        runtime(&wrong, true, &label)?;
        assert_ne!(
            repo_field_grip(&wrong, &label)?,
            "strongly_gripped",
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn repo_field_seam_withholds_a_polled_pinned_value_the_owner_does_not_compute() -> Result<(), String>
{
    // #7894 review: an async owner reached through a dependency-free polling
    // helper. The field refusal reads the bare `build(3)` inside `run(..)`.
    // Guard only: the poll-helper verifier also refuses a file holding a
    // derive, so this shape earns no strong credit for any value today.
    let helper = "use std::future::Future;\nuse std::pin::pin;\nuse std::task::{Context, Poll, Waker};\nfn run<F: Future>(fut: F) -> F::Output {\nlet mut fut = pin!(fut);\nlet mut cx = Context::from_waker(Waker::noop());\nloop {\nif let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {\nreturn v;\n}\n}\n}\n";
    for value in [4, 5, 99] {
        let label = format!("repo_polled_{value}");
        let polled = source(&format!(
            "let actual = run(build(3));\nlet expected = Config {{ retries: {value}, name: \"x\".into() }};\nassert_eq!(actual, expected);"
        ))?
        .replacen("pub fn build", "pub async fn build", 1)
        .replacen("use super::*;\n", &format!("use super::*;\n{helper}"), 1);
        assert!(polled.contains("pub async fn build"), "{label}: premise");
        runtime(&polled, value != 4, &label)?;
        if value != 4 {
            let grip = repo_field_grip(&polled, &label)?;
            assert_ne!(grip, "strongly_gripped", "{label}");
        }
    }
    Ok(())
}

#[test]
fn repo_field_seam_withholds_a_wrong_value_compared_with_the_call_directly() -> Result<(), String> {
    // #7894: the owner call stands in the assertion itself, bare or behind
    // its `.expect(..)` / `.unwrap()`, beside a bound or an inline record.
    for (call, tag) in [
        ("build(3)", "bare"),
        ("build(3).expect(\"config\")", "expect"),
        ("build(3).unwrap()", "unwrap"),
        ("super::build(3).expect(\"config\")", "path"),
    ] {
        for bound in [true, false] {
            let pinned = |value: u32| {
                let record = format!("Config {{ retries: {value}, name: \"x\".into() }}");
                let body = if bound {
                    format!("let e = {record};\nassert_eq!({call}, e);")
                } else {
                    format!("assert_eq!({call}, {record});")
                };
                if tag == "bare" {
                    source(&body)
                } else {
                    result_source(&body)
                }
            };
            for value in [4, 99] {
                let label = format!("repo_direct_{tag}_{bound}_{value}");
                let subject = pinned(value)?;
                runtime(&subject, value != 4, &label)?;
                assert_eq!(
                    repo_field_grip(&subject, &label)? == "strongly_gripped",
                    value == 4,
                    "{label}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn repo_field_seam_withholds_a_field_read_on_another_functions_result() -> Result<(), String> {
    // #7894: the test runs `build` and drops its result, so the assertion on
    // `alternative` holds whatever `build` computes for the field.
    let alternative = "pub fn alternative(n: u32) -> Config {\n    Config {\n        retries: 1 + n,\n        name: \"x\".into(),\n    }\n}\n";
    let through_owner = "pub fn alternative(n: u32) -> Config {\n    build(n)\n}\n";
    let record = "Config { retries: 4, name: \"x\".into() }";
    for (label, body) in [
        (
            "inline",
            format!("let _ = build(3);\nassert_eq!(alternative(3), {record});"),
        ),
        (
            "bound",
            format!("let _ = build(3);\nlet c = alternative(3);\nassert_eq!(c, {record});"),
        ),
        (
            "field",
            "let _ = build(3);\nassert_eq!(alternative(3).retries, 4);".to_string(),
        ),
    ] {
        for (other, observes) in [(alternative, false), (through_owner, true)] {
            let label = format!("repo_sibling_{label}_{observes}");
            let subject = source(&body)? + other;
            runtime(&subject, false, &label)?;
            let mutant = subject.replacen("retries: 1 + n,", "retries: n + 2,", 1);
            assert_ne!(mutant, subject);
            runtime(&mutant, observes, &label)?;
            assert_eq!(
                repo_field_grip(&subject, &label)? == "strongly_gripped",
                observes,
                "{label}"
            );
        }
    }
    Ok(())
}

#[test]
fn repo_field_seam_keeps_a_result_passed_on_through_locals() -> Result<(), String> {
    // #7894: the asserted record is another function's result, but it was made
    // from the owner's own record, so the test fails when the field changes.
    let helpers = "pub fn renamed(mut c: Config) -> Config {\n    c.name = \"y\".into();\n    c\n}\npub fn alternative(n: u32) -> Config {\n    Config {\n        retries: 1 + n,\n        name: \"x\".into(),\n    }\n}\n";
    for (label, body, observes) in [
        (
            "passed_on",
            "let c = build(3);\nlet d = renamed(c);\nassert_eq!(d.retries, 4);",
            true,
        ),
        (
            "collected",
            "let v = vec![build(3)];\nlet c = v.into_iter().next().unwrap();\nlet d = renamed(c);\nassert_eq!(d.retries, 4);",
            true,
        ),
        (
            "other_passed_on",
            "let _ = build(3);\nlet c = alternative(3);\nlet d = renamed(c);\nassert_eq!(d.retries, 4);",
            false,
        ),
        (
            "other_beside",
            "let c = build(3);\nlet d = alternative(3);\nassert_eq!(c.name, \"x\");\nassert_eq!(d.retries, 4);",
            false,
        ),
    ] {
        let label = format!("repo_derived_{label}");
        let subject = source(body)? + helpers;
        runtime(&subject, false, &label)?;
        let mutant = subject.replacen("retries: 1 + n,", "retries: n + 2,", 1);
        assert_ne!(mutant, subject);
        runtime(&mutant, observes, &label)?;
        assert_eq!(
            repo_field_grip(&subject, &label)? == "strongly_gripped",
            observes,
            "{label}"
        );
    }
    Ok(())
}
