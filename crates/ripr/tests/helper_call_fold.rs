//! Public-API controls for an owner whose changed behavior is invisible only
//! through a local helper call (#18353).
//!
//! The invisibility fold reads `inv(x)` and `id(w)` through the helper's own
//! body when the bare call provably runs the one same-module free function
//! ripr read. A test input that leaves the helper-computed guard false, or
//! that makes the changed product zero, then reads `weakly_exposed` like the
//! helper-free shape, while an input that separates the versions stays
//! `exposed`. Every near miss (a duplicate name, a same-named method, a
//! shadowing closure, a helper in another module, a generic helper) keeps
//! today's `exposed` reading. A recursive helper, or one whose body the fold
//! cannot read, is read by running both versions of the owner (#21318).

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-helper-call-fold-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"helper_call_fold\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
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
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class and infection-stage state of the finding on the line marked
/// `// EDIT`, after a diff that changes that line's `* 10` to `* 11`.
fn reading(lib: &str) -> Result<(ExposureClass, String), String> {
    let line = lib
        .lines()
        .position(|text| text.contains("// EDIT"))
        .map(|at| at + 1)
        .ok_or("premise: the edited line exists")?;
    let current = lib
        .lines()
        .nth(line - 1)
        .ok_or("premise: the edited line text")?;
    if !current.contains("* 11") {
        return Err("premise: the edited line holds `* 11`".to_string());
    }
    let baseline = current.replace("* 11", "* 10");
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{baseline}
+{current}
"
    );
    let found: Vec<(ExposureClass, String)> = TempRepo::create(lib, &diff)?
        .findings()?
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .map(|finding| (finding.class, format!("{:?}", finding.ripr.infect.state)))
        .collect();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(format!("premise: one finding on line {line}: {found:?}")),
    }
}

fn check_reading(label: &str, lib: &str, class: ExposureClass, infect: &str) -> Result<(), String> {
    let (found_class, found_infect) = reading(lib)?;
    if found_class != class || found_infect != infect {
        return Err(format!(
            "{label}: expected {class:?} with infection {infect}, found {found_class:?} with infection {found_infect}"
        ));
    }
    Ok(())
}

/// The issue's s1 shape: the guard goes through `inv`. `through_wrapper`
/// puts a forwarding wrapper `api` in front; else the test calls the owner.
fn guard_lib(through_wrapper: bool, test_call: &str, expected: u32, else_arm: &str) -> String {
    let (wrapper, visibility) = if through_wrapper {
        ("pub fn api(x: u32) -> u32 {\n    owner(x)\n}\n", "")
    } else {
        ("", "pub ")
    };
    format!(
        "fn inv(x: u32) -> u32 {{ 100 - x }}
{visibility}fn owner(x: u32) -> u32 {{
    if inv(x) > 50 {{
        x * 11 // EDIT
    }} else {{
        {else_arm}
    }}
}}
{wrapper}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn t() {{ assert_eq!({test_call}, {expected}); }}
}}
"
    )
}

/// The issue's zd shape: the changed product reads `id(w)`. `helper` is
/// the helper item text, `extra` any further items.
fn zero_lib(
    helper: &str,
    extra: &str,
    owner_prelude: &str,
    test_call: &str,
    expected: u32,
) -> String {
    format!(
        "{helper}
{extra}
fn owner(w: u32) -> u32 {{
{owner_prelude}    id(w) * 11 // EDIT
}}
pub fn api(x: u32) -> u32 {{
    owner(x)
}}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn t() {{ assert_eq!({test_call}, {expected}); }}
}}
"
    )
}

const ID: &str = "fn id(v: u32) -> u32 { v }";

/// `lib` without the wrapper, the test calling the owner directly: a
/// wrapper would be another caller, which the direct reading declines.
fn direct(lib: &str) -> String {
    lib.replace("pub fn api(x: u32) -> u32 {\n    owner(x)\n}\n", "")
        .replace("fn owner(", "pub fn owner(")
}

