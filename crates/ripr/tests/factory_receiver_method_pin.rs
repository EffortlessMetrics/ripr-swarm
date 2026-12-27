//! #20447: `version("1.0.0-alpha").is_prerelease()` pins the method as
//! `let v: Version = version("1.0.0-alpha"); v.is_prerelease()` does. The
//! declared return type of the function that builds the value types it.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const BEFORE: &str = "#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub major: u64,
    pub pre: String,
}

pub fn version_of(text: &str) -> Version {
    Version { major: 1, pre: text.to_string() }
}

impl Version {
    pub fn parse(text: &str) -> Result<Version, String> {
        match text.split_once('-') {
            Some((_, pre)) => Ok(version_of(pre)),
            None if text.is_empty() => Err(\"empty\".to_string()),
            None => Ok(version_of(\"\")),
        }
    }
";

const ADDED: &str = "
    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
";

const HELPER: &str = "fn version(text: &str) -> Version {\n    Version::parse(text).unwrap()\n}\n";

const PINS: &str = "assert_eq!(version(\"1.0.0-a\").is_prerelease(), true);\n    assert_eq!(version(\"1.0.0\").is_prerelease(), false);";

/// A type of the test file whose method shares the owner's name.
const RIVAL: &str =
    "struct Rival;\nimpl Rival {\n    fn is_prerelease(&self) -> bool {\n        true\n    }\n}\n";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    /// A crate whose library gains `is_prerelease`, with `library_tests`
    /// appended to the library and `files` beside it.
    fn create(library_tests: &str, files: &[(&str, &str)]) -> Result<Self, String> {
        Self::create_named("src/lib.rs", &|text| text.to_string(), library_tests, files)
    }

    /// [`Self::create`] with the text of the type at `path`, passed through
    /// `rename`.
    fn create_named(
        path: &str,
        rename: &dyn Fn(&str) -> String,
        library_tests: &str,
        files: &[(&str, &str)],
    ) -> Result<Self, String> {
        let (before, added) = (rename(BEFORE), rename(ADDED));
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-factory-receiver-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let context: String = before.lines().map(|line| format!(" {line}\n")).collect();
        let added_lines: String = added.lines().map(|line| format!("+{line}\n")).collect();
        let old = before.lines().count() + 1;
        let new = old + added.lines().count();
        let patch = format!(
            "diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,{old} +1,{new} @@\n{context}{added_lines} }}\n"
        );
        let write = |file: &str, text: &str| {
            let path = root.join(file);
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(path, text))
                .map_err(|error| error.to_string())
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"factory_receiver\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write(path, &format!("{before}{added}}}\n{library_tests}"))?;
        for (file, text) in files {
            write(file, text)?;
        }
        write("diff.patch", &patch)?;
        Ok(Self { root })
    }

    /// The class of the one finding, on the added body.
    fn class(&self) -> Result<ExposureClass, String> {
        let findings = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?
        .findings;
        match findings.as_slice() {
            [finding] if finding.probe.expression == "!self.pre.is_empty()" => {
                Ok(finding.class.clone())
            }
            _ => Err(format!("expected one finding on the body: {findings:?}")),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class with one integration test file: its items, then its test.
fn class_of(items: &str, body: &str) -> Result<ExposureClass, String> {
    let file = format!("{items}\n#[test]\nfn reads_the_answer() {{\n    {body}\n}}\n");
    TempRepo::create("", &[("tests/answer.rs", &file)])?.class()
}

#[test]
fn a_receiver_built_by_a_function_that_declares_its_type_pins_the_method() -> Result<(), String> {
    let import = "use factory_receiver::Version;\n";
    for (items, body) in [
        // The control: the annotated binding.
        (
            format!("{import}{HELPER}"),
            "let v: Version = version(\"1.0.0-a\");\n    assert_eq!(v.is_prerelease(), true);",
        ),
        (format!("{import}{HELPER}"), PINS),
        (
            format!("{import}{HELPER}"),
            "let v = version(\"1.0.0-a\");\n    assert!(v.is_prerelease());",
        ),
        (
            format!("{import}#[track_caller]\n{HELPER}"),
            "assert!(!version(\"1.0.0\").is_prerelease());",
        ),
        // The helper shares its name with the constructor it wraps.
        (
            format!("{import}{}", HELPER.replace("fn version", "fn parse")),
            "assert_eq!(parse(\"1.0.0-a\").is_prerelease(), true);",
        ),
        // A function of the library.
        (
            "use factory_receiver::version_of;\n".to_string(),
            "assert_eq!(version_of(\"\").is_prerelease(), false);",
        ),
    ] {
        assert_eq!(
            class_of(&items, body)?,
            ExposureClass::Exposed,
            "{items}{body}"
        );
    }
    Ok(())
}

#[test]
fn a_helper_of_a_test_module_types_its_receiver() -> Result<(), String> {
    // semver's layout: `mod util; use crate::util::*;`.
    let util = format!("use factory_receiver::Version;\n\n#[track_caller]\npub(super) {HELPER}");
    let test = format!(
        "mod util;\n\nuse crate::util::*;\n\n#[test]\nfn reads_the_answer() {{\n    {PINS}\n}}\n"
    );
    let beside = TempRepo::create(
        "",
        &[("tests/util/mod.rs", &util), ("tests/answer.rs", &test)],
    )?;
    assert_eq!(beside.class()?, ExposureClass::Exposed);

    // Several test files mount the module, and the import is spelled out.
    let other = "mod util;\n\n#[test]\nfn parses() {\n    assert_eq!(util::version(\"1.0.0\").major, 1);\n}\n";
    for import in [
        "use util::*;",
        "use util::version;",
        "use crate::util::{version};\nuse factory_receiver::*;",
    ] {
        let test =
            format!("mod util;\n\n{import}\n\n#[test]\nfn reads_the_answer() {{\n    {PINS}\n}}\n");
        let shared = TempRepo::create(
            "",
            &[
                ("tests/util/mod.rs", &util),
                ("tests/other.rs", other),
                ("tests/answer.rs", &test),
            ],
        )?;
        assert_eq!(shared.class()?, ExposureClass::Exposed, "{import}");
    }

    let inline = format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{HELPER}\n    #[test]\n    fn reads_the_answer() {{\n    {PINS}\n    }}\n}}\n"
    );
    assert_eq!(
        TempRepo::create(&inline, &[])?.class()?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_receiver_whose_builder_is_not_certain_is_not_credited() -> Result<(), String> {
    let import = "use factory_receiver::Version;\n";
    let mention = "let _ = Version::parse(\"1\").map(|v| v.is_prerelease());\n    ";
    for (items, body) in [
        // Another type's method of the same name.
        (
            format!("{import}{RIVAL}fn version(_: &str) -> Rival {{\n    Rival\n}}\n"),
            format!("{mention}assert!(version(\"1.0.0-a\").is_prerelease());"),
        ),
        // The test's own closure or nested function takes the call.
        (
            format!("{import}{RIVAL}{HELPER}"),
            format!(
                "{mention}let version = |_: &str| Rival;\n    assert!(version(\"1.0.0-a\").is_prerelease());"
            ),
        ),
        (
            format!("{import}{RIVAL}{HELPER}"),
            format!(
                "{mention}fn version(_: &str) -> Rival {{\n        Rival\n    }}\n    assert!(version(\"1.0.0-a\").is_prerelease());"
            ),
        ),
        // The helper's `Version` is a type of the test file.
        (
            RIVAL.replace("Rival", "Version") + "fn version(_: &str) -> Version {\n    Version\n}\n",
            "let _ = factory_receiver::Version::parse(\"1\").map(|v| v.is_prerelease());\n    assert!(version(\"1.0.0-a\").is_prerelease());".to_string(),
        ),
        // The declared name is a type parameter.
        (
            format!(
                "{RIVAL}trait Built {{\n    fn built() -> Self;\n    fn is_prerelease(&self) -> bool;\n}}\nimpl Built for Rival {{\n    fn built() -> Self {{\n        Rival\n    }}\n    fn is_prerelease(&self) -> bool {{\n        true\n    }}\n}}\nfn version<Version: Built>(_: &str) -> Version {{\n    Version::built()\n}}\n"
            ),
            "let _ = factory_receiver::Version::parse(\"1\").map(|v| v.is_prerelease());\n    assert!(version::<Rival>(\"1.0.0-a\").is_prerelease());".to_string(),
        ),
        // An attribute that may be a macro rewrites the helper.
        (
            format!("{import}#[testkit::builder]\n{HELPER}"),
            "assert!(version(\"1.0.0-a\").is_prerelease());".to_string(),
        ),
        // More than the call decides the condition.
        (
            format!("{import}{HELPER}"),
            "assert!(version(\"1.0.0-a\").is_prerelease() || true);".to_string(),
        ),
        // The type is certain, the assertion is not one of the method.
        (
            format!("{import}{HELPER}"),
            "version(\"1.0.0-a\").is_prerelease();\n    assert_eq!(version(\"1.0.0-a\").major, 1);"
                .to_string(),
        ),
    ] {
        assert_ne!(
            class_of(&items, &body)?,
            ExposureClass::Exposed,
            "{items}{body}"
        );
    }
    Ok(())
}

#[test]
fn a_test_module_helper_another_binding_may_replace_is_not_credited() -> Result<(), String> {
    let util = format!("use factory_receiver::Version;\n\npub {HELPER}");
    let rival_util = format!("{RIVAL}pub fn version(_: &str) -> Rival {{\n    Rival\n}}\n");
    let rival_util = rival_util
        .replace("struct Rival", "pub struct Rival")
        .replace("    fn is_", "    pub fn is_");
    let mention = "let _ = factory_receiver::Version::parse(\"1\").map(|v| v.is_prerelease());";
    for (util, items, body) in [
        // A nested scope of the test binds the name first.
        (
            &util,
            format!("mod rival {{\n{rival_util}}}\n"),
            "use rival::*;",
        ),
        (
            &util,
            format!("mod rival {{\n{rival_util}}}\n"),
            "use rival::version;",
        ),
        // `r#version` is the same name.
        (
            &util,
            format!("mod rival {{\n{rival_util}}}\n"),
            "use rival::version as r#version;",
        ),
        (&util, RIVAL.to_string(), "let r#version = |_: &str| Rival;"),
        (&util, RIVAL.to_string(), "let version = |_: &str| Rival;"),
        // The module's function builds another type.
        (&rival_util, String::new(), ""),
    ] {
        let test = format!(
            "mod util;\n\nuse util::version;\n\n{items}\n#[test]\nfn reads_the_answer() {{\n    {body}\n    {mention}\n    assert!(version(\"1.0.0-a\").is_prerelease());\n}}\n"
        );
        let repo = TempRepo::create(
            "",
            &[("tests/util/mod.rs", util), ("tests/answer.rs", &test)],
        )?;
        assert_ne!(repo.class()?, ExposureClass::Exposed, "{test}");
    }
    Ok(())
}

/// The type lives in a child module, and the helper beside the library's tests
/// sees it through the re-exports of the library root.
#[test]
fn a_helper_names_its_type_through_reexports() -> Result<(), String> {
    for root in [
        "mod version;\npub use version::Version;\n",
        "mod version;\nuse version::Version;\n",
        "pub mod version;\npub use self::version::*;\n",
        "mod version;\npub mod prelude {\n    pub use crate::version::Version;\n}\npub use prelude::*;\n",
    ] {
        let library = format!(
            "{root}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{HELPER}\n    #[test]\n    fn reads_the_answer() {{\n    {PINS}\n    }}\n}}\n"
        );
        let repo = TempRepo::create_named(
            "src/version.rs",
            &|text| text.to_string(),
            "",
            &[("src/lib.rs", &library)],
        )?;
        assert_eq!(repo.class()?, ExposureClass::Exposed, "{root}");
    }
    Ok(())
}

/// Another build, an included file or a macro may give the name to the
/// standard library's type in the helper's module.
#[test]
fn a_helper_whose_type_name_may_be_taken_is_not_credited() -> Result<(), String> {
    const TEST: &str = "use factory_receiver::h::built;\n\n#[test]\nfn reads_the_answer() {\n    assert_eq!(built().is_zero(), true);\n}\n";
    let as_duration = |text: &str| {
        text.replace("Version", "Duration")
            .replace("is_prerelease", "is_zero")
    };
    let gated = |text: &str| {
        as_duration(text)
            .replace(
                "pub struct Duration",
                "#[cfg(feature = \"own\")]\npub struct Duration",
            )
            .replace("impl Duration", "#[cfg(feature = \"own\")]\nimpl Duration")
            .replace(
                "pub fn version_of",
                "#[cfg(feature = \"own\")]\npub fn version_of",
            )
    };
    let module = |uses: &str| {
        format!("{uses}\npub fn built() -> Duration {{\n    Duration::from_secs(0)\n}}\n")
    };
    let run = |rename: &dyn Fn(&str) -> String, root: &str, helper: &str| {
        let library = format!("{root}\npub mod h;\n");
        TempRepo::create_named(
            "src/clock.rs",
            rename,
            "",
            &[
                ("src/lib.rs", &library),
                ("src/h.rs", helper),
                ("src/inc.rs", "use std::time::Duration;\n"),
                ("tests/answer.rs", TEST),
            ],
        )?
        .class()
    };
    let import = "use crate::clock::*;\n";
    // The control: the same layout with nothing in the way.
    assert_eq!(
        run(&as_duration, "pub mod clock;", &module(import))?,
        ExposureClass::Exposed
    );
    let plain: &dyn Fn(&str) -> String = &as_duration;
    for (rename, root, uses) in [
        // The glob is compiled out.
        (
            plain,
            "pub mod clock;",
            "#[cfg(feature = \"own\")]\nuse crate::clock::*;\n#[cfg(not(feature = \"own\"))]\nuse std::time::*;\n",
        ),
        // The declaration is.
        (
            &gated,
            "pub mod clock;",
            "use crate::clock::*;\nuse std::time::*;\n",
        ),
        // An explicit import beats the glob from inside a file or a macro.
        (
            plain,
            "pub mod clock;",
            "use crate::clock::*;\ninclude!(\"inc.rs\");\n",
        ),
        (
            plain,
            "macro_rules! imports {\n    () => {\n        use std::time::Duration;\n    };\n}\npub mod clock;",
            "use crate::clock::*;\nimports!();\n",
        ),
        // The same import, written without a space.
        (
            plain,
            "pub mod clock;",
            "use crate::clock::*;\nuse{std::time::Duration};\n",
        ),
        // The root mounts `clock`, and `compat::clock` is another module.
        (
            plain,
            "pub mod clock;\npub mod compat {\n    pub use std::time as clock;\n}",
            "use crate::compat::clock::Duration;\n",
        ),
        (
            plain,
            "pub mod clock;\npub mod compat {\n    pub use std::time as clock;\n}",
            "use crate::compat::clock::*;\n",
        ),
    ] {
        assert_ne!(
            run(rename, root, &module(uses))?,
            ExposureClass::Exposed,
            "{root}\n{uses}"
        );
    }
    // The declaring module is compiled out, and a twin stands in for it.
    let in_module = |text: &str| {
        let text = as_duration(text);
        if text.starts_with("#[derive") {
            format!("#[cfg(feature = \"own\")]\npub mod clock {{\n{text}")
        } else {
            text
        }
    };
    let twin = "}\n#[cfg(not(feature = \"own\"))]\npub mod clock {\n    pub use std::time::Duration;\n}\npub mod h;\n";
    let repo = TempRepo::create_named(
        "src/lib.rs",
        &in_module,
        twin,
        &[("src/h.rs", &module(import)), ("tests/answer.rs", TEST)],
    )?;
    assert_ne!(repo.class()?, ExposureClass::Exposed);
    // Inside the crate, its own name can only be a module: a child, or an
    // imported one.
    let std_twin = "mod factory_receiver {\n    pub use std::time::Duration;\n}\n";
    for uses in [
        format!("{std_twin}use factory_receiver::Duration;\n"),
        format!(
            "mod outer {{\n    pub {std_twin}}}\nuse self::outer::factory_receiver;\nuse factory_receiver::Duration;\n"
        ),
    ] {
        let repo = TempRepo::create_named(
            "src/lib.rs",
            &as_duration,
            "pub mod h;\n",
            &[("src/h.rs", &module(&uses)), ("tests/answer.rs", TEST)],
        )?;
        assert_ne!(repo.class()?, ExposureClass::Exposed, "{uses}");
    }
    Ok(())
}

/// The library declares a type whose name the standard library also has, and
/// the helper's file names the standard one.
#[test]
fn a_helper_that_returns_a_namesake_of_the_type_is_not_credited() -> Result<(), String> {
    let as_duration = |text: &str| {
        text.replace("Version", "Duration")
            .replace("is_prerelease", "is_zero")
    };
    let as_string = |text: &str| {
        text.replace("Version", "String")
            .replace("is_prerelease", "is_ascii")
            .replace("pre: String", "pre: std::string::String")
            .replace("<String, String>", "<String, std::string::String>")
    };
    let run = |rename: &dyn Fn(&str) -> String,
               library: &str,
               util: &str,
               asserted: &str|
     -> Result<ExposureClass, String> {
        let test = format!(
            "mod util;\n\nuse util::built;\n\n#[test]\nfn reads_the_answer() {{\n    let _ = factory_receiver::version_of(\"\").{asserted};\n    assert_eq!(built().{asserted}, true);\n}}\n"
        );
        TempRepo::create_named(
            "src/lib.rs",
            rename,
            library,
            &[("tests/util/mod.rs", util), ("tests/answer.rs", &test)],
        )?
        .class()
    };
    // The control: the helper names the library's own type, whose namesake
    // changes nothing.
    assert_eq!(
        run(
            &as_duration,
            "",
            "use factory_receiver::{version_of, Duration};\n\npub fn built() -> Duration {\n    version_of(\"\")\n}\n",
            "is_zero()",
        )?,
        ExposureClass::Exposed
    );
    for (library, util) in [
        ("", "use std::time::*;\n"),
        (
            "\npub mod compat {\n    pub use std::time::Duration;\n}\n",
            "use factory_receiver::compat::Duration;\n",
        ),
        (
            "\npub mod compat {\n    pub use std::time::Duration;\n}\n",
            "use factory_receiver::compat::*;\n",
        ),
    ] {
        let util = format!("{util}\npub fn built() -> Duration {{\n    Duration::ZERO\n}}\n");
        assert_ne!(
            run(&as_duration, library, &util, "is_zero()")?,
            ExposureClass::Exposed,
            "{library}{util}"
        );
    }
    assert_ne!(
        run(
            &as_string,
            "",
            "pub fn built() -> String {\n    String::new()\n}\n",
            "is_ascii()",
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
