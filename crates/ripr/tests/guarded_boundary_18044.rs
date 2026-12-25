//! #18044: a compound guard (`is_member && total > 100`) whose related tests
//! pass resolved literals away from the boundary reads `weakly_exposed` with a
//! missing boundary discriminator, matching the single-operand twin in the
//! same crate.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = "pub fn discount(total: i32, is_member: bool) -> i32 {
    if is_member && total > 100 {
        total - 20
    } else {
        total
    }
}

pub fn shipping(weight: i32) -> i32 {
    if weight > 10 {
        20
    } else {
        5
    }
}
";

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,6 +1,6 @@
 pub fn discount(total: i32, is_member: bool) -> i32 {
-    if is_member && total >= 100 {
+    if is_member && total > 100 {
         total - 20
     } else {
         total
@@ -9,7 +9,7 @@ pub fn discount(total: i32, is_member: bool) -> i32 {
 }

 pub fn shipping(weight: i32) -> i32 {
-    if weight >= 10 {
+    if weight > 10 {
         20
     } else {
         5
";

struct TempRepo(PathBuf);

impl TempRepo {
    fn create(tests: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-guarded-boundary-18044-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"guarded-18044\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        let lib =
            format!("{SOURCE}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}\n}}\n");
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
        std::fs::write(root.join("change.diff"), PATCH).map_err(|error| error.to_string())?;
        Ok(Self(root))
    }

    fn check(&self) -> Result<Vec<ripr::Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("change.diff")),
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
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_fn(name: &str, body: &str) -> String {
    format!("    #[test]\n    fn {name}() {{\n        {body}\n    }}\n")
}

fn predicate_for_owner<'a>(
    findings: &'a [ripr::Finding],
    owner: &str,
) -> Result<&'a ripr::Finding, String> {
    let mut matched = findings.iter().filter(|finding| {
        finding.probe.family == ripr::ProbeFamily::Predicate
            && finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|symbol| symbol.0.ends_with(owner))
    });
    match (matched.next(), matched.next()) {
        (Some(finding), None) => Ok(finding),
        other => Err(format!(
            "expected one predicate finding for owner {owner}, got {other:?}"
        )),
    }
}

#[test]
fn compound_guard_away_from_boundary_matches_single_operand_reading() -> Result<(), String> {
    let tests = format!(
        "{}{}",
        test_fn("discounts", "assert_eq!(discount(200, true), 180);"),
        test_fn("shipping_fee", "assert_eq!(shipping(20), 20);"),
    );
    let findings = TempRepo::create(&tests)?.check()?;
    let compound = predicate_for_owner(&findings, "::discount")?;
    let single = predicate_for_owner(&findings, "::shipping")?;
    assert_eq!(compound.class, ExposureClass::WeaklyExposed, "{compound:?}");
    assert_eq!(single.class, ExposureClass::WeaklyExposed, "{single:?}");
    assert!(
        compound
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value == "total == 100"),
        "{compound:?}"
    );
    assert!(
        single
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value == "weight == 10"),
        "{single:?}"
    );
    Ok(())
}

#[test]
fn boundary_on_a_call_that_misses_the_guard_stays_infection_unknown() -> Result<(), String> {
    let source = "pub const FREE_OVER_CENTS: u32 = 5_000;

pub fn shipping_cost(weight_g: u32, order_cents: u32, express: bool) -> u32 {
    if order_cents >= FREE_OVER_CENTS && !express {
        return 0;
    }
    if express { weight_g * 2 } else { weight_g }
}
";
    let patch = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,7 +1,7 @@
 pub const FREE_OVER_CENTS: u32 = 5_000;
\x20
 pub fn shipping_cost(weight_g: u32, order_cents: u32, express: bool) -> u32 {
-    if order_cents > FREE_OVER_CENTS && !express {
+    if order_cents >= FREE_OVER_CENTS && !express {
         return 0;
     }
     if express { weight_g * 2 } else { weight_g }
";
    let tests = test_fn(
        "pins",
        "assert_eq!(shipping_cost(100, 5000, true), 200);\n        assert_eq!(shipping_cost(100, 4999, false), 100);",
    );
    let lib = format!("{source}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}\n}}\n");
    let root = write_custom_lib_and_patch(&lib, patch)?;
    let output = check_in(root)?;
    let finding = predicate_for_owner(&output, "::shipping_cost")?;
    assert_eq!(
        finding.class,
        ExposureClass::InfectionUnknown,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn boundary_witness_with_every_guard_stays_exposed() -> Result<(), String> {
    let tests = test_fn(
        "pins",
        "assert_eq!(discount(100, true), 80);\n        assert_eq!(discount(200, true), 180);",
    );
    let findings = TempRepo::create(&tests)?.check()?;
    let compound = predicate_for_owner(&findings, "::discount")?;
    assert_eq!(compound.class, ExposureClass::Exposed, "{compound:?}");
    Ok(())
}

#[test]
fn boundary_row_that_misses_a_guard_does_not_witness() -> Result<(), String> {
    let tests = test_fn("pins", "assert_eq!(discount(100, false), 100);");
    let findings = TempRepo::create(&tests)?.check()?;
    let compound = predicate_for_owner(&findings, "::discount")?;
    assert_eq!(
        compound.class,
        ExposureClass::InfectionUnknown,
        "{compound:?}"
    );
    Ok(())
}

#[test]
fn unresolved_boundary_operand_with_held_guard_stays_infection_unknown() -> Result<(), String> {
    let tests = test_fn(
        "from_helper",
        "assert_eq!(discount(helper_total(), true), 180);",
    );
    let lib = format!(
        "fn helper_total() -> i32 {{ 200 }}\n{SOURCE}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}\n}}\n"
    );
    let root = write_custom_lib(&lib)?;
    let output = check_in(root)?;
    let compound = predicate_for_owner(&output, "::discount")?;
    assert_eq!(
        compound.class,
        ExposureClass::InfectionUnknown,
        "{compound:?}"
    );
    Ok(())
}

#[test]
fn mixed_resolved_and_unresolved_boundary_rows_stay_infection_unknown() -> Result<(), String> {
    let tests = test_fn(
        "mixed",
        "assert_eq!(discount(200, true), 180);\n        assert_eq!(discount(helper_total(), true), 80);",
    );
    let lib = format!(
        "fn helper_total() -> i32 {{ 100 }}\n{SOURCE}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}\n}}\n"
    );
    let root = write_custom_lib(&lib)?;
    let output = check_in(root)?;
    let compound = predicate_for_owner(&output, "::discount")?;
    assert_eq!(
        compound.class,
        ExposureClass::InfectionUnknown,
        "{compound:?}"
    );
    Ok(())
}

#[test]
fn mixed_resolved_and_unresolved_guard_rows_stay_infection_unknown() -> Result<(), String> {
    let source = SOURCE
        .replace("is_member: bool", "flag: bool")
        .replace("is_member", "flag");
    let patch = PATCH.replace("is_member", "flag");
    let tests = test_fn(
        "mixed",
        "assert_eq!(discount(200, true), 180);\n        assert_eq!(discount(100, helper_flag()), 100);",
    );
    let lib = format!(
        "fn helper_flag() -> bool {{ true }}\n{source}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}\n}}\n"
    );
    let root = write_custom_lib_and_patch(&lib, &patch)?;
    let output = check_in(root)?;
    let compound = predicate_for_owner(&output, "::discount")?;
    assert_eq!(
        compound.class,
        ExposureClass::InfectionUnknown,
        "{compound:?}"
    );
    Ok(())
}

#[test]
fn local_bound_boundary_literal_reads_weakly_exposed() -> Result<(), String> {
    let tests = test_fn(
        "local",
        "let total = 200;\n        assert_eq!(discount(total, true), 180);",
    );
    let findings = TempRepo::create(&tests)?.check()?;
    let compound = predicate_for_owner(&findings, "::discount")?;
    assert_eq!(compound.class, ExposureClass::WeaklyExposed, "{compound:?}");
    assert!(
        compound
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value == "total == 100"),
        "{compound:?}"
    );
    Ok(())
}

fn write_custom_lib(lib: &str) -> Result<PathBuf, String> {
    write_custom_lib_and_patch(lib, PATCH)
}

fn write_custom_lib_and_patch(lib: &str, patch: &str) -> Result<PathBuf, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-guarded-boundary-18044-custom-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"guarded-18044\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(root.join("change.diff"), patch).map_err(|error| error.to_string())?;
    Ok(root)
}

fn check_in(root: PathBuf) -> Result<Vec<ripr::Finding>, String> {
    let output = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let _ = std::fs::remove_dir_all(root);
    Ok(output.findings)
}

#[test]
fn unresolved_guard_operand_stays_infection_unknown() -> Result<(), String> {
    let source = SOURCE
        .replace("is_member: bool", "flag: bool")
        .replace("is_member", "flag");
    let patch = PATCH.replace("is_member", "flag");
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-guarded-boundary-18044-unresolved-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"guarded-18044\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    let tests = test_fn(
        "from_helper",
        "let flag = helper();\n        assert_eq!(discount(200, flag), 180);",
    );
    let lib = format!(
        "fn helper() -> bool {{ true }}\n{source}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}\n}}\n"
    );
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(root.join("change.diff"), patch).map_err(|error| error.to_string())?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let _ = std::fs::remove_dir_all(root);
    let compound = predicate_for_owner(&output.findings, "::discount")?;
    assert_eq!(
        compound.class,
        ExposureClass::InfectionUnknown,
        "{compound:?}"
    );
    Ok(())
}

/// The class a `discount` change reads with `tests` beside helpers whose
/// values ripr does not read.
fn discount_class(tests: &str) -> Result<ExposureClass, String> {
    let lib = format!(
        "{SOURCE}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    fn helper_total() -> i32 {{ std::hint::black_box(100) }}\n    fn helper_flag() -> bool {{ std::hint::black_box(true) }}\n\n{tests}\n}}\n"
    );
    let findings = check_in(write_custom_lib(&lib)?)?;
    Ok(predicate_for_owner(&findings, "::discount")?.class.clone())
}

#[test]
fn a_leading_zero_spelling_of_the_boundary_is_not_away_from_it() -> Result<(), String> {
    // `0100` is 100, where the two versions differ.
    let on = test_fn("pins", "assert_eq!(discount(0100, true), 100);");
    assert_eq!(discount_class(&on)?, ExposureClass::Exposed);
    let away = test_fn("pins", "assert_eq!(discount(0200, true), 180);");
    assert_eq!(discount_class(&away)?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn an_owner_call_with_no_readable_argument_keeps_the_boundary_unknown() -> Result<(), String> {
    let away = "assert_eq!(discount(200, true), 180);";
    let unread = "assert_eq!(discount(helper_total(), helper_flag()), 100);";
    for tests in [
        test_fn("pins", &format!("{away}\n        {unread}")),
        format!("{}{}", test_fn("away", away), test_fn("unread", unread)),
        test_fn(
            "one_line",
            "assert_eq!((discount(200, true), discount(helper_total(), helper_flag())), (180, 100));",
        ),
    ] {
        assert_eq!(
            discount_class(&tests)?,
            ExposureClass::InfectionUnknown,
            "{tests}"
        );
    }
    assert_eq!(
        discount_class(&test_fn("pins", away))?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// The second call on a shared line sits on the boundary, where the two
/// versions differ, so it is read as well as the first.
#[test]
fn a_second_associated_call_on_the_line_reaches_the_boundary() -> Result<(), String> {
    let class = |body: &str| -> Result<ExposureClass, String> {
        let owner = "pub struct Pricing;\n\nimpl Pricing {\n    pub fn discount(total: i32, is_member: bool) -> i32 {\n        if is_member && total > 100 {\n            total - 20\n        } else {\n            total\n        }\n    }\n}\n";
        let patch = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,3 +4,3 @@ impl Pricing {\n     pub fn discount(total: i32, is_member: bool) -> i32 {\n-        if is_member && total >= 100 {\n+        if is_member && total > 100 {\n             total - 20\n";
        let tests = test_fn("pins", body);
        let lib =
            format!("{owner}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}\n}}\n");
        let findings = check_in(write_custom_lib_and_patch(&lib, patch)?)?;
        Ok(predicate_for_owner(&findings, "::discount")?.class.clone())
    };
    assert_eq!(
        class("assert_eq!(Pricing::discount(200, true), 180);")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class(
            "assert_eq!((Pricing::discount(200, true), Pricing::discount(100, true)), (180, 100));"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
