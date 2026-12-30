//! A test that formats a value built by a test-side helper is an entry into
//! the type's `Display::fmt` (RIPR-SPEC-0297, #5334).
//!
//! The shape is the semver crate: `tests/util/mod.rs` holds `fn version(text)
//! -> Version`, a test says `let version = version("1.2.3"); format!("{}",
//! version)`, and `fmt` calls the changed private `digits`. The typing adds
//! reach below `fmt` only: a change below `fmt` never reads `exposed` through
//! it, and a change inside `fmt` itself is not related through it.
//!
//! Every refusal differs from an accepted form by one stated thing, and each
//! asserts the accepted form relates first, so it cannot pass for another
//! reason.

use ripr::domain::StageState;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD_LINE: &str = "    if val < 10 {\n";
const NEW_LINE: &str = "    if val <= 10 {\n";

const LIB: &str = "use core::fmt;

pub struct Version {
    pub major: u64,
}

impl Version {
    pub fn parse(text: &str) -> Result<Version, ()> {
        text.parse().map(|major| Version { major }).map_err(|_| ())
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let len = digits(self.major);
        write!(formatter, \"{}:{}\", len, self.major)
    }
}

fn digits(val: u64) -> usize {
    if val <= 10 {
        1
    } else {
        1 + digits(val / 10)
    }
}
";

const UTIL: &str = "#![warn(dead_code)]

use semver_mirror::Version;

#[track_caller]
pub(super) fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}
";

const HEADER: &str = "mod util;

use crate::util::*;

";

