//! A private helper below `from_str` of `impl FromStr for T`, called by a
//! test as `T::from_str(..)` (#20723).
//!
//! The helper chain already climbed from the helper to `from_str`, but no
//! test related to that entry, so the finding read "No test is seen calling"
//! although the test ran the changed line. The relation is reach only: the
//! finding reads what a free public caller of the same helper reads, and no
//! case here may read `exposed`.

use ripr::domain::{RelationReason, StageState};
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const WAS: &str = "    n * 2";
const CHANGED: &str = "    n * 3";

const SCALE: &str = "fn scale(n: u64) -> u64 {
    n * 3
}
";

/// `impl FromStr for <ty>` calling `helper`.
fn from_str_impl(ty: &str, helper: &str) -> String {
    format!(
        "impl FromStr for {ty} {{
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {{
        let n: u64 = s.parse().map_err(|_| \"bad\".to_string())?;
        Ok({ty}({helper}(n)))
    }}
}}
"
    )
}

fn size_lib(extra: &str) -> String {
    format!(
        "use std::str::FromStr;

#[derive(Debug, PartialEq)]
pub struct Size(pub u64);

{SCALE}
{}
{extra}",
        from_str_impl("Size", "scale")
    )
}

fn api(imports: &str, call: &str) -> String {
    format!(
        "{imports}

#[test]
fn pins() {{
    assert_eq!({call}, Ok(Size(225)));
}}
"
    )
}

const IMPORTS: &str = "use app::Size;\nuse std::str::FromStr;";
const CALL: &str = "Size::from_str(\"75\")";

fn inline_tests(imports: &str) -> String {
    format!(
        "
#[cfg(test)]
mod tests {{
    {imports}

    #[test]
    fn pins() {{
        assert_eq!(Size::from_str(\"75\"), Ok(Size(225)));
    }}
}}
"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The findings of the `changed` line of `changed_file` in a crate of
/// `files`, which read `was` before.
fn check(changed_file: &str, files: &[(&str, &str)]) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-from-str-entry-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let line = files
        .iter()
        .find(|(path, _)| *path == changed_file)
        .and_then(|(_, text)| text.lines().position(|line| line == CHANGED))
        .map(|index| index + 1)
        .ok_or("premise: the changed line is in the changed file")?;
    let diff = format!(
        "diff --git a/{changed_file} b/{changed_file}
index 1111111..2222222 100644
--- a/{changed_file}
+++ b/{changed_file}
@@ -{line},1 +{line},1 @@
-{WAS}
+{CHANGED}
"
    );
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";
    let base = [("Cargo.toml", manifest), ("diff.patch", diff.as_str())];
    for (relative, text) in base.iter().chain(files) {
        let path = repo.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {relative} directory failed: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {relative} failed: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if output.findings.is_empty() {
        return Err("premise: the changed line yields a finding".to_string());
    }
    Ok(output.findings)
}

fn lib_and_test(lib: &str, test: &str) -> Result<Vec<Finding>, String> {
    check("src/lib.rs", &[("src/lib.rs", lib), ("tests/api.rs", test)])
}

fn assert_reached(findings: &[Finding], control: &str) {
    for finding in findings {
        assert!(
            finding.related_tests.iter().any(|test| test.name == "pins"
                && test.relation_reason == Some(RelationReason::HelperOwnerCall)),
            "{control}: {finding:?}"
        );
        assert_eq!(
            finding.ripr.reach.state,
            StageState::Yes,
            "{control}: {finding:?}"
        );
        assert_eq!(finding.static_limit_kind, None, "{control}: {finding:?}");
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{control}: {finding:?}"
        );
    }
}

fn assert_not_reached(findings: &[Finding], control: &str) {
    for finding in findings {
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.relation_reason != Some(RelationReason::HelperOwnerCall)),
            "{control}: {finding:?}"
        );
        assert_ne!(
            finding.ripr.reach.state,
            StageState::Yes,
            "{control}: {finding:?}"
        );
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{control}: {finding:?}"
        );
    }
}

#[test]
fn an_integration_test_reaches_the_helper_through_from_str() -> Result<(), String> {
    assert_reached(
        &lib_and_test(&size_lib(""), &api(IMPORTS, CALL))?,
        "integration",
    );
    Ok(())
}

