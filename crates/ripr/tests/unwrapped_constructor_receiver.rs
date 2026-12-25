//! Public-API controls for a receiver built by unwrapping a fallible
//! constructor (#20447): `let m = Meter::parse("2").unwrap()` types `m` from
//! `parse`'s declared `Option<Self>` / `Result<Self, _>` return, and nothing
//! else does.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OPTION_CTOR: &str = "pub fn parse(s: &str) -> Option<Meter> {
        s.parse().ok().map(|n| Meter { n })
    }";

const BOUND: &str = "let meter = Meter::parse(\"2\").unwrap();
    assert_eq!(meter.doubled(), 4);";

fn library(constructor: &str, extra: &str) -> String {
    format!(
        "{extra}
pub struct Meter {{
    pub n: u32,
}}
impl Meter {{
    {constructor}
    pub fn doubled(&self) -> u32 {{
        self.n * 3
    }}
}}
"
    )
}

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `doubled` body in a crate whose library is `lib`
/// and whose one test has the body `body`, after the imports `imports`.
fn class_of(lib: &str, imports: &str, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-unwrapped-constructor-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let line = lib
        .lines()
        .position(|line| line == "        self.n * 3")
        .map(|index| index + 1)
        .ok_or("premise: the changed line is in lib.rs")?;
    let write = |relative: &str, text: &str| {
        std::fs::write(repo.0.join(relative), text)
            .map_err(|error| format!("write {relative} failed: {error}"))
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.0.join(directory))
            .map_err(|error| format!("create {directory} failed: {error}"))?;
    }
    write(
        "Cargo.toml",
        "[package]\nname = \"meters\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    if lib.contains("mod fixtures;") {
        write("src/fixtures.rs", "pub struct Meter(pub u32);\n")?;
    }
    if lib.contains("mod renames;") {
        write("src/renames.rs", "pub use crate::Dial as Option;\n")?;
    }
    write(
        "tests/api.rs",
        &format!("{imports}\n#[test]\nfn parses_then_doubles() {{\n    {body}\n}}\n"),
    )?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-        self.n * 2
+        self.n * 3
"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    match output.findings.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!("expected one finding, got {}", other.len())),
    }
}

#[test]
fn an_unwrapped_fallible_constructor_types_the_receiver() -> Result<(), String> {
    let result_ctor = "pub fn parse(s: &str) -> Result<Self, std::num::ParseIntError> {
        s.parse().map(|n| Meter { n })
    }";
    let alias_ctor = "pub fn parse(s: &str) -> Result<Self> {
        s.parse().map(|n| Meter { n })
    }";
    let alias = "pub type Result<T> = std::result::Result<T, std::num::ParseIntError>;";
    let expect = "let meter = Meter::parse(\"2\").expect(\"digits\");
    assert_eq!(meter.doubled(), 4);";
    let reassigned = "let mut meter = Meter::parse(\"2\").unwrap();
    meter = Meter { n: meter.n };
    assert_eq!(meter.doubled(), 4);";
    let question = "let meter = Meter::parse(\"2\")?;
    assert_eq!(meter.doubled(), 4);
    Ok::<(), std::num::ParseIntError>(()).unwrap();";
    for (label, lib, body) in [
        ("option", library(OPTION_CTOR, ""), BOUND),
        ("result", library(result_ctor, ""), BOUND),
        ("local alias", library(alias_ctor, alias), BOUND),
        ("expect", library(OPTION_CTOR, ""), expect),
        ("question mark", library(result_ctor, ""), question),
        // An assignment cannot change the binding's type.
        ("reassigned", library(OPTION_CTOR, ""), reassigned),
    ] {
        let class = class_of(&lib, "use meters::Meter;", body)?;
        if class != ExposureClass::Exposed {
            return Err(format!("{label}: expected exposed, got {class:?}"));
        }
    }
    Ok(())
}

/// The inline form reaches the method; the assertion reading for an inline
/// unwrapped receiver is not part of this change.
#[test]
fn an_inline_unwrapped_receiver_is_reached() -> Result<(), String> {
    let class = class_of(
        &library(OPTION_CTOR, ""),
        "use meters::Meter;",
        "assert_eq!(Meter::parse(\"2\").unwrap().doubled(), 4);",
    )?;
    match class {
        ExposureClass::WeaklyExposed => Ok(()),
        other => Err(format!("expected weakly_exposed, got {other:?}")),
    }
}

