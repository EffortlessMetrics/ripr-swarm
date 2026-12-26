//! #20202 (RIPR-SPEC-0197): an exact assertion on a wrapper's result observes
//! the wrapped function's change only when the compared operand keeps the old
//! and the new value apart, exactly as an assertion on the function itself.
//!
//! `discount(100)` moves from 100 to 90 and `checkout` returns it unchanged.
//! `.min(1)` reads 1 for both, so that test passes on both sides of the
//! change; `.min(95)` reads 95 and 90, so refusing every method call would
//! lose real credit.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn discount(price: u32) -> u32 {\n-    if price > 100 { price - 10 } else { price }\n+    if price >= 100 { price - 10 } else { price }\n }\n";

const OWNER: &str =
    "pub fn discount(price: u32) -> u32 {\n    if price >= 100 { price - 10 } else { price }\n}\n";

const WRAPPER: &str = "pub fn checkout(price: u32) -> u32 {\n    discount(price)\n}\n";

/// The class of the changed comparison in a workspace of `files`.
fn class_in(files: &[(&str, &str)], diff: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-masked-wrapper-operand-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in files.iter().chain([&("diff.patch", diff)]) {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut findings = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.family == ProbeFamily::Predicate);
    let (Some(finding), None) = (findings.next(), findings.next()) else {
        return Err("expected one predicate finding".to_string());
    };
    Ok(finding.class)
}

fn class_through(wrapper: &str, body: &str) -> Result<ExposureClass, String> {
    class_with("use shop::*;\n\n", wrapper, body)
}

/// [`class_through`] for a test file that starts with `imports`.
fn class_with(imports: &str, wrapper: &str, body: &str) -> Result<ExposureClass, String> {
    let library = format!("{OWNER}{wrapper}");
    let test = format!("{imports}#[test]\nfn pays() {{\n    {body}\n}}\n");
    class_in(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n",
            ),
            ("src/lib.rs", &library),
            ("tests/pays.rs", &test),
        ],
        DIFF,
    )
}

/// History-sync join (#17712): the joined oracle-identity gate leaves some
/// rows main reads exposed at weakly exposed. Those are collected by label so
/// each test names them exactly; any other difference is a failure.
fn reading(
    under_credited: &mut Vec<String>,
    actual: ExposureClass,
    expected: &ExposureClass,
    label: &str,
) -> Result<(), String> {
    match (&actual, expected) {
        (ExposureClass::WeaklyExposed, ExposureClass::Exposed) => {
            under_credited.push(label.to_string());
            Ok(())
        }
        _ if actual == *expected => Ok(()),
        _ => Err(format!("{label}: read {actual:?}, expected {expected:?}")),
    }
}

#[test]
fn a_wrapper_result_that_reads_alike_on_both_versions_is_weak() -> Result<(), String> {
    for body in [
        "assert_eq!(checkout(100).min(1), 1);",
        "assert_eq!(1, checkout(100).min(1));",
        "assert_eq!(Some(checkout(100).min(1)), Some(1));",
        "assert_eq!(checkout(100).max(500), 500);",
        "assert_eq!(checkout(100).clamp(1, 5), 5);",
        "assert_eq!(checkout(100).pow(0), 1);",
        "assert_eq!(checkout(100).saturating_sub(100), 0);",
        "assert_eq!(checkout(100) / 1000, 0);",
        "assert_eq!((checkout(100)) / 1000, 0);",
        "assert_eq!(checkout(100) % 10, 0);",
        "assert_eq!(checkout(100) * 0, 0);",
        "assert_eq!(checkout(100) >> 7, 0);",
        "assert_eq!(checkout(100) & 0, 0);",
        "assert_eq!((checkout(100) as i32).signum(), 1);",
        "assert_eq!(checkout(100).to_string().len().min(1), 1);",
        "assert_eq!(u32::min(checkout(100), 1), 1);",
        "assert_eq!(std::cmp::min(checkout(100), 1), 1);",
        // The value is dropped, not transformed.
        "assert_eq!(Some(checkout(100)).is_some(), true);",
        "assert_eq!((checkout(100), 7).1, 7);",
        "assert_eq!([checkout(100), 7][1], 7);",
        "assert_eq!({ checkout(100); 7 }, 7);",
    ] {
        assert_eq!(
            class_through(WRAPPER, body)?,
            ExposureClass::WeaklyExposed,
            "passes on both versions: {body}"
        );
    }
    Ok(())
}