/// The semver shape: the binding shares the helper's name.
const BOUND: &str = "#[test]
fn test_format() {
    let version = version(\"123\");
    assert_eq!(\"3:123\", format!(\"{:>5}\", version));
}
";

const TEST_NAME: &str = "test_format";

const MANIFEST: &str =
    "[package]\nname = \"semver_mirror\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

struct TempRepo {
    root: PathBuf,
    changed_line: usize,
}

impl TempRepo {
    fn create(files: &[(String, String)]) -> Result<Self, String> {
        Self::create_changing(files, OLD_LINE, NEW_LINE)
    }

    /// A repo whose `src/lib.rs` holds `new_line` where the diff says it held
    /// `old_line`.
    fn create_changing(
        files: &[(String, String)],
        old_line: &str,
        new_line: &str,
    ) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-fmt-helper-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).map_err(|error| format!("create root failed: {error}"))?;
        let mut changed = None;
        for (relative, text) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} directory failed: {error}"))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {relative} failed: {error}"))?;
            if relative == "src/lib.rs" {
                changed = text
                    .lines()
                    .position(|line| line == new_line.trim_end_matches('\n'))
                    .map(|index| index + 1);
            }
        }
        let changed_line = changed.ok_or("premise: the changed line is in src/lib.rs")?;
        std::fs::write(
            root.join("diff.patch"),
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{changed_line},1 +{changed_line},1 @@
-{old_line}+{new_line}"
            ),
        )
        .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root, changed_line })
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
        let findings: Vec<Finding> = output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.location.line == self.changed_line)
            .collect();
        if findings.is_empty() {
            return Err("premise: the changed line yields a finding".to_string());
        }
        Ok(findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A crate file set: the accepted base with `edits` applied by content match.
#[derive(Clone)]
struct Files(Vec<(String, String)>);

impl Files {
    fn with_test(body: &str) -> Self {
        Self(vec![
            ("Cargo.toml".to_string(), MANIFEST.to_string()),
            ("src/lib.rs".to_string(), LIB.to_string()),
            ("tests/util/mod.rs".to_string(), UTIL.to_string()),
            (
                "tests/test_version.rs".to_string(),
                format!("{HEADER}{body}"),
            ),
        ])
    }

    fn bound() -> Self {
        Self::with_test(BOUND)
    }

    /// Replace `old` with `new` in `file`; the premise is that `old` is there.
    fn edit(mut self, file: &str, old: &str, new: &str) -> Result<Self, String> {
        let entry = self
            .0
            .iter_mut()
            .find(|(name, _)| name == file)
            .ok_or_else(|| format!("premise: {file} exists"))?;
        if !entry.1.contains(old) {
            return Err(format!("premise: {file} holds {old:?}"));
        }
        entry.1 = entry.1.replacen(old, new, 1);
        Ok(self)
    }

    fn util(self, old: &str, new: &str) -> Result<Self, String> {
        self.edit("tests/util/mod.rs", old, new)
    }

    fn test(self, old: &str, new: &str) -> Result<Self, String> {
        self.edit("tests/test_version.rs", old, new)
    }

    /// Whether `test_format` is related to the changed line under any
    /// relation; never `exposed` either way.
    fn relates(&self) -> Result<bool, String> {
        let findings = TempRepo::create(&self.0)?.findings()?;
        for finding in &findings {
            assert_ne!(
                finding.class,
                ExposureClass::Exposed,
                "a helper-built value never raises a class: {finding:?}"
            );
        }
        Ok(findings
            .iter()
            .flat_map(|finding| &finding.related_tests)
            .any(|test| test.name == TEST_NAME))
    }
}

/// `variant` is refused while `accepted` relates: the one difference decides.
fn assert_refused(accepted: Files, variant: Result<Files, String>) -> Result<(), String> {
    assert!(accepted.relates()?, "premise: the accepted form relates");
    assert!(
        !variant?.relates()?,
        "the refused variant must not relate the test"
    );
    Ok(())
}

fn util_refused(old: &str, new: &str) -> Result<(), String> {
    assert_refused(Files::bound(), Files::bound().util(old, new))
}

#[test]
fn a_let_bound_helper_value_in_a_format_macro_reaches_fmt() -> Result<(), String> {
    assert!(Files::bound().relates()?);
    Ok(())
}

#[test]
fn a_to_string_of_a_helper_value_reaches_fmt() -> Result<(), String> {
    let body = "#[test]
fn test_format() {
    let value = version(\"123\");
    assert_eq!(value.to_string(), \"3:123\");
}
";
    assert!(Files::with_test(body).relates()?);
    let direct = "#[test]
fn test_format() {
    assert_eq!(version(\"123\").to_string(), \"3:123\");
}
";
    assert!(Files::with_test(direct).relates()?);
    Ok(())
}

#[test]
fn a_helper_call_as_the_format_argument_reaches_fmt() -> Result<(), String> {
    let body = "#[test]
fn test_format() {
    assert_eq!(\"3:123\", format!(\"{}\", version(\"123\")));
}
";
    assert!(Files::with_test(body).relates()?);
    Ok(())
}

#[test]
fn a_fill_star_is_not_a_width_argument() -> Result<(), String> {
    let fill = Files::bound().test("{:>5}", "{:*^9}")?;
    assert!(fill.relates()?);
    // A precision `*` takes an argument and still refuses.
    assert_refused(Files::bound(), Files::bound().test("{:>5}", "{:.*}"))
}

#[test]
fn a_crate_qualified_return_type_is_the_owner_type() -> Result<(), String> {
    let qualified = Files::bound().util("-> Version {", "-> semver_mirror::Version {")?;
    assert!(qualified.relates()?);
    Ok(())
}

#[test]
fn a_wrapped_return_type_is_not_the_type() -> Result<(), String> {
    util_refused(
        "-> Version {\n    Version::parse(text).unwrap()",
        "-> Result<Version, ()> {\n    Version::parse(text)",
    )
}

#[test]
fn a_type_of_another_crate_is_not_the_owner_type() -> Result<(), String> {
    util_refused("use semver_mirror::Version;", "use other::Version;")?;
    util_refused(
        "use semver_mirror::Version;",
        "use other::Thing as Version;",
    )?;
    util_refused(
        "use semver_mirror::Version;",
        "use semver_mirror::Other as Version;",
    )?;
    util_refused("-> Version {", "-> other::Version {")
}

#[test]
fn a_glob_import_in_the_helper_file_is_refused() -> Result<(), String> {
    util_refused(
        "use semver_mirror::Version;",
        "use semver_mirror::Version;\nuse std::collections::*;",
    )
}

#[test]
fn a_generic_parameter_named_like_the_type_is_refused() -> Result<(), String> {
    util_refused(
        "fn version(text: &str) -> Version {\n    Version::parse(text).unwrap()",
        "fn version<Version: Default>(text: &str) -> Version {\n    let _ = text;\n    Version::default()",
    )
}

#[test]
fn a_cfg_or_unknown_attribute_on_the_helper_is_refused() -> Result<(), String> {
    util_refused("#[track_caller]", "#[cfg(unix)]")?;
    util_refused("#[track_caller]", "#[rewrite::returns_other]")
}

#[test]
fn a_macro_in_the_helper_file_is_refused() -> Result<(), String> {
    util_refused(
        "#[track_caller]",
        "macro_rules! noop { () => {} }\n#[track_caller]",
    )
}

#[test]
fn a_local_item_named_like_the_type_or_crate_is_refused() -> Result<(), String> {
    util_refused(
        "#[track_caller]",
        "mod shadow {\n    pub struct Version;\n}\n#[track_caller]",
    )?;
    util_refused("#[track_caller]", "mod semver_mirror {}\n#[track_caller]")
}

#[test]
fn a_second_helper_of_the_name_in_the_test_file_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound().test(
            "#[test]",
            "fn version(text: &str) -> String {\n    text.to_string()\n}\n\n#[test]",
        ),
    )
}

#[test]
fn a_rebound_or_otherwise_used_binding_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound().test(
            "    assert_eq!",
            "    let version = other(version);\n    assert_eq!",
        ),
    )?;
    assert_refused(
        Files::bound(),
        Files::bound().test("    assert_eq!", "    consume(&version);\n    assert_eq!"),
    )?;
    // A chain after the call builds another value.
    assert_refused(
        Files::bound(),
        Files::bound().test("version(\"123\");", "version(\"123\").major;"),
    )
}

#[test]
fn a_local_closure_of_the_helper_name_is_refused() -> Result<(), String> {
    let accepted = "#[test]
fn test_format() {
    assert_eq!(\"3:123\", format!(\"{}\", version(\"123\")));
    let _ = version(\"1\");
}
";
    let shadowed = "#[test]
fn test_format() {
    let version = |text: &str| text.len();
    assert_eq!(\"3\", format!(\"{}\", version(\"123\")));
}
";
    assert!(Files::with_test(accepted).relates()?);
    assert_refused(Files::with_test(accepted), Ok(Files::with_test(shadowed)))
}

#[test]
fn a_helper_returning_another_display_type_is_refused() -> Result<(), String> {
    let other = "
pub struct Other;

impl fmt::Display for Other {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(\"o\")
    }
}
";
    let with_other =
        || Files::bound().edit("src/lib.rs", "\nfn digits", &format!("{other}\nfn digits"));
    assert_refused(
        with_other()?,
        with_other()?
            .util("use semver_mirror::Version;", "use semver_mirror::Other;")?
            .util(
                "-> Version {\n    Version::parse(text).unwrap()",
                "-> Other {\n    let _ = text;\n    Other",
            ),
    )
}

#[test]
fn a_type_declared_twice_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound().edit(
            "src/lib.rs",
            "\nfn digits",
            "\nmod legacy {\n    pub struct Version;\n}\n\nfn digits",
        ),
    )
}

#[test]
fn a_debug_placeholder_does_not_run_display() -> Result<(), String> {
    assert_refused(Files::bound(), Files::bound().test("{:>5}", "{:?}"))
}

/// `krate::Version` is a dependency's type that the root re-exports, while the
/// only `Version` the workspace declares sits in a private module.
#[test]
fn a_root_that_exports_a_foreign_type_of_the_name_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound()
            .edit(
                "src/lib.rs",
                "pub struct Version {\n    pub major: u64,\n}\n",
                "pub use other::Version;\nmod local {\n    pub struct Version {\n        pub major: u64,\n    }\n}\n",
            ),
    )
}

const STRUCT_LITERAL_IMPORT: &str = "use semver_mirror::Version;\n\n";

/// Each way the test crate formats a value, none with a width.
const NO_WIDTH_FORMS: [&str; 3] = [
    "    let version = version(\"123\");\n    assert_eq!(\"123\", format!(\"{}\", version));\n",
    "    assert_eq!(\"123\", format!(\"{}\", version(\"123\")));\n",
    "    assert_eq!(\"123\", version(\"123\").to_string());\n",
];

/// The class and related test names of the changed line, with `lib` as the
/// library and `body` as the one test.
fn read(
    lib: &str,
    old_line: &str,
    new_line: &str,
    body: &str,
) -> Result<Vec<(ExposureClass, Vec<String>)>, String> {
    let mut files = Files::with_test(&format!("#[test]\nfn {TEST_NAME}() {{\n{body}}}\n"));
    for (name, text) in &mut files.0 {
        if name == "src/lib.rs" {
            *text = lib.to_string();
        }
    }
    let findings = TempRepo::create_changing(&files.0, old_line, new_line)?.findings()?;
    Ok(findings
        .into_iter()
        .map(|finding| {
            let related = finding.related_tests.into_iter().map(|test| test.name);
            (finding.class, related.collect())
        })
        .collect())
}

/// `body` with the helper call replaced by the struct literal it returns.
fn literal_form(body: &str) -> String {
    format!(
        "    {}{}",
        STRUCT_LITERAL_IMPORT,
        body.replace("version(\"123\")", "Version { major: 123 }")
    )
}

/// An exact assertion on a helper-built value is already there, so the generic
/// weak-assertion advice would be wrong: say that only formatting a
/// helper-built value reaches the change, and ask for the input.
#[test]
fn a_reach_only_finding_names_its_own_gap_and_next_step() -> Result<(), String> {
    let files = Files::with_test(&format!(
        "#[test]\nfn {TEST_NAME}() {{\n    let version = version(\"123\");\n    assert_eq!(\"v123\", format!(\"{{}}\", version));\n}}\n"
    ));
    let files = files
        .edit(
            "src/lib.rs",
            "        let len = digits(self.major);\n        write!(formatter, \"{}:{}\", len, self.major)\n",
            "        show(self.major, formatter)\n",
        )?
        .edit(
            "src/lib.rs",
            "\nfn digits",
            "\nfn show(major: u64, formatter: &mut fmt::Formatter) -> fmt::Result {\n    write!(formatter, \"v{}\", major)\n}\n\nfn digits",
        )?;
    let repo = TempRepo::create_changing(
        &files.0,
        "    write!(formatter, \"w{}\", major)\n",
        "    write!(formatter, \"v{}\", major)\n",
    )?;
    let findings = repo.findings()?;
    let finding = findings
        .iter()
        .find(|finding| finding.class == ExposureClass::WeaklyExposed)
        .ok_or_else(|| format!("premise: a weakly_exposed row: {findings:?}"))?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == TEST_NAME),
        "premise: the helper value relates the test: {finding:?}"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line == REACH_ONLY_MISSING),
        "{:?}",
        finding.missing
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("No strong")),
        "{:?}",
        finding.missing
    );
    assert_eq!(
        finding.recommended_next_step.as_deref(),
        Some(REACH_ONLY_NEXT_STEP)
    );
    // The observe stage does not claim what its summary says is open, and no
    // entry says the oracle that was found is absent.
    assert_eq!(finding.ripr.reveal.observe.state, StageState::Unknown);
    assert_eq!(finding.missing, vec![REACH_ONLY_MISSING.to_string()]);
    assert!(
        !finding
            .ripr
            .reveal
            .observe
            .summary
            .contains("observes a value or effect"),
        "{}",
        finding.ripr.reveal.observe.summary
    );
    // The human card must not say the assertion misses the change.
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let human = render_check(&output, &OutputFormat::Human)?;
    assert!(
        human.contains("cannot tell whether its assertion observes this change"),
        "{human}"
    );
    assert!(
        !human.contains("does not observe the exact changed value"),
        "{human}"
    );
    Ok(())
}