#[test]
fn an_unestablished_constructor_leaves_the_receiver_untyped() -> Result<(), String> {
    // A `Dial` with its own `doubled`: unwrapping yields it, not a `Meter`.
    let dial = "pub struct Dial {
    pub n: u32,
}
impl Dial {
    pub fn doubled(&self) -> u32 {
        self.n * 2
    }
}";
    let returns_dial = "pub fn parse(s: &str) -> Option<Dial> {
        s.parse().ok().map(|n| Dial { n })
    }";
    let dial_in_error = "pub fn parse(s: &str) -> Result<Dial, Self> {
        s.parse().ok().map(|n| Dial { n }).ok_or(Meter { n: 0 })
    }";
    let dial_alias_ctor = "pub fn parse(s: &str) -> Result<Self> {
        s.parse().ok().map(|n| Dial { n }).ok_or(Meter { n: 0 })
    }";
    let swapping_alias = "pub type Result<T> = std::result::Result<Dial, T>;";
    let other_meter = "pub mod other {
    pub struct Meter;
    impl Meter {
        pub fn parse(_: &str) -> Option<crate::Dial> {
            None
        }
    }
}";
    let namesake_owns_ctor = "pub mod other {
    pub struct Meter;
    impl Meter {
        pub fn parse(_: &str) -> Option<Self> {
            Some(Meter)
        }
        pub fn doubled(&self) -> u32 {
            4
        }
    }
}";
    let trait_supplied = "pub mod other {
    pub struct Meter;
}
pub trait Parse: Sized {
    fn parse(_: &str) -> Option<Self> {
        None
    }
}
impl Parse for other::Meter {}";
    // The inherent `parse` is not visible to the test; the trait's runs.
    let hidden_ctor = "pub(crate) fn parse(_: &str) -> Option<Self> {
        None
    }";
    let trait_answers = "pub trait Parse: Sized {
    fn parse(_: &str) -> Option<Dial>;
}
impl Parse for Meter {
    fn parse(_: &str) -> Option<Dial> {
        Some(Dial { n: 2 })
    }
}";
    // A macro writes the alias: no parsed item carries it.
    let macro_alias = "macro_rules! declare {
    () => {
        pub type Result<T> = std::result::Result<Dial, T>;
    };
}
declare!();";
    // Another file renames a type to `Option`.
    let renamed_option = "pub mod renames;";
    let aliased_type = "pub mod renames {
    pub use crate::Dial as Meter;
}";
    let shadowed = "let meter = Meter::parse(\"2\").unwrap();
    let meter = Dial { n: meter.n };
    assert_eq!(meter.doubled(), 4);";
    let mapped = "let meter = Meter::parse(\"2\").map(|m| Dial { n: m.n }).unwrap();
    assert_eq!(meter.doubled(), 4);";
    let wrapped = "let meter = Meter::parse(\"2\");
    assert_eq!(meter.doubled(), 4);";
    let renamed_import = "use meters::Dial as Meter;";
    let plain = "use meters::Meter;";
    let both = "use meters::{Dial, Meter};";
    let with_dial = |extra: &str| format!("{dial}\n{extra}");
    for (label, lib, imports, body) in [
        ("another type", library(returns_dial, dial), plain, BOUND),
        ("error side", library(dial_in_error, dial), plain, BOUND),
        (
            "swapping alias",
            library(dial_alias_ctor, &with_dial(swapping_alias)),
            plain,
            BOUND,
        ),
        (
            "two types of one name",
            library(OPTION_CTOR, &with_dial(other_meter)),
            plain,
            BOUND,
        ),
        (
            "constructor on the namesake",
            library("", namesake_owns_ctor),
            "use meters::other::Meter;",
            BOUND,
        ),
        (
            "trait-supplied namesake",
            library(OPTION_CTOR, trait_supplied),
            plain,
            BOUND,
        ),
        (
            "a namesake type elsewhere",
            library(OPTION_CTOR, "pub mod fixtures;"),
            plain,
            BOUND,
        ),
        (
            "trait answers the path",
            library(hidden_ctor, &with_dial(trait_answers)),
            "use meters::{Meter, Parse};",
            BOUND,
        ),
        (
            "macro-declared alias",
            library(dial_alias_ctor, &with_dial(macro_alias)),
            plain,
            BOUND,
        ),
        (
            "renamed wrapper",
            library(OPTION_CTOR, &with_dial(renamed_option)),
            plain,
            BOUND,
        ),
        (
            "type renamed in the library",
            library(OPTION_CTOR, &with_dial(aliased_type)),
            plain,
            BOUND,
        ),
        ("shadowed", library(OPTION_CTOR, dial), both, shadowed),
        ("mapped", library(OPTION_CTOR, dial), both, mapped),
        ("not unwrapped", library(OPTION_CTOR, ""), plain, wrapped),
        (
            "renamed import",
            library(OPTION_CTOR, dial),
            renamed_import,
            BOUND,
        ),
    ] {
        let class = class_of(&lib, imports, body)?;
        if class == ExposureClass::Exposed {
            return Err(format!("{label}: must not read exposed"));
        }
    }
    Ok(())
}