#[test]
fn a_guard_through_a_helper_that_the_test_input_leaves_false_reads_weakly() -> Result<(), String> {
    // inv(80) = 20, so the edited line never runs.
    check_reading(
        "s1 through api",
        &guard_lib(true, "api(80)", 0, "0"),
        ExposureClass::WeaklyExposed,
        "Weak",
    )?;
    // The direct call already reads weakly on discrimination; the
    // infection stage is what the helper fold changes.
    check_reading(
        "s1 direct",
        &guard_lib(false, "owner(80)", 81, "x + 1"),
        ExposureClass::WeaklyExposed,
        "Weak",
    )
}

#[test]
fn a_guard_through_a_helper_that_the_test_input_enters_stays_exposed() -> Result<(), String> {
    // inv(10) = 90, so the edited line runs and 110 tells `* 11` from `* 10`.
    check_reading(
        "s1 through api, guard true",
        &guard_lib(true, "api(10)", 110, "0"),
        ExposureClass::Exposed,
        "Yes",
    )
}

#[test]
fn a_helper_value_of_zero_reads_weakly() -> Result<(), String> {
    check_reading(
        "zd through api",
        &zero_lib(ID, "", "", "api(0)", 0),
        ExposureClass::WeaklyExposed,
        "Weak",
    )?;
    check_reading(
        "zd direct",
        &direct(&zero_lib(ID, "", "", "owner(0)", 0)),
        ExposureClass::WeaklyExposed,
        "Weak",
    )
}

#[test]
fn a_nonzero_helper_value_stays_exposed() -> Result<(), String> {
    check_reading(
        "zd through api, nonzero",
        &zero_lib(ID, "", "", "api(3)", 33),
        ExposureClass::Exposed,
        "Yes",
    )?;
    check_reading(
        "zd direct, nonzero",
        &direct(&zero_lib(ID, "", "", "owner(3)", 33)),
        ExposureClass::Exposed,
        "Yes",
    )
}