const REACH_ONLY_MISSING: &str = "ripr can see the test reach this code only by formatting a value a test helper built, so it cannot tell whether the assertion observes this change";

const REACH_ONLY_NEXT_STEP: &str = "Check whether a test formats a value whose input runs the changed line and asserts the formatted text; if none does, add an input that takes this path.";

/// A change inside `fmt`: a helper value must read as if it were not there.
/// Behind a width branch the test never takes, main relates no test even for a
/// struct literal (#20090); in the branch plain formatting takes, the literal
/// relates the test and the helper value still does not.
#[test]
fn a_change_inside_fmt_is_not_related_through_a_helper_value() -> Result<(), String> {
    let changed = "            let len = digits(self.major)
                - 1;
            write!(formatter, \"{}:{}\", len, self.major)
";
    let plain = "            write!(formatter, \"{}\", self.major)\n";
    for (without_width, with_width, literal_related) in [
        (plain, changed, Vec::new()),
        (changed, plain, vec![TEST_NAME.to_string()]),
    ] {
        let lib = LIB.replace(
            "        let len = digits(self.major);\n        write!(formatter, \"{}:{}\", len, self.major)\n",
            &format!(
                "        if formatter.width().is_none() {{\n{without_width}        }} else {{\n{with_width}        }}\n"
            ),
        );
        for body in NO_WIDTH_FORMS {
            let findings = read(
                &lib,
                "                + 1;\n",
                "                - 1;\n",
                body,
            )?;
            assert!(
                !findings.is_empty()
                    && findings.iter().all(|(class, related)| {
                        *class != ExposureClass::Exposed && related.is_empty()
                    }),
                "{body}: {findings:?}"
            );
        }
        let literal = read(
            &lib,
            "                + 1;\n",
            "                - 1;\n",
            &literal_form(NO_WIDTH_FORMS[2]),
        )?;
        assert!(
            !literal.is_empty()
                && literal
                    .iter()
                    .all(|(_, related)| related == &literal_related),
            "premise: what a struct literal relates: {literal:?}"
        );
    }
    Ok(())
}

/// The changed function writes to the formatter, but only under a width: the
/// test relates through the helper value and observes nothing of the change.
#[test]
fn a_helper_value_confirms_no_effect_below_fmt() -> Result<(), String> {
    let lib = LIB.replace(
        "        let len = digits(self.major);\n        write!(formatter, \"{}:{}\", len, self.major)\n    }\n}\n",
        "        if formatter.width().is_none() {
            write!(formatter, \"{}\", self.major)
        } else {
            emit(formatter, self.major)
        }
    }
}

fn emit(formatter: &mut fmt::Formatter, major: u64) -> fmt::Result {
    formatter.write_str(\"y\")?;
    write!(formatter, \"{}\", major)
}
",
    );
    let old = "    formatter.write_str(\"x\")?;\n";
    let new = "    formatter.write_str(\"y\")?;\n";
    for body in NO_WIDTH_FORMS {
        let findings = read(&lib, old, new, body)?;
        assert!(
            !findings.is_empty()
                && findings.iter().all(|(class, related)| {
                    *class != ExposureClass::Exposed && related == &[TEST_NAME]
                }),
            "{body}: {findings:?}"
        );
    }
    Ok(())
}

/// The pinned-output route never reads a helper-built receiver: the struct
/// literal confirms the changed literal inside `fmt`, the helper value does
/// not even relate the test there.
#[test]
fn a_helper_built_receiver_pins_no_display_string() -> Result<(), String> {
    let lib = LIB.replace(
        "        let len = digits(self.major);\n        write!(formatter, \"{}:{}\", len, self.major)\n",
        "        write!(formatter, \"v{}\", self.major)\n",
    );
    let old = "        write!(formatter, \"{}\", self.major)\n";
    let new = "        write!(formatter, \"v{}\", self.major)\n";
    let body = "    assert_eq!(version(\"123\").to_string(), \"v123\");\n";
    let literal = read(&lib, old, new, &literal_form(body))?;
    assert!(
        literal
            .iter()
            .any(|(class, _)| *class == ExposureClass::Exposed),
        "premise: a struct literal receiver pins the output: {literal:?}"
    );
    let helper = read(&lib, old, new, body)?;
    assert!(
        helper
            .iter()
            .all(|(class, related)| *class != ExposureClass::Exposed && related.is_empty()),
        "{helper:?}"
    );
    Ok(())
}

#[test]
fn a_cfg_gated_type_declaration_is_refused() -> Result<(), String> {
    assert_refused(
        Files::bound(),
        Files::bound().edit(
            "src/lib.rs",
            "pub struct Version {",
            "#[cfg(unix)]\npub struct Version {",
        ),
    )
}

/// The type lives in a library module the root re-exports.
#[test]
fn a_reexported_module_type_is_the_owner_type() -> Result<(), String> {
    let mut files = Files::bound().edit(
        "src/lib.rs",
        "pub struct Version {\n    pub major: u64,\n}\n",
        "mod kind;\npub use crate::kind::Version;\n",
    )?;
    files.0.push((
        "src/kind.rs".to_string(),
        "pub struct Version {\n    pub major: u64,\n}\n".to_string(),
    ));
    assert!(files.relates()?);
    Ok(())
}

/// `fmt` hands the value to `pad`, which writes it after `body`.
fn padding_lib(body: &str) -> String {
    format!(
        "{}
fn pad(formatter: &mut fmt::Formatter, major: u64) -> fmt::Result {{
{body}    write!(formatter, \"{{}}\", major)
}}
",
        LIB.replace(
            "        let len = digits(self.major);\n        write!(formatter, \"{}:{}\", len, self.major)\n",
            "        pad(formatter, self.major)\n",
        )
    )
}

/// The findings of a diff that deletes `deleted`, which stood before the line
/// `following` of `lib`.
fn read_deletion(
    lib: &str,
    deleted: &str,
    following: &str,
    body: &str,
) -> Result<Vec<Finding>, String> {
    let mut files = Files::with_test(&format!("#[test]\nfn {TEST_NAME}() {{\n{body}}}\n"));
    for (name, text) in &mut files.0 {
        if name == "src/lib.rs" {
            *text = lib.to_string();
        }
    }
    let repo = TempRepo::create_changing(&files.0, deleted, following)?;
    let line = repo.changed_line;
    std::fs::write(
        repo.root.join("diff.patch"),
        format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},2 +{line},1 @@
-{deleted} {following}"
        ),
    )
    .map_err(|error| format!("write diff failed: {error}"))?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output.findings)
}

