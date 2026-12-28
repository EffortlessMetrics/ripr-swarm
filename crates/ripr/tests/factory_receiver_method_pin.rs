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
    // The call that relates the test to the method, and asserts nothing.
    let mention = "let _ = factory_receiver::version_of(\"\").is_prerelease();";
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

/// The helper's file spells a module path that leads to the standard type,
/// beside a module of the same name that holds the workspace's.
#[test]
fn a_module_path_that_may_lead_elsewhere_is_not_credited() -> Result<(), String> {
    const STD: &str = "pub use std::time::Duration;\n";
    let as_duration = |text: &str| {
        text.replace("Version", "Duration")
            .replace("is_prerelease", "is_zero")
    };
    let class = |declared: &str, built: &str, files: &[(&str, &str)]| {
        let module = declared
            .trim_start_matches("src/")
            .trim_end_matches(".rs")
            .replace('/', "::");
        let test = format!(
            "use factory_receiver::{built};\n\n#[test]\nfn reads_the_answer() {{\n    let _ = factory_receiver::{module}::version_of(\"\").is_zero();\n    assert_eq!(built().is_zero(), true);\n}}\n"
        );
        let mut files = files.to_vec();
        files.push(("tests/answer.rs", &test));
        TempRepo::create_named(declared, &as_duration, "", &files)?.class()
    };
    let helper = |uses: &str| {
        format!("{uses}\npub fn built() -> Duration {{\n    Duration::from_secs(0)\n}}\n")
    };
    let direct = helper("use crate::clock::Duration;");
    let nested = helper("use crate::compat::clock::Duration;");
    let child = helper("pub mod clock;\nuse clock::Duration;");
    let value = helper("use crate::a::Duration;\nuse std::time::*;");
    let edition_2015 = "[package]\nname = \"factory_receiver\"\nversion = \"0.0.0\"\nedition = \"2015\"\n\n[workspace]\n";
    // The controls: the same layouts with nothing in the way.
    for (declared, built, files) in [
        (
            "src/clock.rs",
            "h::built",
            vec![
                ("src/lib.rs", "pub mod clock;\npub mod h;\n"),
                ("src/h.rs", &*direct),
            ],
        ),
        // From edition 2018 the module beside the import is meant.
        (
            "src/h/clock.rs",
            "h::built",
            vec![
                ("src/lib.rs", "pub mod h;\npub use h::clock;\n"),
                ("src/h.rs", &child),
            ],
        ),
        (
            "src/clock.rs",
            "facade::h::built",
            vec![
                (
                    "src/lib.rs",
                    "pub mod clock;\npub mod h;\npub mod facade {\n    pub use crate::h;\n}\n",
                ),
                ("src/h.rs", &direct),
            ],
        ),
    ] {
        assert_eq!(
            class(declared, built, &files)?,
            ExposureClass::Exposed,
            "{files:?}"
        );
    }
    let mut credited = Vec::new();
    for (case, declared, built, files) in [
        (
            "an import the library has only for its own tests",
            "src/clock.rs",
            "built",
            vec![
                (
                    "src/lib.rs",
                    "pub mod clock;\npub mod h;\npub mod other {\n    pub fn spare() -> std::time::Duration {\n        std::time::Duration::ZERO\n    }\n    pub use self::spare as built;\n}\n#[cfg(test)]\npub use h::built;\npub use other::*;\n",
                ),
                ("src/h.rs", &*direct),
            ],
        ),
        (
            "an attribute macro on the import",
            "src/clock.rs",
            "h::built",
            vec![
                ("src/lib.rs", "pub mod clock;\npub mod h;\n"),
                (
                    "src/h.rs",
                    "#[shim::swap]\nuse crate::clock::Duration;\npub fn built() -> Duration {\n    Duration::from_secs(0)\n}\n",
                ),
            ],
        ),
        (
            "a crate named like a module",
            "src/clock.rs",
            "h::built",
            vec![
                (
                    "src/lib.rs",
                    "pub mod clock;\npub mod h;\npub mod facade;\npub mod alt {\n    pub mod inner {\n        pub use crate::clock::Duration;\n    }\n}\n",
                ),
                ("src/facade.rs", "use crate::alt;\npub use ::alt::inner;\n"),
                (
                    "src/h.rs",
                    "use crate::facade::inner::Duration;\npub fn built() -> Duration {\n    Duration::from_secs(0)\n}\n",
                ),
            ],
        ),
        (
            "edition 2015 starts at the root, where a crate has the name",
            "src/h/clock.rs",
            "h::built",
            vec![
                ("Cargo.toml", edition_2015),
                ("src/lib.rs", "pub mod h;\nextern crate rival as clock;\n"),
                ("src/h.rs", &child),
            ],
        ),
        (
            "the root and an inline module both mount the name",
            "src/clock.rs",
            "h::built",
            vec![
                (
                    "src/lib.rs",
                    "pub mod clock;\npub mod compat {\n    pub mod clock;\n}\npub mod h;\n",
                ),
                ("src/compat/clock.rs", STD),
                ("src/h.rs", &*nested),
            ],
        ),
        (
            "a function body mounts the file",
            "src/clock.rs",
            "h::built",
            vec![
                (
                    "src/lib.rs",
                    "pub use std::time as clock;\npub fn f() {\n    #[path = \"clock.rs\"]\n    mod clock;\n}\npub mod h;\n",
                ),
                ("src/h.rs", &direct),
            ],
        ),
        (
            "a 2015 path starts at the root, whose import has the name",
            "src/h/clock.rs",
            "h::built",
            vec![
                ("Cargo.toml", edition_2015),
                ("src/lib.rs", "pub use std::time as clock;\npub mod h;\n"),
                ("src/h.rs", &child),
            ],
        ),
        (
            "the module hands on a constant of the name",
            "src/clock.rs",
            "h::built",
            vec![
                ("src/lib.rs", "pub mod clock;\npub mod a;\npub mod h;\n"),
                (
                    "src/a.rs",
                    "use crate::clock::*;\npub const Duration: u64 = 0;\n",
                ),
                ("src/h.rs", &value),
            ],
        ),
        (
            "a `cfg` picks the module by an alias",
            "src/clock.rs",
            "facade::h::built",
            vec![
                (
                    "src/lib.rs",
                    "pub mod clock;\npub mod h;\npub mod rival;\npub mod facade {\n    #[cfg(any())]\n    pub use crate::h;\n    #[cfg(all())]\n    pub use crate::rival as h;\n}\n",
                ),
                ("src/h.rs", &direct),
                (
                    "src/rival.rs",
                    "pub fn other() -> std::time::Duration {\n    std::time::Duration::from_secs(0)\n}\npub use self::other as built;\n",
                ),
            ],
        ),
        (
            "a `cfg` picks the module by a glob",
            "src/clock.rs",
            "facade::h::built",
            vec![
                (
                    "src/lib.rs",
                    "pub mod clock;\npub mod h;\npub mod rival {\n    pub mod h {\n        pub fn other() -> std::time::Duration {\n            std::time::Duration::from_secs(0)\n        }\n        pub use self::other as built;\n    }\n}\npub mod facade {\n    #[cfg(any())]\n    pub use crate::h;\n    #[cfg(all())]\n    pub use crate::rival::*;\n}\n",
                ),
                ("src/h.rs", &direct),
            ],
        ),
    ] {
        if class(declared, built, &files)? == ExposureClass::Exposed {
            credited.push(case);
        }
    }
    // An import in the test's body takes the helper's name.
    let with_constructor = |text: &str| {
        as_duration(text).replace(
            "impl Duration {\n",
            "impl Duration {\n    pub fn new() -> Duration {\n        version_of(\"\")\n    }\n",
        )
    };
    let util = helper("use factory_receiver::Duration;");
    for import in [
        "",
        "use rival::other as r#built;",
        "use{rival::other as built};",
    ] {
        let test = format!(
            "mod util;\nuse util::built;\n\nmod rival {{\n    pub fn other() -> std::time::Duration {{\n        std::time::Duration::from_secs(0)\n    }}\n}}\n\n#[test]\nfn reads_the_answer() {{\n    let _ = factory_receiver::Duration::new().is_zero();\n    {import}\n    assert_eq!(built().is_zero(), true);\n}}\n"
        );
        let repo = TempRepo::create_named(
            "src/lib.rs",
            &with_constructor,
            "",
            &[("tests/util/mod.rs", &util), ("tests/answer.rs", &test)],
        )?;
        let exposed = repo.class()? == ExposureClass::Exposed;
        if import.is_empty() {
            assert!(exposed, "the control: no import in the body");
        } else if exposed {
            credited.push(import);
        }
    }
    // Another crate of the workspace reads its own root's module, not the
    // library of that name.
    for root in [
        "mod factory_receiver {\n    pub use std::time::Duration;\n}\npub mod h;\n",
        "pub use std::time as factory_receiver;\npub mod h;\n",
    ] {
        let repo = TempRepo::create_named(
            "src/lib.rs",
            &as_duration,
            "",
            &[
                (
                    "Cargo.toml",
                    "[package]\nname = \"factory_receiver\"\nversion = \"0.0.0\"\nedition = \"2015\"\n\n[workspace]\nmembers = [\"b\"]\n",
                ),
                (
                    "b/Cargo.toml",
                    "[package]\nname = \"b\"\nversion = \"0.0.0\"\nedition = \"2015\"\n\n[dependencies]\nfactory_receiver = { path = \"..\" }\n",
                ),
                ("b/src/lib.rs", root),
                ("b/src/h.rs", &helper("use factory_receiver::Duration;")),
                (
                    "b/tests/answer.rs",
                    "extern crate b;\nextern crate factory_receiver;\nuse b::h::built;\n\n#[test]\nfn reads_the_answer() {\n    let _ = factory_receiver::version_of(\"\").is_zero();\n    assert_eq!(built().is_zero(), true);\n}\n",
                ),
            ],
        )?;
        if repo.class()? == ExposureClass::Exposed {
            credited.push(root);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}

/// The helper stands in an inline module of the test's own file, and the
/// test's body or a `cfg` puts another function under its name.
#[test]
fn a_same_file_helper_another_item_may_replace_is_not_credited() -> Result<(), String> {
    let as_duration = |text: &str| {
        text.replace("Version", "Duration")
            .replace("is_prerelease", "is_zero")
            .replace(
                "impl Duration {\n",
                "impl Duration {\n    pub fn new() -> Duration {\n        version_of(\"\")\n    }\n",
            )
    };
    const RIVAL_BUILDER: &str = "pub fn other() -> std::time::Duration {\n    std::time::Duration::from_secs(0)\n}\npub use self::other as built;\n";
    let class = |gate: &str, name: &str, items: &str, body: &str| {
        let (outer, inner) = if gate.starts_with("#!") {
            ("", gate)
        } else {
            (gate, "")
        };
        let library = format!(
            "{outer}\nmod fast {{\n    {inner}\n    use super::Duration;\n    pub fn {name}() -> Duration {{\n        Duration::new()\n    }}\n}}\n{items}\n#[cfg(test)]\nmod tests {{\n    use super::Duration;\n    use super::fast::{name};\n\n    #[test]\n    fn reads_the_answer() {{\n        let _ = Duration::new().is_zero();\n        {body}\n        assert_eq!({name}().is_zero(), true);\n    }}\n}}\n"
        );
        TempRepo::create_named("src/lib.rs", &as_duration, &library, &[])?.class()
    };
    let plain = format!("mod slow {{\n{RIVAL_BUILDER}}}\n");
    let swapped = format!(
        "#[cfg(not(feature = \"fast\"))]\nmod slow {{\n{RIVAL_BUILDER}}}\n#[cfg(not(feature = \"fast\"))]\nuse slow as fast;\n"
    );
    // The controls: a plain module, and one the tests share.
    for gate in ["", "#[cfg(test)]"] {
        assert_eq!(
            class(gate, "built", &plain, "")?,
            ExposureClass::Exposed,
            "{gate}"
        );
    }
    // A glob of a `pub(super)` helper, and an import only tests compile.
    for (above, tests) in [
        (
            "",
            "    use super::Duration;\n    mod helpers {\n        use super::super::Duration;\n        pub(super) fn built() -> Duration {\n            Duration::new()\n        }\n    }\n    use helpers::*;\n",
        ),
        (
            "mod helpers {\n    use super::Duration;\n    pub fn built() -> Duration {\n        Duration::new()\n    }\n}\n#[cfg(test)]\nuse helpers::built;\n",
            "    use super::*;\n",
        ),
        // Attributes that no macro can stand for.
        (
            "#[cfg_attr(coverage_nightly, coverage(off))]\n#[rustfmt::skip]\nmod helpers {\n    use super::Duration;\n    pub fn built() -> Duration {\n        Duration::new()\n    }\n}\n#[cfg_attr(unix, doc(hidden))]\nuse helpers::built;\n",
            "    use super::*;\n",
        ),
    ] {
        let library = format!(
            "{above}\n#[cfg(test)]\nmod tests {{\n{tests}\n    #[test]\n    fn reads_the_answer() {{\n        let _ = Duration::new().is_zero();\n        assert_eq!(built().is_zero(), true);\n    }}\n}}\n"
        );
        assert_eq!(
            TempRepo::create_named("src/lib.rs", &as_duration, &library, &[])?.class()?,
            ExposureClass::Exposed,
            "{library}"
        );
    }
    let mut credited = Vec::new();
    for (gate, name, items, body) in [
        ("#[cfg(feature = \"fast\")]", "built", &swapped, ""),
        ("#![cfg(feature = \"fast\")]", "built", &swapped, ""),
        (
            "",
            "built",
            &plain,
            "let built;\n        built = super::slow::other;",
        ),
        (
            "",
            "built",
            &plain,
            "let built: fn() -> _;\n        built = super::slow::other;",
        ),
        // One name to the compiler, two spellings in the file.
        (
            "",
            "gr\u{fc}n",
            &plain,
            "let gru\u{308}n = super::slow::other;",
        ),
    ] {
        if class(gate, name, items, body)? == ExposureClass::Exposed {
            credited.push(format!("{gate}{name}: {body}"));
        }
    }
    // A `cfg` inside the function's own body leaves the name to the glob.
    let library = "mod other {\n    pub fn spare() -> std::time::Duration {\n        std::time::Duration::ZERO\n    }\n    pub use self::spare as built;\n}\npub mod fast {\n    use super::Duration;\n    pub use super::other::*;\n    pub fn built() -> Duration {\n        #![cfg(feature = \"fast\")]\n        Duration::new()\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    use super::fast::built;\n\n    #[test]\n    fn reads_the_answer() {\n        let _ = Duration::new().is_zero();\n        assert_eq!(built().is_zero(), true);\n    }\n}\n";
    if TempRepo::create_named("src/lib.rs", &as_duration, library, &[])?.class()?
        == ExposureClass::Exposed
    {
        credited.push("a cfg inside the body".to_string());
    }
    assert_eq!(credited, Vec::<String>::new());
    Ok(())
}

/// The unasserted call every row below shares: it relates the test to the
/// method, so a refusal is about the asserted receiver.
const RELATE: &str = "let _ = ::factory_receiver::version_of(\"a\").is_prerelease();\n    ";

#[test]
fn a_constructor_unwrapped_in_the_assertion_pins_the_method() -> Result<(), String> {
    let import = "use factory_receiver::Version;\n";
    let util = "mod util;\nuse crate::util::*;\n";
    for (items, body) in [
        (
            import,
            "assert_eq!(Version::parse(\"1.0.0-a\").unwrap().is_prerelease(), true);",
        ),
        (
            import,
            "assert_eq!(Version::parse(\"1.0.0\").expect(\"a (plain) version\").is_prerelease(), false);",
        ),
        (
            "",
            "assert_eq!(factory_receiver::Version::parse(\"1.0.0-a\").unwrap().is_prerelease(), true);",
        ),
        (
            "",
            "let v = factory_receiver::Version::parse(\"1.0.0-a\").unwrap();\n    assert_eq!(v.is_prerelease(), true);",
        ),
        // As rustfmt writes a chain that is too long for one line.
        (
            "",
            "assert_eq!(\n        factory_receiver::Version::parse(\"1.0.0-a\")\n            .unwrap()\n            .is_prerelease(),\n        true\n    );",
        ),
        (
            "extern crate factory_receiver;\n",
            "assert_eq!(factory_receiver::Version::parse(\"1.0.0-a\").unwrap().is_prerelease(), true);",
        ),
        (
            "use factory_receiver::{self, version_of};\n",
            "let _ = version_of(\"\");\n    assert_eq!(factory_receiver::Version::parse(\"1.0.0-a\").unwrap().is_prerelease(), true);",
        ),
        // Attributes and derives that write no item with a name.
        (
            "#[derive(Debug, Clone)]\n#[doc(hidden)]\nstruct Row;\n\n#[test]\n#[ignore]\nfn later() {}\n",
            "#[rustfmt::skip]\n    let v = factory_receiver::Version::parse(\"1.0.0-a\").unwrap();\n    assert_eq!(v.is_prerelease(), true);",
        ),
        // A glob of a module that holds no `factory_receiver`, in a file two
        // tests share, as semver's `tests/util/mod.rs`.
        (
            util,
            "assert_eq!(factory_receiver::Version::parse(\"1.0.0-a\").unwrap().is_prerelease(), true);",
        ),
        (
            util,
            "#[derive(Debug)]\n    struct Row;\n    use std::fmt::Debug;\n    let v = factory_receiver::Version::parse(\"1.0.0-a\").unwrap();\n    assert_eq!(v.is_prerelease(), true);",
        ),
    ] {
        let class = class_beside_util(items, body, "pub fn noise() -> u32 {\n    1\n}\n")?;
        assert_eq!(class, ExposureClass::Exposed, "{items}{body}");
    }
    Ok(())
}

/// [`class_of`] with `util` in `tests/util/mod.rs`, which a second test file
/// mounts too.
fn class_beside_util(items: &str, body: &str, util: &str) -> Result<ExposureClass, String> {
    let file = format!("{items}\n#[test]\nfn reads_the_answer() {{\n    {body}\n}}\n");
    TempRepo::create(
        "",
        &[
            ("tests/answer.rs", &file),
            ("tests/other.rs", "mod util;\n\n#[test]\nfn other() {}\n"),
            ("tests/util/mod.rs", util),
        ],
    )?
    .class()
}

/// The library's type and its two functions are named as the standard
/// `Duration`'s, so a module named as the library can answer every call.
#[test]
fn a_crate_name_another_item_may_supply_is_not_credited() -> Result<(), String> {
    let as_duration = |text: &str| {
        text.replace("Version", "Duration")
            .replace("is_prerelease", "is_zero")
            .replace("parse(text: &str)", "try_from_secs_f64(secs: f64)")
            .replace("match text.", "match secs.to_string().")
            .replace("if text.is_empty()", "if secs.is_nan()")
    };
    let as_library = "pub mod factory_receiver {\n    pub use std::time::Duration;\n}\n";
    let rival = "pub mod rival {\n    pub use std::time::Duration;\n}\n";
    // Beside the test file, which must not spell the standard type itself: an
    // earlier rule refuses that.
    let in_deep = format!("{rival}pub mod deep {{\n{as_library}}}\n");
    let mounted = "mod rv;\n";
    let run_with = |items: &str, before: &str, util: &str, asserted: &str| {
        let file = format!(
            "{items}\n#[test]\nfn reads_the_answer() {{\n    let _ = ::factory_receiver::version_of(\"\").is_zero();\n    {before}{asserted}\n}}\n"
        );
        TempRepo::create_named(
            "src/lib.rs",
            &as_duration,
            "\nimpl Duration {\n    pub fn std_of(secs: f64) -> Result<std::time::Duration, String> {\n        std::time::Duration::try_from_secs_f64(secs).map_err(|error| error.to_string())\n    }\n}\n",
            &[
                ("tests/answer.rs", &file),
                ("tests/other.rs", "mod util;\n\n#[test]\nfn other() {}\n"),
                ("tests/util/mod.rs", util),
                ("tests/rv.rs", &in_deep),
                ("tests/factory_receiver.rs", "pub use std::time::Duration;\n"),
                ("tests/alt/mod.rs", as_library),
                ("tests/last.rs", "#[path = \"alt/mod.rs\"]\nmod util;\n"),
            ],
        )?
        .class()
    };
    let inline =
        "assert_eq!(factory_receiver::Duration::try_from_secs_f64(0.0).unwrap().is_zero(), true);";
    let run = |items: &str, before: &str, util: &str| run_with(items, before, util, inline);
    let glob = "mod util;\nuse util::*;\n";
    // The control: the glob's module holds no such name.
    assert_eq!(run(glob, "", rival)?, ExposureClass::Exposed);
    let alias = format!("{rival}pub use self::rival as factory_receiver;\n");
    let nested = format!("pub mod deep {{\n{as_library}}}\npub use self::deep::*;\n");
    let emitted = "macro_rules! mount {\n    ($name:ident) => {\n        pub mod $name {\n            pub use std::time::Duration;\n        }\n    };\n}\nmount!(factory_receiver);\n";
    let moved = "#[path = \"alt/mod.rs\"]\nmod util;\nuse util::*;\n";
    for (row, items, before, util) in [
        ("glob of a module", glob, "", as_library),
        ("glob of an alias", glob, "", alias.as_str()),
        ("glob of a glob", glob, "", nested.as_str()),
        ("glob of a macro", glob, "", emitted),
        ("glob of a moved module", moved, "", ""),
        ("own module", "mod factory_receiver;\n", "", ""),
        (
            "own alias",
            "mod rv;\nuse rv::rival as factory_receiver;\n",
            "",
            "",
        ),
        (
            "attribute macro",
            "#[elsewhere::write]\nfn other() {}\n",
            "",
            "",
        ),
        (
            "derive macro",
            "#[derive(elsewhere::Write)]\nstruct Row;\n",
            "",
            "",
        ),
        (
            "derive macro named as a standard one",
            "use elsewhere::Debug;\n#[cfg_attr(test, derive(Debug))]\nstruct Row;\n",
            "",
            "",
        ),
        (
            "body derive macro",
            "",
            "#[derive(elsewhere::Write)]\n    struct Row;\n    ",
            "",
        ),
        (
            "body alias",
            mounted,
            "use rv::rival as factory_receiver;\n    ",
            "",
        ),
        ("body glob", mounted, "use rv::deep::*;\n    ", ""),
        (
            "body import of the module itself",
            mounted,
            "use rv::deep::factory_receiver::{self};\n    ",
            "",
        ),
        (
            "import of the module itself",
            "mod rv;\nuse rv::deep::factory_receiver::{self};\n",
            "",
            "",
        ),
        (
            "body macro that writes a module",
            "mod rv;\nmacro_rules! k {\n    () => {\n        mod factory_receiver {\n            pub use crate::rv::rival::*;\n        }\n    };\n}\n",
            "k!();\n    ",
            "",
        ),
        (
            "body macro",
            mounted,
            "macro_rules! k { () => { use rv::rival as factory_receiver; } }\n    k!();\n    ",
            "",
        ),
    ] {
        assert_ne!(run(items, before, util)?, ExposureClass::Exposed, "{row}");
    }
    // An associated function that builds the standard type.
    for before in [
        "assert_eq!(factory_receiver::Duration::std_of(0.0).unwrap().is_zero(), true);\n    ",
        "let d = factory_receiver::Duration::std_of(0.0).unwrap();\n    assert_eq!(d.is_zero(), true);\n    ",
    ] {
        assert_ne!(
            run_with("", before, "", "let _ = 0;")?,
            ExposureClass::Exposed,
            "{before}"
        );
    }
    // The same rebindings, for a receiver bound by `let`.
    let bound = "let d = factory_receiver::Duration::try_from_secs_f64(0.0).unwrap();\n    assert_eq!(d.is_zero(), true);";
    assert_eq!(run_with(glob, "", rival, bound)?, ExposureClass::Exposed);
    for (items, before) in [
        (mounted, "use rv::rival as factory_receiver;\n    "),
        (mounted, "use rv::deep::*;\n    "),
    ] {
        assert_ne!(
            run_with(items, before, "", bound)?,
            ExposureClass::Exposed,
            "{before}"
        );
    }
    Ok(())
}

/// `extern crate .. as name` at a crate's root names the crate in every module
/// of it, and the test may sit in another file than the root.
#[test]
fn a_crate_renamed_to_the_library_at_the_root_is_not_credited() -> Result<(), String> {
    let run = |root: &str, library: &str| {
        let kid = format!(
            "#[test]\nfn reads_the_answer() {{\n    {RELATE}assert_eq!(factory_receiver::Version::parse(\"1.0.0-a\").unwrap().is_prerelease(), true);\n}}\n"
        );
        TempRepo::create(
            library,
            &[
                ("tests/answer.rs", &format!("{root}\nmod kid;\n")),
                ("tests/kid/mod.rs", &kid),
            ],
        )?
        .class()
    };
    for (root, library) in [
        ("", ""),
        ("extern crate factory_receiver as lib;", ""),
        ("", "extern crate self as factory_receiver;\n"),
    ] {
        assert_eq!(
            run(root, library)?,
            ExposureClass::Exposed,
            "{root}{library}"
        );
    }
    for root in [
        "extern crate self as factory_receiver;",
        "extern crate self as r#factory_receiver;",
        "#[cfg(unix)]\nextern crate core as factory_receiver;",
        "extern crate core as factory_receiver;",
        "extern crate core;\nextern crate self as factory_receiver;",
        "macro_rules! k {\n    () => {\n        extern crate self as factory_receiver;\n    };\n}\nk!();",
        "macro_rules! k {\n    ($name:ident) => {\n        extern crate self as $name;\n    };\n}\nk!(factory_receiver);",
    ] {
        assert_ne!(run(root, "")?, ExposureClass::Exposed, "{root}");
    }
    // The library's root has the type from a glob, which an item that a
    // dependency's macro writes there would hide.
    let by_glob = |beside: &str, within: &str| {
        let test = &format!(
            "#[test]\nfn reads_the_answer() {{\n    {RELATE}assert_eq!(factory_receiver::Version::parse(\"1.0.0-a\").unwrap().is_prerelease(), true);\n}}\n"
        );
        TempRepo::create_named(
            "src/version.rs",
            &|text| text.to_string(),
            "",
            &[
                (
                    "src/lib.rs",
                    &format!("mod version;\nmod inner {{\n    pub use crate::version::*;\n{within}}}\npub use inner::*;\n{beside}"),
                ),
                ("tests/answer.rs", test),
            ],
        )?
        .class()
    };
    for kept in [
        "",
        "#[derive(Debug, Clone)]\npub struct Row;\n",
        "#[macro_export]\nmacro_rules! row {\n    () => {};\n}\n",
    ] {
        assert_eq!(by_glob(kept, "")?, ExposureClass::Exposed, "{kept}");
        assert_eq!(by_glob("", kept)?, ExposureClass::Exposed, "{kept}");
    }
    for written in [
        "elsewhere::items!();\n",
        "#[derive(elsewhere::Write)]\npub struct Row;\n",
    ] {
        assert_ne!(by_glob(written, "")?, ExposureClass::Exposed, "{written}");
        assert_ne!(by_glob("", written)?, ExposureClass::Exposed, "{written}");
    }
    // ripr leaves generated files out, so nothing says what the root holds.
    let generated = "// @generated\nextern crate self as factory_receiver;";
    assert_ne!(run(generated, "")?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_unwrapped_call_that_builds_another_type_is_not_credited() -> Result<(), String> {
    let import = "use factory_receiver::Version;\n";
    for (row, items, receiver) in [
        (
            "a trait's constructor",
            format!(
                "{import}{RIVAL}trait Build {{\n    fn build(text: &str) -> Result<Rival, String>;\n}}\nimpl Build for Version {{\n    fn build(_: &str) -> Result<Rival, String> {{\n        Ok(Rival)\n    }}\n}}\n"
            ),
            "Version::build(\"1.0.0-a\").unwrap()",
        ),
        (
            "a constructor the library does not have",
            String::new(),
            "factory_receiver::Version::build(\"1.0.0-a\").unwrap()",
        ),
        (
            "the owner's name in the argument",
            import.to_string(),
            "Version::parse(is_prerelease(\"1.0.0-a\")).unwrap()",
        ),
        (
            "a type of the test file",
            format!(
                "{}impl Version {{\n    fn parse(_: &str) -> Result<Self, String> {{\n        Ok(Version)\n    }}\n}}\n",
                RIVAL.replace("Rival", "Version")
            ),
            "Version::parse(\"1.0.0-a\").unwrap()",
        ),
    ] {
        let body = format!("{RELATE}assert_eq!({receiver}.is_prerelease(), true);");
        let class = class_of(&items, &body)?;
        assert_ne!(class, ExposureClass::Exposed, "{row}");
    }
    Ok(())
}

/// The library as a root file, the module `clock` with the type and its tests,
/// and the helper's own file, `src/test_util.rs`.
fn class_beside_test_util(
    root: &str,
    util: &str,
    uses: &str,
    body: &str,
    more: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    let as_duration = |text: &str| {
        text.replace("Version", "Duration")
            .replace("is_prerelease", "is_zero")
    };
    let tests = format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::{{Duration, version_of}};\n    {uses}\n\n    #[test]\n    fn reads_the_answer() {{\n        let _ = version_of(\"\").is_zero();\n        {body}\n    }}\n}}\n"
    );
    let mut files = vec![("src/lib.rs", root), ("src/test_util.rs", util)];
    files.extend_from_slice(more);
    TempRepo::create_named("src/clock.rs", &as_duration, &tests, &files)?.class()
}

const BUILT: &str = "use crate::clock::{Duration, version_of};\n\npub(crate) fn built() -> Duration {\n    version_of(\"\")\n}\n";
const ASSERTED: &str = "assert_eq!(built().is_zero(), true);";
const NAMED: &str = "use crate::test_util::built;";

/// `#[cfg(test)] mod test_util;`: the helper has a file of its own, which only
/// the crate's own tests compile.
#[test]
fn a_helper_in_a_file_only_tests_compile_types_its_receiver() -> Result<(), String> {
    let gated = "pub mod clock;\n#[cfg(test)]\nmod test_util;\n";
    let on_the_function = BUILT.replace("pub(crate)", "#[cfg(test)]\npub(crate)");
    let inner = format!("//! Builders.\n#![cfg(test)]\n#![allow(dead_code)]\n{BUILT}");
    let moved = "mod build;\npub(crate) use build::built;\n";
    let mut missed = Vec::new();
    for (root, util, uses, body, more) in [
        // The control: the annotated binding.
        (
            gated,
            BUILT,
            NAMED,
            "let it: Duration = built();\n        assert_eq!(it.is_zero(), true);",
            None,
        ),
        (gated, BUILT, NAMED, ASSERTED, None),
        (
            gated,
            BUILT,
            NAMED,
            "let it = built();\n        assert!(it.is_zero());",
            None,
        ),
        (gated, BUILT, "use crate::test_util::*;", ASSERTED, None),
        // Nothing here can write a second `built`.
        (
            gated,
            BUILT,
            "use crate::test_util::*;\n    #[derive(Debug, Clone)]\n    struct Made;\n    macro_rules! make {\n        ($name:ident) => {\n            struct $name;\n        };\n    }\n    make!(Other);\n    #[tokio::test]\n    async fn waits() {}",
            ASSERTED,
            None,
        ),
        (
            "pub mod clock;\npub mod test_util;\n",
            BUILT,
            NAMED,
            ASSERTED,
            None,
        ),
        // The gates of a crate root and a feature that adds the module.
        (
            "#![cfg_attr(not(test), no_std)]\npub mod clock;\n#[cfg(any(test, feature = \"kit\"))]\n#[allow(dead_code)]\npub mod test_util;\n",
            BUILT,
            NAMED,
            ASSERTED,
            None,
        ),
        (
            "pub mod clock;\nmod test_util;\n",
            &inner,
            NAMED,
            ASSERTED,
            None,
        ),
        (
            "pub mod clock;\nmod test_util;\n",
            &on_the_function,
            NAMED,
            ASSERTED,
            None,
        ),
        (
            gated,
            moved,
            NAMED,
            ASSERTED,
            Some(("src/test_util/build.rs", BUILT)),
        ),
    ] {
        let class = class_beside_test_util(
            root,
            util,
            uses,
            body,
            &more.into_iter().collect::<Vec<_>>(),
        )?;
        if class != ExposureClass::Exposed {
            missed.push(format!("{class:?}: {root}{util}{uses}{body}"));
        }
    }
    assert_eq!(missed, Vec::<String>::new());
    Ok(())
}

/// A build of the tests that leaves the helper's file out finds another
/// `built`, or another crate's tests do.
#[test]
fn a_helper_file_the_tests_may_leave_out_is_not_credited() -> Result<(), String> {
    // A module of the same name that a glob supplies once the file is gone.
    let beside = |gate: &str| {
        format!(
            "pub mod clock;\n{gate}\npub mod test_util;\npub mod other {{\n    pub mod test_util {{\n        pub static built: fn() -> std::time::Duration = || std::time::Duration::ZERO;\n    }}\n}}\npub use other::*;\n"
        )
    };
    let mut credited = Vec::new();
    for gate in [
        "#[cfg(feature = \"kit\")]",
        "#[cfg(all(test, feature = \"kit\"))]",
        "#[cfg(test)]\n#[cfg(feature = \"kit\")]",
        "#[cfg(test)]\n#[r#cfg(feature = \"kit\")]",
        "#[cfg(test)]\n#[cfg_attr(test, cfg(feature = \"kit\"))]",
        "#[cfg(not(test))]",
    ] {
        if class_beside_test_util(&beside(gate), BUILT, NAMED, ASSERTED, &[])?
            == ExposureClass::Exposed
        {
            credited.push(gate.to_string());
        }
    }
    for first in ["#![cfg(feature = \"kit\")]", "#! [cfg(feature = \"kit\")]"] {
        let util = format!("{first}\n{BUILT}");
        if class_beside_test_util(&beside("#[cfg(test)]"), &util, NAMED, ASSERTED, &[])?
            == ExposureClass::Exposed
        {
            credited.push(first.to_string());
        }
    }
    // The control of the rows above: nothing but `#[cfg(test)]`.
    assert_eq!(
        class_beside_test_util(&beside("#[cfg(test)]"), BUILT, NAMED, ASSERTED, &[])?,
        ExposureClass::Exposed
    );
    // The function's own gate leaves the name to a glob of its module.
    let root = "pub mod clock;\nmod far {\n    pub static built: fn() -> std::time::Duration = || std::time::Duration::ZERO;\n}\n#[cfg(test)]\nmod test_util;\n";
    let util = format!(
        "pub(crate) use crate::far::*;\n{}",
        BUILT.replace("pub(crate) fn", "#[cfg(feature = \"kit\")]\npub(crate) fn")
    );
    if class_beside_test_util(root, &util, NAMED, ASSERTED, &[])? == ExposureClass::Exposed {
        credited.push("a gate on the function".to_string());
    }
    // A macro that ripr cannot read may write a `static built`.
    for root in [
        "pub mod clock;\n#[cfg(test)]\nmod test_util;\n",
        "pub mod clock;\npub mod test_util;\n",
    ] {
        for (uses, before) in [
            (
                "use crate::test_util::*;\n    #[derive(maker::Emit)]\n    struct Made;",
                "",
            ),
            ("use crate::test_util::*;\n    maker::emit!();", ""),
            (
                NAMED,
                "#[derive(maker::Emit)]\n        struct Made;\n        ",
            ),
        ] {
            let body = format!("{before}{ASSERTED}");
            if class_beside_test_util(root, BUILT, uses, &body, &[])? == ExposureClass::Exposed {
                credited.push(format!("{root}{uses}{body}"));
            }
        }
    }
    let emitting = format!("#[derive(maker::Emit)]\n        struct Made;\n        {ASSERTED}");
    let beside_the_tests = "use super::*;\n    #[cfg(test)]\n    fn built() -> Duration {\n        version_of(\"\")\n    }";
    for (body, expected) in [(ASSERTED, true), (&*emitting, false)] {
        let class = class_beside_test_util("pub mod clock;\n", "", beside_the_tests, body, &[])?;
        if (class == ExposureClass::Exposed) != expected {
            credited.push(format!("{class:?}: {beside_the_tests}{body}"));
        }
    }
    // An integration test links the library without its test modules.
    let answer = "use factory_receiver::clock::version_of;\nuse factory_receiver::test_util::built;\n\n#[test]\nfn answers() {\n    let _ = version_of(\"\").is_zero();\n    assert_eq!(built().is_zero(), true);\n}\n";
    if class_beside_test_util(
        &beside("#[cfg(test)]"),
        BUILT,
        "",
        "",
        &[("tests/answer.rs", answer)],
    )? == ExposureClass::Exposed
    {
        credited.push("an integration test".to_string());
    }
    assert_eq!(credited, Vec::<String>::new());
    Ok(())
}