#[test]
fn a_helper_ripr_cannot_prove_it_read_keeps_todays_reading() -> Result<(), String> {
    let cases: [(&str, String); 7] = [
        (
            "declared twice",
            zero_lib(
                ID,
                "mod other {\n    pub fn id(v: u32) -> u32 { v + 1 }\n}",
                "",
                "api(0)",
                0,
            ),
        ),
        (
            "a method of the same name",
            zero_lib(
                ID,
                "pub struct S;\nimpl S {\n    pub fn id(&self, v: u32) -> u32 { v }\n}",
                "",
                "api(0)",
                0,
            ),
        ),
        (
            "shadowed by a local closure",
            zero_lib(ID, "", "    let id = |v: u32| v + 1;\n", "api(0)", 0),
        ),
        (
            "declared in another module",
            zero_lib(
                "mod m {\n    pub fn id(v: u32) -> u32 { v }\n}\nuse m::id;",
                "",
                "",
                "api(0)",
                0,
            ),
        ),
        (
            "generic",
            zero_lib("fn id<T>(v: T) -> T { v }", "", "", "api(0)", 0),
        ),
        (
            "shadowed by a nested fn in the owner",
            zero_lib(ID, "", "    fn id(v: u32) -> u32 { v + 1 }\n", "api(0)", 0),
        ),
        (
            // `inv(150)` underflows `u32`: the real call panics, so the
            // fold must not read it as a value that skips the guard.
            "a helper whose arithmetic overflows at the input",
            guard_lib(true, "api(150)", 0, "0"),
        ),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(label, lib)| check_reading(label, lib, ExposureClass::Exposed, "Yes").err())
        .collect();
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

const INV: &str = "fn inv(x: u32) -> u32 { 100 - x }";

/// #21318: the invisibility fold reads none of these helpers, but both
/// versions of the owner are run with the helpers of its file. At an input
/// where they give one value the test cannot notice the edit, so it reads
/// weakly; at an input where they differ it keeps its credit.
#[test]
fn a_helper_only_the_two_version_run_reads_follows_the_input() -> Result<(), String> {
    for (label, helper) in [
        (
            "recursive",
            "fn id(v: u32) -> u32 { if v == 0 { 0 } else { id(v - 1) + 1 } }",
        ),
        (
            "a local in its body",
            "fn id(v: u32) -> u32 { let y = v; y }",
        ),
        (
            "calls another helper",
            "fn id(v: u32) -> u32 { same(v) }\nfn same(v: u32) -> u32 { v }",
        ),
        (
            "its result under a cast in the owner",
            "fn id(v: u32) -> u64 { v as u64 }",
        ),
    ] {
        let lib = |call: &str, expected: u32| {
            let lib = zero_lib(helper, "", "", call, expected);
            if helper.contains("-> u64") {
                lib.replace("id(w) * 11", "(id(w) as u32) * 11")
            } else {
                lib
            }
        };
        check_reading(
            label,
            &lib("api(0)", 0),
            ExposureClass::WeaklyExposed,
            "Yes",
        )?;
        check_reading(label, &lib("api(3)", 33), ExposureClass::Exposed, "Yes")?;
    }
    Ok(())
}

/// CodeRabbit on #18364: the width rule on its own. The helper's cast is
/// on its own parameter, so no owner-side cast refusal applies and only the
/// return type separates the two rows: the `u32` helper folds to 20 and
/// leaves the guard false, which the infection stage shows. The `u64` one is
/// not folded under the owner's `u32` results; only the run of both versions
/// (#21318) sees that `api(80)` is 0 on each.
#[test]
fn a_helper_whose_return_width_differs_from_the_owners_is_not_folded() -> Result<(), String> {
    let same_width = guard_lib(true, "api(80)", 0, "0");
    check_reading(
        "same return width",
        &same_width,
        ExposureClass::WeaklyExposed,
        "Weak",
    )?;
    let widen = |lib: String| lib.replace(INV, "fn inv(x: u32) -> u64 { 100 - x as u64 }");
    let wider = widen(same_width.clone());
    assert_ne!(wider, same_width);
    check_reading("wider return", &wider, ExposureClass::WeaklyExposed, "Yes")?;
    check_reading(
        "wider return, guard true",
        &widen(guard_lib(true, "api(10)", 110, "0")),
        ExposureClass::Exposed,
        "Yes",
    )
}

/// A cfg-gated helper may be one arm of a pair whose other arm imports a
/// different function under the same name. The index holds one `fn inv`,
/// but on the default build the bare call runs `other::identity`:
/// `identity(80) = 80` enters the guard and 880 tells `* 11` from `* 10`.
/// Folding the inactive `100 - x` arm (`inv(80) = 20`) would read the edit
/// invisible. `cfg_attr` can expand to `cfg`, so it is refused too. The
/// plain-attribute control keeps the same definition without a cfg gate and
/// still folds, so the refusal comes from the gate alone.
#[test]
fn a_cfg_gated_helper_keeps_todays_reading() -> Result<(), String> {
    let pair = guard_lib(true, "api(80)", 880, "0").replace(
        INV,
        "#[cfg(feature = \"fast\")]\nfn inv(x: u32) -> u32 { 100 - x }\n\
         mod other {\n    pub fn identity(x: u32) -> u32 { x }\n}\n\
         #[cfg(not(feature = \"fast\"))]\nuse other::identity as inv;",
    );
    check_reading(
        "cfg arm beside an imported alias",
        &pair,
        ExposureClass::Exposed,
        "Yes",
    )?;
    check_reading(
        "cfg_attr on the sole definition",
        &guard_lib(true, "api(80)", 0, "0").replace(
            INV,
            "#[cfg_attr(test, inline)]\nfn inv(x: u32) -> u32 { 100 - x }",
        ),
        ExposureClass::Exposed,
        "Yes",
    )?;
    check_reading(
        "an attribute macro that may rewrite the body",
        &guard_lib(true, "api(80)", 0, "0")
            .replace(INV, "#[memoize]\nfn inv(x: u32) -> u32 { 100 - x }"),
        ExposureClass::Exposed,
        "Yes",
    )?;
    check_reading(
        "control: the same definition under a plain attribute folds",
        &guard_lib(true, "api(80)", 0, "0")
            .replace(INV, "#[inline]\nfn inv(x: u32) -> u32 { 100 - x }"),
        ExposureClass::WeaklyExposed,
        "Weak",
    )
}