/// Reach only: the helper value relates the test, and no finding of the
/// change reads `exposed` through any assertion it makes.
fn assert_reach_only(findings: &[Finding]) {
    assert!(
        findings.iter().any(|finding| finding
            .related_tests
            .iter()
            .any(|test| test.name == TEST_NAME)),
        "premise: the helper value relates the test: {findings:?}"
    );
    for finding in findings {
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "a helper-built value confirms nothing: {finding:?}"
        );
    }
}

/// The write sits behind `major > 1000`, which `123` never takes: the test
/// passes with and without it, whatever digits it shares with the output.
const UNRUN_DIGITS: &str = "    if major > 1000 {\n        let _ = major;\n    }\n";

#[test]
fn a_shared_literal_does_not_confirm_a_deleted_write_the_test_never_runs() -> Result<(), String> {
    let findings = read_deletion(
        &padding_lib(UNRUN_DIGITS),
        "        formatter.write_str(\"123\")?;\n",
        "        let _ = major;\n",
        "    let version = version(\"123\");\n    assert_eq!(\"123\", format!(\"{}\", version));\n",
    )?;
    assert_reach_only(&findings);
    Ok(())
}

#[test]
fn a_shared_literal_does_not_confirm_a_deleted_write_through_to_string() -> Result<(), String> {
    let findings = read_deletion(
        &padding_lib(UNRUN_DIGITS),
        "        formatter.write_str(\"123\")?;\n",
        "        let _ = major;\n",
        "    assert_eq!(\"123\", version(\"123\").to_string());\n",
    )?;
    assert_reach_only(&findings);
    Ok(())
}