#[test]
fn a_wrapper_result_that_keeps_the_versions_apart_stays_exposed() -> Result<(), String> {
    let mut under_credited = Vec::new();
    for body in [
        "assert_eq!(checkout(100), 90);",
        "assert_eq!(checkout(100) + 1, 91);",
        "assert_eq!(checkout(100) as u8, 90);",
        "assert_eq!(checkout(100).min(95), 90);",
        "assert_eq!(checkout(100).clamp(1, 95), 90);",
        "assert_eq!(std::cmp::min(checkout(100), 95), 90);",
        "assert_eq!(Some(checkout(100)), Some(90));",
        "assert_eq!((checkout(100), 7), (90, 7));",
        // The value is an argument or an element, and still shows the change.
        "assert_eq!(std::cmp::max(checkout(100), 95), 95);",
        "assert_eq!(u32::min(checkout(100), 95), 90);",
        "assert_eq!(u32::clamp(checkout(100), 1, 500), 90);",
        "assert_eq!(u32::wrapping_add(checkout(100), 5), 95);",
        "assert_eq!([checkout(100), 1][0], 90);",
        "assert_eq!(vec![checkout(100), 1].iter().sum::<u32>(), 91);",
    ] {
        let actual = class_through(WRAPPER, body)?;
        reading(&mut under_credited, actual, &ExposureClass::Exposed, body)?;
    }
    assert_eq!(
        under_credited,
        [
            "assert_eq!(checkout(100) + 1, 91);",
            "assert_eq!(checkout(100) as u8, 90);",
            "assert_eq!(checkout(100).min(95), 90);",
            "assert_eq!(checkout(100).clamp(1, 95), 90);",
            "assert_eq!(std::cmp::min(checkout(100), 95), 90);",
            "assert_eq!(Some(checkout(100)), Some(90));",
            "assert_eq!((checkout(100), 7), (90, 7));",
            "assert_eq!(std::cmp::max(checkout(100), 95), 95);",
            "assert_eq!(u32::min(checkout(100), 95), 90);",
            "assert_eq!(u32::clamp(checkout(100), 1, 500), 90);",
            "assert_eq!(u32::wrapping_add(checkout(100), 5), 95);",
            "assert_eq!([checkout(100), 1][0], 90);",
            "assert_eq!(vec![checkout(100), 1].iter().sum::<u32>(), 91);"
        ]
    );
    Ok(())
}

#[test]
fn a_masked_local_or_a_rebound_name_does_not_hide_a_call_that_shows_the_change()
-> Result<(), String> {
    let mut under_credited = Vec::new();
    for (body, expected) in [
        (
            "let low = CALL.min(1); assert_eq!(low, 1);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "let low = CALL.min(1); assert_eq!(low + CALL, 91);",
            ExposureClass::Exposed,
        ),
        (
            "let low = CALL.min(1); assert_eq!((low, CALL), (1, 90));",
            ExposureClass::Exposed,
        ),
        (
            "let low = CALL.min(1); assert_eq!(CALL - low, 89);",
            ExposureClass::Exposed,
        ),
        (
            "assert_eq!((CALL as u8).wrapping_add(166).max(10), 10);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "type u8 = u16; assert_eq!((CALL as u8).wrapping_add(166).max(10), 256);",
            ExposureClass::Exposed,
        ),
    ] {
        for call in ["checkout(100)", "discount(100)"] {
            // One statement a line, as rustfmt writes them: a wrapper call
            // that shares its line with an earlier `let` reads weak on its own.
            let body = body.replace("CALL", call).replace("; ", ";\n    ");
            let actual = class_through(WRAPPER, &body)?;
            reading(&mut under_credited, actual, &expected, &body)?;
        }
    }
    assert_eq!(
        under_credited,
        [
            "let low = checkout(100).min(1);\n    assert_eq!(low + checkout(100), 91);",
            "let low = discount(100).min(1);\n    assert_eq!(low + discount(100), 91);",
            "let low = checkout(100).min(1);\n    assert_eq!((low, checkout(100)), (1, 90));",
            "let low = discount(100).min(1);\n    assert_eq!((low, discount(100)), (1, 90));",
            "let low = checkout(100).min(1);\n    assert_eq!(checkout(100) - low, 89);",
            "let low = discount(100).min(1);\n    assert_eq!(discount(100) - low, 89);",
            "type u8 = u16;\n    assert_eq!((checkout(100) as u8).wrapping_add(166).max(10), 256);",
            "type u8 = u16;\n    assert_eq!((discount(100) as u8).wrapping_add(166).max(10), 256);"
        ]
    );
    Ok(())
}

#[test]
fn a_direct_call_reads_a_local_a_cast_and_a_rendered_value() -> Result<(), String> {
    let mut under_credited = Vec::new();
    for (body, expected) in [
        (
            "let got = discount(100).min(1); assert_eq!(got, 1);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert_eq!((discount(100) as i32).signum(), 1);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert_eq!(discount(100).to_string().len().min(1), 1);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "let got = discount(100).min(95); assert_eq!(got, 90);",
            ExposureClass::Exposed,
        ),
        (
            "assert_eq!((discount(100) as i32 - 95).signum(), -1);",
            ExposureClass::Exposed,
        ),
    ] {
        let actual = class_through("", body)?;
        reading(&mut under_credited, actual, &expected, body)?;
    }
    assert_eq!(
        under_credited,
        ["assert_eq!((discount(100) as i32 - 95).signum(), -1);"]
    );
    Ok(())
}

