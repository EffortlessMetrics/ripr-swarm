//! #16524: a changed field initializer inside one `if` branch read `exposed`
//! from a test whose call takes the other branch. `origin_shift(-1)` builds
//! the `else` literal, so `assert_eq!(origin_shift(-1).y, 9)` passes on the
//! old and the new code, yet both the `field_construction` and the
//! `return_value` finding on the changed `then` literal read `exposed`.
//!
//! Infection is now withheld when every related test calls the owner only
//! with integer literals that fold every condition on the path away from the
//! changed line, and nothing else the test or the owner runs can reach it.
//! Every shape the reader cannot follow keeps today's reading.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const POINT: &str = "#[derive(Debug, Default, PartialEq, Clone)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
";

const OWNER: &str = "
pub fn origin_shift(dx: i32) -> Point {
    if dx > 0 {
        Point { x: dx, y: 1 }
    } else {
        Point { x: 0, y: 9 }
    }
}
";

/// The changed line in every owner below: `y: 0` became `y: 1`.
const CHANGED: &str = "y: 1 }";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(source: &str, tests: &str) -> Result<Self, String> {
        Self::with_edit(source, tests, CHANGED, "y: 0 }")
    }

    fn with_edit(source: &str, tests: &str, new: &str, old: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-changed-line-branch-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"changed-line-branch\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        let lib =
            format!("{source}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}\n}}\n");
        let changed: Vec<(usize, &str)> = lib
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(new))
            .map(|(at, line)| (at + 1, line))
            .collect();
        let [(line, text)] = changed.as_slice() else {
            return Err(format!("premise: one changed line, got {changed:?}"));
        };
        let old = text.replacen(new, old, 1);
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old}\n+{text}\n"
        );
        std::fs::write(root.join("src/lib.rs"), &lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    /// The class of the one finding of `family` on the changed line.
    fn class(&self, family: ProbeFamily) -> Result<ExposureClass, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut found = output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.family == family);
        match (found.next(), found.next()) {
            (Some(finding), None) => Ok(finding.class),
            other => Err(format!(
                "premise: exactly one {family:?} finding, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn tests(bodies: &[&str]) -> String {
    bodies
        .iter()
        .enumerate()
        .map(|(at, body)| format!("    #[test]\n    fn pins_{at}() {{\n        {body}\n    }}\n"))
        .collect()
}

/// The `field_construction` and `return_value` classes for `owner` (after
/// [`POINT`] and `extra`) and one test per body.
fn classes(
    owner: &str,
    extra: &str,
    bodies: &[&str],
) -> Result<(ExposureClass, ExposureClass), String> {
    let repo = TempRepo::create(&format!("{POINT}{extra}{owner}"), &tests(bodies))?;
    Ok((
        repo.class(ProbeFamily::FieldConstruction)?,
        repo.class(ProbeFamily::ReturnValue)?,
    ))
}

const WEAK: (ExposureClass, ExposureClass) =
    (ExposureClass::WeaklyExposed, ExposureClass::WeaklyExposed);
const EXPOSED: (ExposureClass, ExposureClass) = (ExposureClass::Exposed, ExposureClass::Exposed);

#[test]
fn a_call_that_takes_the_other_branch_does_not_confirm_the_changed_literal() -> Result<(), String> {
    assert_eq!(
        classes(OWNER, "", &["assert_eq!(origin_shift(-1).y, 9);"])?,
        WEAK
    );
    assert_eq!(
        classes(OWNER, "", &["assert_eq!(origin_shift(0).y, 9);"])?,
        WEAK
    );
    assert_eq!(
        classes(
            OWNER,
            "",
            &["let p = origin_shift(-1);\n        assert_eq!(p.y, 9);"]
        )?,
        WEAK
    );
    assert_eq!(
        classes(
            OWNER,
            "",
            &["assert_eq!(origin_shift(-1), Point { x: 0, y: 9 });"]
        )?,
        WEAK
    );
    Ok(())
}

#[test]
fn a_call_that_takes_the_changed_branch_stays_exposed() -> Result<(), String> {
    assert_eq!(
        classes(OWNER, "", &["assert_eq!(origin_shift(2).y, 1);"])?,
        EXPOSED
    );
    // One reaching call among several keeps the credit, in one test or two.
    assert_eq!(
        classes(
            OWNER,
            "",
            &["assert_eq!(origin_shift(-1).y, 9);\n        assert_eq!(origin_shift(2).y, 1);"]
        )?,
        EXPOSED
    );
    assert_eq!(
        classes(
            OWNER,
            "",
            &[
                "assert_eq!(origin_shift(-1).y, 9);",
                "assert_eq!(origin_shift(2).y, 1);"
            ]
        )?,
        EXPOSED
    );
    Ok(())
}

/// #20682: an owner named like a field it builds is read as any other owner.
#[test]
fn an_owner_named_like_its_field_is_read_the_same() -> Result<(), String> {
    let named_like_field = OWNER.replace("origin_shift", "y");
    assert_eq!(
        classes(&named_like_field, "", &["assert_eq!(y(-1).y, 9);"])?,
        WEAK
    );
    assert_eq!(
        classes(&named_like_field, "", &["assert_eq!(y(2).y, 1);"])?,
        EXPOSED
    );
    Ok(())
}

#[test]
fn an_else_if_chain_and_a_nested_guard_fold_every_condition_on_the_path() -> Result<(), String> {
    let chain = "
pub fn origin_shift(dx: i32) -> Point {
    if dx > 5 {
        Point { x: 5, y: 7 }
    } else if dx > 0 {
        Point { x: dx, y: 1 }
    } else {
        Point { x: 0, y: 9 }
    }
}
";
    assert_eq!(
        classes(chain, "", &["assert_eq!(origin_shift(7).y, 7);"])?,
        WEAK
    );
    assert_eq!(
        classes(chain, "", &["assert_eq!(origin_shift(-1).y, 9);"])?,
        WEAK
    );
    assert_eq!(
        classes(chain, "", &["assert_eq!(origin_shift(2).y, 1);"])?,
        EXPOSED
    );
    let nested = "
pub fn origin_shift(dx: i32) -> Point {
    if dx > -10 {
        if dx > 0 {
            Point { x: dx, y: 1 }
        } else {
            Point { x: 0, y: 9 }
        }
    } else {
        Point { x: 0, y: 8 }
    }
}
";
    assert_eq!(
        classes(nested, "", &["assert_eq!(origin_shift(-20).y, 8);"])?,
        WEAK
    );
    assert_eq!(
        classes(nested, "", &["assert_eq!(origin_shift(3).y, 1);"])?,
        EXPOSED
    );
    Ok(())
}

#[test]
fn immutable_literal_arguments_follow_the_binding_at_the_call() -> Result<(), String> {
    for (body, expected) in [
        (
            "let n = -1;\n        assert_eq!(origin_shift(n).y, 9);",
            WEAK,
        ),
        (
            "let n = 2;\n        assert_eq!(origin_shift(n).y, 1);",
            EXPOSED,
        ),
        (
            "let n = -1;\n        let n = 2;\n        assert_eq!(origin_shift(n).y, 1);",
            EXPOSED,
        ),
        (
            "let n = 2;\n        let n = -1;\n        assert_eq!(origin_shift(n).y, 9);",
            WEAK,
        ),
        (
            "let n = -1;\n        let n = 1 + 1;\n        assert_eq!(origin_shift(n).y, 1);",
            EXPOSED,
        ),
        (
            "let n = -1;\n        assert_eq!(origin_shift(n).y, 9);\n        assert_eq!({ let n = 2; origin_shift(n).y }, 1);",
            EXPOSED,
        ),
        (
            "let mut n = -1;\n        n = 2;\n        assert_eq!(origin_shift(n).y, 1);",
            EXPOSED,
        ),
        (
            "let n = 2;\n        #[cfg(any())] let n = -1;\n        assert_eq!(origin_shift(n).y, 1);",
            EXPOSED,
        ),
        (
            "let n = -1;\n        let r#n = 2;\n        assert_eq!(origin_shift(n).y, 1);",
            EXPOSED,
        ),
        (
            "let n = -1;\n        assert_eq!(origin_shift(r#n).y, 9);",
            WEAK,
        ),
    ] {
        assert_eq!(classes(OWNER, "", &[body])?, expected, "{body}");
    }
    Ok(())
}

#[test]
fn an_argument_the_reader_cannot_fold_keeps_todays_credit() -> Result<(), String> {
    // The value reader folds this one: both versions build the same literal
    // (#20831). Only the returned value is asked, the field is not.
    assert_eq!(
        classes(
            OWNER,
            "",
            &["let n = -1 + 0;\n        assert_eq!(origin_shift(n).y, 9);"]
        )?,
        (ExposureClass::Exposed, ExposureClass::WeaklyExposed)
    );
    // An argument that does not fit the parameter's type is not read.
    let narrow = OWNER.replace("dx: i32", "dx: u8").replace("x: dx", "x: 1");
    assert_eq!(
        classes(&narrow, "", &["assert_eq!(origin_shift(0).y, 9);"])?,
        WEAK
    );
    assert_eq!(
        classes(&narrow, "", &["assert_eq!(origin_shift(300).y, 1);"])?,
        EXPOSED
    );
    Ok(())
}

#[test]
fn code_that_may_reenter_the_owner_keeps_todays_credit() -> Result<(), String> {
    // The other arm calls the owner again with an input that reaches the
    // changed line.
    let recursive = OWNER.replace("Point { x: 0, y: 9 }", "origin_shift(1)");
    assert_eq!(
        classes(&recursive, "", &["assert_eq!(origin_shift(-1).y, 1);"])?,
        EXPOSED
    );
    // A function-pointer constant can call the owner on the changed arm.
    let inline = format!(
        "{POINT}pub fn origin_shift(dx: i32) -> Point {{\n    if dx > 0 {{ Point {{ x: dx, y: 1 }} }} else {{ Point {{ x: 0, y: 9 }} }}\n}}"
    );
    let indirect = format!(
        "    const POSITIVE_SHIFT: fn(i32) -> Point = origin_shift;\n{}",
        tests(&["assert_eq!(origin_shift(-1).y, 9);\n        assert_eq!(POSITIVE_SHIFT(2).y, 1);"])
    );
    let repo = TempRepo::create(&inline, &indirect)?;
    assert_eq!(
        repo.class(ProbeFamily::FieldConstruction)?,
        ExposureClass::Exposed
    );
    for (outer, local, call) in [
        (
            "",
            "use super::origin_shift as POSITIVE_SHIFT;",
            "POSITIVE_SHIFT(2)",
        ),
        (
            "const POSITIVE_SHIFT: fn(i32) -> Point = origin_shift;",
            "",
            "POSITIVE_SHIFT(2)",
        ),
        ("", "use super::origin_shift as Some;", "Some(2)"),
        ("", "const S: fn(i32) -> Point = origin_shift;", "(S)(2)"),
    ] {
        let test = format!("assert_eq!(origin_shift(-1).y, 9);\n        assert_eq!({call}.y, 1);");
        let module = format!("    {local}\n{}", tests(&[&test]));
        let repo = TempRepo::create(&format!("{inline}\n{outer}"), &module)?;
        assert_eq!(
            repo.class(ProbeFamily::FieldConstruction)?,
            ExposureClass::Exposed,
            "{call}"
        );
    }
    // An ordinary prelude constructor still wraps only the opposite-arm read.
    let wrapped = "assert_eq!(Some(origin_shift(-1).y), Some(9));";
    for source in [&inline, &format!("{POINT}{OWNER}")] {
        let repo = TempRepo::create(source, &tests(&[wrapped]))?;
        assert_eq!(
            repo.class(ProbeFamily::FieldConstruction)?,
            ExposureClass::WeaklyExposed
        );
    }
    // An unrelated module's constant cannot rebind this test's constructor.
    let disjoint = format!("{inline}\nmod unrelated {{ pub const Some: i32 = 3; }}");
    let repo = TempRepo::create(&disjoint, &tests(&[wrapped]))?;
    assert_eq!(
        repo.class(ProbeFamily::FieldConstruction)?,
        ExposureClass::WeaklyExposed
    );
    // A hand-written trait impl in the file may run the owner.
    let impl_block = "pub struct Wrap(pub i32);\nimpl PartialEq<i32> for Wrap {\n    fn eq(&self, _: &i32) -> bool {\n        origin_shift(1).y == 1\n    }\n}\n";
    assert_eq!(
        classes(OWNER, impl_block, &["assert_eq!(origin_shift(-1).y, 9);"])?,
        EXPOSED
    );
    // A helper the test calls may run the owner.
    let helper = "pub fn helper() -> i32 {\n    origin_shift(1).y * 0\n}\n";
    assert_eq!(
        classes(
            OWNER,
            helper,
            &["let n = helper();\n        assert_eq!(origin_shift(-1).y, 9 + n);"]
        )?,
        EXPOSED
    );
    Ok(())
}

#[test]
fn a_one_line_field_initializer_is_confirmed_only_by_a_reaching_literal_call() -> Result<(), String>
{
    for field in ["y", "lift"] {
        let source = format!(
            "pub struct Point {{ pub x: i32, pub {field}: i32 }}\n\
             pub fn origin_shift(dx: i32) -> Point {{\n    \
             if dx > 0 {{ Point {{ x: dx, {field}: 1 }} }} else {{ Point {{ x: 0, {field}: 9 }} }}\n}}"
        );
        let then_field = format!("{field}: 1");
        let else_field = format!("{field}: 9");
        for (new, old, arg, expected, class) in [
            (
                &then_field,
                format!("{field}: 0"),
                -1,
                9,
                ExposureClass::WeaklyExposed,
            ),
            (
                &then_field,
                format!("{field}: 0"),
                2,
                1,
                ExposureClass::Exposed,
            ),
            (
                &else_field,
                format!("{field}: 8"),
                2,
                1,
                ExposureClass::WeaklyExposed,
            ),
            (
                &else_field,
                format!("{field}: 8"),
                -1,
                9,
                ExposureClass::Exposed,
            ),
        ] {
            let body = format!("assert_eq!(origin_shift({arg}).{field}, {expected});");
            let repo = TempRepo::with_edit(&source, &tests(&[&body]), new, &old)?;
            assert_eq!(
                repo.class(ProbeFamily::FieldConstruction)?,
                class,
                "{body}, edit {old} -> {new}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_line_the_reader_cannot_place_in_one_arm_keeps_todays_credit() -> Result<(), String> {
    // Changing the guard on the same line also changes what the else-arm
    // test sees. A matching field token alone must not assign the whole edit.
    let source = format!(
        "{POINT}
pub fn origin_shift(dx: i32) -> Point {{
    if dx > 0 {{ Point {{ x: dx, y: 1 }} }} else {{ Point {{ x: 0, y: 9 }} }}
}}
"
    );
    let repo = TempRepo::with_edit(
        &source,
        &tests(&["assert_eq!(origin_shift(-1).y, 9);"]),
        "dx > 0 { Point { x: dx, y: 1",
        "dx > -2 { Point { x: dx, y: 0",
    )?;
    assert_eq!(
        repo.class(ProbeFamily::FieldConstruction)?,
        ExposureClass::Exposed
    );
    // A match arm rebinds the parameter's name, so the condition does not
    // read the call's argument.
    let shadowed = "
pub fn origin_shift(dx: i32) -> Point {
    match -dx {
        dx => {
            if dx > 0 {
                Point { x: dx, y: 1 }
            } else {
                Point { x: 0, y: 9 }
            }
        }
    }
}
";
    let repo = TempRepo::create(
        &format!("{POINT}{shadowed}"),
        &tests(&["assert_eq!(origin_shift(-1).y, 1);"]),
    )?;
    assert_eq!(
        repo.class(ProbeFamily::FieldConstruction)?,
        ExposureClass::Exposed
    );
    Ok(())
}