const UNRUN_WORD: &str =
    "    if major < 1000 {\n        return write!(formatter, \"{}\", major);\n    }\n";

#[test]
fn a_false_contains_does_not_confirm_a_deleted_write_the_test_never_runs() -> Result<(), String> {
    let findings = read_deletion(
        &padding_lib(UNRUN_WORD),
        "    formatter.write_str(\"big\")?;\n",
        "    write!(formatter, \"{}\", major)\n",
        "    let text = version(\"123\").to_string();\n    assert_eq!(false, text.contains(\"big\"));\n",
    )?;
    assert_reach_only(&findings);
    Ok(())
}

#[test]
fn a_shared_literal_does_not_confirm_a_modified_write_the_test_never_runs() -> Result<(), String> {
    let lib = padding_lib(&format!(
        "{UNRUN_WORD}    formatter.write_str(\"huge\")?;\n"
    ));
    let findings = read(
        &lib,
        "    formatter.write_str(\"big\")?;\n",
        "    formatter.write_str(\"huge\")?;\n",
        "    let text = version(\"123\").to_string();\n    assert_eq!(false, text.contains(\"huge\"));\n",
    )?;
    assert!(
        !findings.is_empty()
            && findings.iter().all(|(class, related)| {
                *class != ExposureClass::Exposed && related == &[TEST_NAME]
            }),
        "{findings:?}"
    );
    Ok(())
}