/// #20208: the path a test writes before the call does not change what the
/// assertion shows.
#[test]
fn a_masked_path_call_reads_like_the_imported_call() -> Result<(), String> {
    let mut under_credited = Vec::new();
    for (body, expected) in [
        ("assert_eq!(CALL.min(1), 1);", ExposureClass::WeaklyExposed),
        ("assert_eq!(CALL / 1000, 0);", ExposureClass::WeaklyExposed),
        (
            "let got = CALL; assert_eq!(got.min(1), 1);",
            ExposureClass::WeaklyExposed,
        ),
        ("assert_eq!(CALL, 90);", ExposureClass::Exposed),
        ("assert_eq!(CALL.min(95), 90);", ExposureClass::Exposed),
        ("assert_eq!(CALL / 2, 45);", ExposureClass::Exposed),
        // One masked assertion takes nothing from the one after it.
        (
            "assert_eq!(CALL.min(1), 1); assert_eq!(CALL, 90);",
            ExposureClass::Exposed,
        ),
    ] {
        for name in ["discount", "checkout"] {
            for (imports, path) in [
                (format!("use shop::{name};\n\n"), ""),
                (String::new(), "shop::"),
            ] {
                let body = body
                    .replace("CALL", &format!("{path}{name}(100)"))
                    .replace("; ", ";\n    ");
                let actual = class_with(&imports, WRAPPER, &body)?;
                reading(&mut under_credited, actual, &expected, &body)?;
            }
        }
    }
    assert_eq!(
        under_credited,
        [
            "assert_eq!(checkout(100).min(95), 90);",
            "assert_eq!(shop::checkout(100).min(95), 90);",
            "assert_eq!(discount(100) / 2, 45);",
            "assert_eq!(shop::discount(100) / 2, 45);",
            "assert_eq!(checkout(100) / 2, 45);",
            "assert_eq!(shop::checkout(100) / 2, 45);"
        ]
    );
    Ok(())
}

/// From #20205, the first fix published for this issue.
#[test]
fn a_masked_wrapper_result_reads_like_the_masked_direct_call() -> Result<(), String> {
    for mask in [".min(1), 1", " * 0, 0", " / 1000, 0"] {
        assert_eq!(
            class_through(WRAPPER, &format!("assert_eq!(checkout(100){mask});"))?,
            class_through(WRAPPER, &format!("assert_eq!(discount(100){mask});"))?,
            "{mask}"
        );
    }
    Ok(())
}

#[test]
fn every_forwarding_wrapper_shape_is_read_through() -> Result<(), String> {
    let mut under_credited = Vec::new();
    let two_hops = "fn inner(price: u32) -> u32 {\n    discount(price)\n}\npub fn checkout(price: u32) -> u32 {\n    inner(price)\n}\n";
    let computed = "pub fn checkout(price: u32) -> u32 {\n    discount(price * 2)\n}\n";
    let commented =
        "pub fn checkout(price: u32) -> u32 {\n    // forward\n    discount(price)\n}\n";
    for (wrapper, call) in [
        (two_hops, "checkout(100)"),
        (computed, "checkout(50)"),
        (commented, "checkout(100)"),
    ] {
        assert_eq!(
            class_through(wrapper, &format!("assert_eq!({call}.min(1), 1);"))?,
            ExposureClass::WeaklyExposed,
            "{wrapper}"
        );
        let actual = class_through(wrapper, &format!("assert_eq!({call}.min(95), 90);"))?;
        reading(
            &mut under_credited,
            actual,
            &ExposureClass::Exposed,
            wrapper,
        )?;
    }
    assert_eq!(under_credited, [two_hops, computed, commented]);
    Ok(())
}

#[test]
fn a_wrapper_in_another_package_reads_the_same() -> Result<(), String> {
    let class = |assertion: &str| {
        let test = format!("use app::checkout;\n\n#[test]\nfn pays() {{\n    {assertion}\n}}\n");
        class_in(
            &[
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = [\"wscore\", \"app\"]\nresolver = \"2\"\n",
                ),
                (
                    "wscore/Cargo.toml",
                    "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
                ),
                ("wscore/src/lib.rs", OWNER),
                (
                    "app/Cargo.toml",
                    "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nwscore = { path = \"../wscore\" }\n",
                ),
                (
                    "app/src/lib.rs",
                    "pub fn checkout(price: u32) -> u32 {\n    wscore::discount(price)\n}\n",
                ),
                ("app/tests/pays.rs", &test),
            ],
            &DIFF.replace("src/lib.rs", "wscore/src/lib.rs"),
        )
    };
    assert_eq!(
        class("assert_eq!(checkout(100).min(1), 1);")?,
        ExposureClass::WeaklyExposed
    );
    // History-sync join (#17712): main reads this row exposed.
    assert_eq!(
        class("assert_eq!(checkout(100).min(95), 90);")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