/// The finding reads what the same helper reads below a public free function.
#[test]
fn the_reading_matches_a_free_public_caller() -> Result<(), String> {
    let free = format!(
        "#[derive(Debug, PartialEq)]
pub struct Size(pub u64);

{SCALE}
pub fn parse_size(s: &str) -> Result<Size, String> {{
    let n: u64 = s.parse().map_err(|_| \"bad\".to_string())?;
    Ok(Size(scale(n)))
}}
"
    );
    let free = lib_and_test(
        &free,
        &api("use app::{Size, parse_size};", "parse_size(\"75\")"),
    )?;
    let from_str = lib_and_test(&size_lib(""), &api(IMPORTS, CALL))?;
    let readings = |findings: &[Finding]| {
        findings
            .iter()
            .map(|finding| (finding.class.clone(), finding.ripr.reach.state.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(readings(&from_str), readings(&free));
    Ok(())
}

#[test]
fn a_test_module_beside_the_impl_reaches_the_helper() -> Result<(), String> {
    for imports in [
        "use super::*;",
        "use super::Size;\n    use std::str::FromStr;",
    ] {
        let lib = size_lib(&inline_tests(imports));
        assert_reached(&check("src/lib.rs", &[("src/lib.rs", &lib)])?, imports);
    }
    Ok(())
}

/// bytesize's layout: the type is declared in `lib.rs`, the impl and its
/// helper in `parse.rs`, and `from_str` calls the helper at two sites.
#[test]
fn a_type_declared_beside_the_impls_module_is_reached() -> Result<(), String> {
    // bytesize also invokes its own macros in `lib.rs`.
    let lib = "mod parse;\n\n#[derive(Debug, PartialEq)]\npub struct Size(pub u64);\n\nmacro_rules! nothing {\n    () => {};\n}\nnothing!();\n";
    let parse = "use std::str::FromStr;

use super::Size;

fn scale(n: u64) -> u64 {
    n * 3
}

impl FromStr for Size {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Ok(n) = s.parse::<u64>() {
            return Ok(Size(scale(n)));
        }
        Ok(Size(scale(1)))
    }
}
";
    let test = api(IMPORTS, CALL);
    // bytesize also gates an unrelated item beside the impl.
    let parse =
        &format!("{parse}\n#[cfg(feature = \"std\")]\nimpl std::error::Error for Size {{}}\n");
    assert_reached(
        &check(
            "src/parse.rs",
            &[
                ("src/lib.rs", lib),
                ("src/parse.rs", parse),
                ("tests/api.rs", &test),
            ],
        )?,
        "integration",
    );
    Ok(())
}

/// Two `from_str` impls share the name; the path names the type.
#[test]
fn the_spelled_type_picks_one_of_two_impls() -> Result<(), String> {
    let other = format!(
        "#[derive(Debug, PartialEq)]\npub struct Other(pub u64);\n\nfn keep(n: u64) -> u64 {{\n    n\n}}\n\n{}",
        from_str_impl("Other", "keep")
    );
    assert_reached(
        &lib_and_test(&size_lib(&other), &api(IMPORTS, CALL))?,
        "Size::from_str",
    );
    let others = "use app::Other;\nuse std::str::FromStr;\n\n#[test]\nfn pins() {\n    assert_eq!(Other::from_str(\"75\"), Ok(Other(75)));\n}\n";
    assert_not_reached(
        &lib_and_test(&size_lib(&other), others)?,
        "only Other::from_str",
    );
    Ok(())
}

#[test]
fn a_type_whose_name_ends_alike_is_not_the_type() -> Result<(), String> {
    let big = format!(
        "#[derive(Debug, PartialEq)]\npub struct BigSize(pub u64);\n\n{}",
        from_str_impl("BigSize", "u64::from")
    );
    let test = "use app::BigSize;\nuse std::str::FromStr;\n\n#[test]\nfn pins() {\n    assert_eq!(BigSize::from_str(\"75\"), Ok(BigSize(75)));\n}\n";
    assert_not_reached(&lib_and_test(&size_lib(&big), test)?, "BigSize");
    Ok(())
}

/// `Size::from_str` runs the inherent function, not the trait's.
#[test]
fn an_inherent_from_str_shadows_the_trait_method() -> Result<(), String> {
    let inherent = "impl Size {\n    pub fn from_str(_s: &str) -> Result<Size, String> {\n        Ok(Size(225))\n    }\n}\n";
    assert_not_reached(
        &lib_and_test(&size_lib(inherent), &api("use app::Size;", CALL))?,
        "inherent",
    );
    Ok(())
}

#[test]
fn a_local_trait_named_from_str_is_not_the_standard_one() -> Result<(), String> {
    let lib = size_lib("").replace(
        "use std::str::FromStr;\n",
        "pub trait FromStr: Sized {\n    type Err;\n    fn from_str(s: &str) -> Result<Self, Self::Err>;\n}\n",
    );
    assert_not_reached(
        &lib_and_test(&lib, &api("use app::{FromStr, Size};", CALL))?,
        "local trait",
    );
    Ok(())
}

/// A test that imports the other trait runs its method, not `FromStr`'s.
#[test]
fn another_traits_from_str_on_the_type_refuses() -> Result<(), String> {
    let other = "pub trait Loose: Sized {\n    fn from_str(s: &str) -> Result<Self, String>;\n}\n\nimpl Loose for Size {\n    fn from_str(_s: &str) -> Result<Size, String> {\n        Ok(Size(225))\n    }\n}\n";
    let lib = size_lib(other).replace("impl FromStr for Size", "impl std::str::FromStr for Size");
    let lib = lib.replace("use std::str::FromStr;\n", "");
    assert_not_reached(
        &lib_and_test(&lib, &api("use app::{Loose, Size};", CALL))?,
        "second trait",
    );
    Ok(())
}

#[test]
fn a_type_of_the_name_from_elsewhere_is_not_the_type() -> Result<(), String> {
    for imports in [
        "use std::str::FromStr;\nuse other::Size;",
        "use std::str::FromStr;\nuse app::Size as Real;\n\n#[derive(Debug, PartialEq)]\nstruct Size(u64);\nimpl FromStr for Size {\n    type Err = String;\n    fn from_str(_s: &str) -> Result<Self, String> {\n        Ok(Size(225))\n    }\n}",
    ] {
        assert_not_reached(&lib_and_test(&size_lib(""), &api(imports, CALL))?, imports);
    }
    Ok(())
}

#[test]
fn a_local_type_in_the_test_module_shadows_the_glob() -> Result<(), String> {
    let lib = size_lib(&inline_tests(
        "use super::*;\n\n    mod foreign {\n        #[derive(Debug, PartialEq)]\n        pub struct Size(pub u64);\n    }\n    use foreign::Size;",
    ));
    assert_not_reached(&check("src/lib.rs", &[("src/lib.rs", &lib)])?, "shadow");
    Ok(())
}

#[test]
fn a_gated_or_generated_impl_refuses() -> Result<(), String> {
    let gated = size_lib("").replace(
        "impl FromStr for Size",
        "#[cfg(feature = \"parse\")]\nimpl FromStr for Size",
    );
    assert_not_reached(&lib_and_test(&gated, &api(IMPORTS, CALL))?, "cfg impl");
    let spliced = size_lib("macro_rules! extra {\n    () => {};\n}\nextra!();\n");
    assert_not_reached(&lib_and_test(&spliced, &api(IMPORTS, CALL))?, "item macro");
    let generated = format!(
        "use std::str::FromStr;\n\n#[derive(Debug, PartialEq)]\npub struct Size(pub u64);\n\n{SCALE}\nmacro_rules! parses {{\n    ($ty:ident) => {{\n        {}\n    }};\n}}\nparses!(Size);\n",
        from_str_impl("$ty", "scale")
    );
    assert_not_reached(
        &lib_and_test(&generated, &api(IMPORTS, CALL))?,
        "generated impl",
    );
    let inherent = size_lib(
        "macro_rules! own {\n    ($ty:ident) => {\n        impl $ty {\n            pub fn from_str(_s: &str) -> Result<$ty, String> {\n                Ok($ty(225))\n            }\n        }\n    };\n}\nown!(Size);\n",
    );
    assert_not_reached(
        &lib_and_test(&inherent, &api(IMPORTS, CALL))?,
        "generated inherent",
    );
    Ok(())
}

/// Only a `macro_rules!` file that holds the word `from_str` is parsed for one.
/// A file that does not parse, such as a compile-fail input, refuses with or
/// without the word.
#[test]
fn a_macro_in_another_file_refuses_only_when_it_may_write_from_str() -> Result<(), String> {
    let lib = format!("mod own;\n{}", size_lib(""));
    let test = api(IMPORTS, CALL);
    let with = |path: &str, text: &str| {
        check(
            "src/lib.rs",
            &[
                ("src/lib.rs", &lib),
                ("src/own.rs", ""),
                (path, text),
                ("tests/api.rs", &test),
            ],
        )
    };
    let own = |name: &str| {
        format!(
            "use crate::Size;

macro_rules! own {{
    ($ty:ident) => {{
        impl $ty {{
            pub fn {name}(_s: &str) -> Result<$ty, String> {{
                Ok($ty(225))
            }}
        }}
    }};
}}
own!(Size);
"
        )
    };
    let broken = |name: &str| {
        format!("macro_rules! own {{\n    () => {{ fn {name}() {{}} }};\n}}\n\nfn broken( {{\n")
    };
    assert_reached(&with("src/own.rs", &own("read"))?, "macro without the word");
    assert_not_reached(&with("src/own.rs", &own("from_str"))?, "macro with it");
    let input = "tests/ui/broken.rs";
    assert_not_reached(&with(input, &broken("read"))?, "unparsed without the word");
    assert_not_reached(&with(input, &broken("from_str"))?, "unparsed with it");
    Ok(())
}

/// The existing multi-caller rule: a second caller that tests also reach
/// leaves the chain undecided.
#[test]
fn a_second_tested_caller_is_never_credited() -> Result<(), String> {
    let second = "pub fn doubled(n: u64) -> u64 {\n    scale(n)\n}\n";
    let test = format!(
        "{}\n#[test]\nfn other() {{\n    assert_eq!(app::doubled(1), 3);\n}}\n",
        api(IMPORTS, CALL)
    );
    let findings = lib_and_test(&size_lib(second), &test)?;
    // Two reached callers carry reach at most (#21668): which caller a test
    // enters through decides a value.
    for finding in &findings {
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "two tested callers: {finding:?}"
        );
    }
    Ok(())
}