/// [`padding_lib`] with the changed function named `name`: `fmt` calls it and
/// a test can spell the same name on something else.
fn named_lib(name: &str, body: &str) -> String {
    padding_lib(body)
        .replace("fn pad(", &format!("fn {name}("))
        .replace(
            "        pad(formatter, self.major)\n",
            &format!("        {name}(formatter, self.major)\n"),
        )
}

/// The deleted write never runs for `123`, and `body` spells the changed
/// function's name without calling it: still reach only.
fn assert_name_collision_is_reach_only(name: &str, body: &str) -> Result<(), String> {
    let findings = read_deletion(
        &named_lib(name, UNRUN_DIGITS),
        "        formatter.write_str(\"123\")?;\n",
        "        let _ = major;\n",
        body,
    )?;
    assert_reach_only(&findings);
    Ok(())
}

#[test]
fn a_len_call_on_the_output_is_not_a_call_of_len() -> Result<(), String> {
    assert_name_collision_is_reach_only(
        "len",
        "    let version = version(\"123\");
    let text = format!(\"{}\", version);
    assert_eq!(\"123\", text);
    assert_eq!(3, text.len());
",
    )
}

#[test]
fn a_trim_call_on_the_output_is_not_a_call_of_trim() -> Result<(), String> {
    assert_name_collision_is_reach_only(
        "trim",
        "    let version = version(\"123\");\n    assert_eq!(\"123\", format!(\"{}\", version).trim());\n",
    )
}

#[test]
fn a_to_string_of_the_value_is_not_a_call_of_a_free_to_string() -> Result<(), String> {
    assert_name_collision_is_reach_only(
        "to_string",
        "    assert_eq!(\"123\", version(\"123\").to_string());\n",
    )
}

#[test]
fn a_test_local_fn_of_the_name_is_not_a_call_of_the_owner() -> Result<(), String> {
    assert_name_collision_is_reach_only(
        "emit",
        "    fn emit(value: u64) -> u64 {
        value
    }
    assert_eq!(123, emit(123));
    assert_eq!(\"123\", format!(\"{}\", version(\"123\")));
",
    )
}

/// The changed function sits one hop below `len`, the name the test spells.
#[test]
fn a_method_named_like_a_hop_is_not_a_call_of_the_hop() -> Result<(), String> {
    let lib = format!(
        "{}
fn inner(formatter: &mut fmt::Formatter, major: u64) -> fmt::Result {{
{UNRUN_DIGITS}    write!(formatter, \"{{}}\", major)
}}
",
        named_lib(
            "len",
            "    return inner(formatter, major);\n    #[allow(unreachable_code)]\n"
        )
    );
    let findings = read_deletion(
        &lib,
        "        formatter.write_str(\"123\")?;\n",
        "        let _ = major;\n",
        "    let text = version(\"123\").to_string();
    assert_eq!(3, text.len());
    assert_eq!(\"123\", text);
",
    )?;
    assert_reach_only(&findings);
    Ok(())
}

/// Two changed functions below `fmt`, each with a deleted write; the test
/// spells the name of one. Neither finding is confirmed.
#[test]
fn a_two_owner_diff_confirms_neither_owner() -> Result<(), String> {
    let lib = format!(
        "{}
fn pad(formatter: &mut fmt::Formatter, major: u64) -> fmt::Result {{
    if major > 1000 {{
        let _ = 2;
    }}
    write!(formatter, \"{{}}\", major)
}}
",
        named_lib("len", UNRUN_DIGITS).replace(
            "        len(formatter, self.major)\n",
            "        len(formatter, self.major)?;\n        pad(formatter, self.major)\n",
        )
    );
    let mut files = Files::with_test(&format!(
        "#[test]
fn {TEST_NAME}() {{
    let text = version(\"123\").to_string();
    assert_eq!(\"123\", &text[..3]);
    assert_eq!(\"23\", &text[text.len() - 2..]);
}}
"
    ));
    for (name, text) in &mut files.0 {
        if name == "src/lib.rs" {
            *text = lib.clone();
        }
    }
    let repo = TempRepo::create_changing(&files.0, "", "        let _ = major;\n")?;
    let first = repo.changed_line;
    let second = lib
        .lines()
        .position(|line| line == "        let _ = 2;")
        .map(|index| index + 1)
        .ok_or("premise: the second changed line")?;
    // The second hunk's new side starts one line earlier than its old side.
    let second_old = second + 1;
    std::fs::write(
        repo.root.join("diff.patch"),
        format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{first},2 +{first},1 @@
-        formatter.write_str(\"123\")?;
         let _ = major;
@@ -{second_old},2 +{second},1 @@
-        formatter.write_str(\"23\")?;
         let _ = 2;
"
        ),
    )
    .map_err(|error| format!("write diff failed: {error}"))?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    for line in [first, second] {
        assert!(
            output.findings.iter().any(|finding| {
                finding.probe.location.line == line
                    && finding
                        .related_tests
                        .iter()
                        .any(|test| test.name == TEST_NAME)
            }),
            "line {line} relates {TEST_NAME}: {:?}",
            output.findings
        );
    }
    assert_reach_only(&output.findings);
    Ok(())
}

/// A test the rules without helper values already relate keeps their reading
/// when it also formats a helper value.
#[test]
fn a_helper_value_takes_no_credit_from_a_struct_literal() -> Result<(), String> {
    let lib = LIB.replace(
        "        let len = digits(self.major);\n        write!(formatter, \"{}:{}\", len, self.major)\n",
        "        write!(formatter, \"v{}\", self.major)\n",
    );
    let old = "        write!(formatter, \"{}\", self.major)\n";
    let new = "        write!(formatter, \"v{}\", self.major)\n";
    let body = format!(
        "    {STRUCT_LITERAL_IMPORT}    assert_eq!(Version {{ major: 123 }}.to_string(), \"v123\");
    assert_eq!(version(\"123\").to_string(), \"v123\");
"
    );
    let findings = read(&lib, old, new, &body)?;
    assert!(
        findings
            .iter()
            .any(|(class, _)| *class == ExposureClass::Exposed),
        "{findings:?}"
    );
    Ok(())
}

/// The same for a direct call of the changed `pub` function.
#[test]
fn a_helper_value_takes_no_credit_from_a_direct_call() -> Result<(), String> {
    let lib = LIB.replace("fn digits(val: u64)", "pub fn digits(val: u64)");
    let direct = "    use semver_mirror::digits;\n    assert_eq!(1, digits(10));\n    assert_eq!(2, digits(11));\n";
    let both = format!(
        "{direct}    let version = version(\"123\");\n    assert_eq!(\"3:123\", format!(\"{{}}\", version));\n"
    );
    // A test that calls the owner lists all its assertions, so the control
    // has a third one too, and it formats nothing.
    let direct = format!("{direct}    assert_eq!(\"3:123\", [\"3\", \"123\"].join(\":\"));\n");
    let alone = read(&lib, OLD_LINE, NEW_LINE, &direct)?;
    assert!(
        alone
            .iter()
            .any(|(class, _)| *class == ExposureClass::Exposed),
        "premise: the direct call is exposed: {alone:?}"
    );
    assert_eq!(read(&lib, OLD_LINE, NEW_LINE, &both)?, alone);
    Ok(())
}

/// A crate with a unit test in `src/lib.rs` beside `fmt`, so main's rules
/// relate a test (`renders_text`) that never calls the changed function.
fn with_unit_test(lib: &str, assertion: &str) -> String {
    format!(
        "{lib}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn renders_text() {{
        {assertion}
    }}
}}
"
    )
}

/// The closed rule: a finding main's rules relate reads as before. The unit
/// test brings the oracle and never runs the deleted write; the helper test
/// must not add the reach that would combine with it into `exposed`.
#[test]
fn a_helper_value_adds_nothing_beside_a_same_file_unit_test() -> Result<(), String> {
    let lib = with_unit_test(
        &padding_lib(UNRUN_DIGITS),
        "assert_eq!(\"123\", format!(\"{}\", 123u64));",
    );
    let findings = read_deletion(
        &lib,
        "        formatter.write_str(\"123\")?;\n",
        "        let _ = major;\n",
        "    let version = version(\"123\");\n    let _ = format!(\"{}\", version);\n",
    )?;
    assert!(
        !findings.is_empty(),
        "premise: the deletion yields a finding"
    );
    for finding in &findings {
        let related: Vec<&str> = finding
            .related_tests
            .iter()
            .map(|test| test.name.as_str())
            .collect();
        assert_eq!(
            (&finding.class, related),
            (&ExposureClass::WeaklyExposed, vec!["renders_text"]),
            "{finding:?}"
        );
    }
    Ok(())
}

/// The other direction: the helper test must not lower what another test
/// earns. The unit test discriminates the changed literal and keeps its
/// reading.
#[test]
fn a_helper_value_takes_nothing_from_a_same_file_unit_test() -> Result<(), String> {
    let lib = with_unit_test(
        &format!(
            "{}\npub const FIVE: Version = Version {{ major: 5 }};\n",
            LIB.replace(
                "        let len = digits(self.major);\n        write!(formatter, \"{}:{}\", len, self.major)\n",
                "        formatter.write_str(&label(self.major))\n",
            ) + "\nfn label(major: u64) -> String {\n    format!(\"w{}\", major)\n}\n"
        ),
        "assert_eq!(\"v5\", format!(\"{}\", FIVE));",
    );
    let old = "    format!(\"v{}\", major)\n";
    let new = "    format!(\"w{}\", major)\n";
    let alone = read(&lib, old, new, "")?;
    assert!(
        alone
            .iter()
            .all(|(class, related)| *class == ExposureClass::WeaklyExposed
                && related == &["renders_text"]),
        "premise: the unit test alone: {alone:?}"
    );
    let both = read(
        &lib,
        old,
        new,
        "    let version = version(\"123\");\n    assert_eq!(\"123\", &format!(\"{}\", version)[1..]);\n",
    )?;
    assert_eq!(both, alone);
    Ok(())
}

/// With no other test, a strong exact assertion on a helper value relates the
/// test and never reads `exposed`.
#[test]
fn a_strong_assertion_on_a_helper_value_alone_is_never_exposed() -> Result<(), String> {
    let findings = read(
        LIB,
        OLD_LINE,
        NEW_LINE,
        "    let version = version(\"11\");\n    assert_eq!(\"3:11\", format!(\"{}\", version));\n",
    )?;
    assert!(
        !findings.is_empty()
            && findings.iter().all(|(class, related)| {
                *class != ExposureClass::Exposed && related == &[TEST_NAME]
            }),
        "{findings:?}"
    );
    Ok(())
}
