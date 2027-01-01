//! #21514: a test's `use fx::scale;` does not count as reaching the changed
//! function where the source gives the library's name to a module of the
//! workspace that holds another `scale`, or to another crate (an
//! `extern crate .. as`, an import through `self` or under a raw alias),
//! where the file's first line is a `cfg` attribute the parser takes for a
//! shebang, or where a `cfg` is written under its raw spelling. The same
//! files without that keep their credit.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const CARGO_TOML_WITH_HELPER: &str = "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dev-dependencies]\nhelper = { path = \"helper\" }\n";
const HELPER_TOML: &str = "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const LIB: &str = "pub fn scale(n: u32) -> u32 { n * 3 }\n";
/// A value named `scale` that is not the changed function.
const TWIN: &str =
    "#[allow(non_upper_case_globals)] pub static scale: fn(u32) -> u32 = |n| n * 5;\n";
const TEST: &str = "#[test]\nfn scales() { assert_eq!(scale(2), 10); }\n";

struct Repo(PathBuf);

impl Repo {
    /// `files` on the base, then `changed` rewritten from `* 3` to `* 5`.
    fn create(files: &[(&str, &str)], changed: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-unseen-rebinding-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self(root);
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", CARGO_TOML)?;
        for (name, text) in files {
            repo.write(name, text)?;
        }
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "t@example.com"])?;
        repo.git(&["config", "user.name", "t"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        let Some((_, old)) = files.iter().find(|(name, _)| *name == changed) else {
            return Err(format!("{changed} is not among the files"));
        };
        if !old.contains("n * 3") {
            return Err(format!("{changed} does not hold the changed line"));
        }
        repo.write(changed, &old.replace("n * 3", "n * 5"))?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// Whether `ripr check` reads a finding in `changed` as `exposed`. A
    /// report without a finding there is an error, not a refusal.
    fn exposed(&self, changed: &str) -> Result<bool, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--root", ".", "--json"])
            .output()
            .map_err(|e| e.to_string())?;
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("{e}: {}", String::from_utf8_lossy(&output.stderr)))?;
        let classes: Vec<&str> = report["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|finding| {
                finding["probe"]["file"]
                    .as_str()
                    .is_some_and(|file| file.trim_start_matches("./") == changed)
            })
            .filter_map(|finding| finding["classification"].as_str())
            .collect();
        if classes.is_empty() {
            return Err(format!("no finding in {changed}: {report}"));
        }
        Ok(classes.contains(&"exposed"))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The reading of `files` (with the default manifest and library unless
/// given), after `changed` moves from `* 3` to `* 5`.
fn reading(files: &[(&str, &str)], changed: &str) -> Result<bool, String> {
    let mut all: Vec<(&str, &str)> = Vec::new();
    if !files.iter().any(|(name, _)| *name == "Cargo.toml") {
        all.push(("Cargo.toml", CARGO_TOML));
    }
    if !files.iter().any(|(name, _)| *name == "src/lib.rs") {
        all.push(("src/lib.rs", LIB));
    }
    all.extend_from_slice(files);
    Repo::create(&all, changed)?.exposed(changed)
}

fn confirm(case: &str, wanted: bool, got: bool) -> Result<(), String> {
    if wanted == got {
        Ok(())
    } else {
        Err(format!("{case}: exposed is {got}, wanted {wanted}"))
    }
}

fn with_test(imports: &str) -> String {
    format!("{imports}{TEST}")
}

// RIPR-SPEC-0197 (#22022): the local callable always returns 10 for 2.
// Only the library moves from 6 to 10. In 2015 the path starts at the crate root.
#[test]
fn absolute_imports_beside_a_local_module() -> Result<(), String> {
    let local = format!("mod fx {{ {TWIN}}}\n");
    for (edition, modern) in [
        ("2015", false),
        ("2018", true),
        ("2021", true),
        ("2024", true),
    ] {
        let manifest = CARGO_TOML.replace("2021", edition);
        for (path, exposed) in [("::fx::scale", modern), ("fx::scale", false)] {
            for test in [
                format!("{local}use {path};\n{TEST}"),
                format!(
                    "{local}#[test]\nfn scales() {{ use {path}; assert_eq!(scale(2), 10); }}\n"
                ),
            ] {
                let files = [("Cargo.toml", manifest.as_str()), ("tests/t.rs", &test)];
                confirm(
                    &format!("{edition} {test}"),
                    exposed,
                    reading(&files, "src/lib.rs")?,
                )?;
            }
        }
    }
    let test = format!(
        "mod common {{ pub mod fx {{ {TWIN}}} }}\nuse common::fx;\nuse ::fx::scale;\n{TEST}"
    );
    confirm(
        "a module imported under the library name",
        true,
        reading(&[("tests/t.rs", &test)], "src/lib.rs")?,
    )?;
    // The issue's original non-callable twin is read on its own path.
    let test = "mod fx { #[allow(non_upper_case_globals)] pub static scale: u32 = 5; }\n\
        use ::fx::scale;\n#[test]\nfn scales() { let _ = fx::scale; assert_eq!(scale(2), 10); }\n";
    confirm(
        "non-callable twin",
        true,
        reading(&[("tests/t.rs", test)], "src/lib.rs")?,
    )
}

#[test]
fn an_absolute_import_needs_a_live_library_binding() -> Result<(), String> {
    let local = format!("mod fx {{ {TWIN}}}\n");
    let test = format!("{local}use ::fx::scale;\n{TEST}");
    // Before an edition change the integration test can call the local
    // static. Both calls then return 10. A version bump keeps the binding.
    let inherited = CARGO_TOML.replace(
        "edition = \"2021\"",
        "edition.workspace = true\n\n[workspace]\n[workspace.package]\nedition = \"2021\"",
    );
    for (old, new, exposed) in [
        (CARGO_TOML.replace("2021", "2015"), CARGO_TOML, false),
        (CARGO_TOML.replace("0.1.0", "0.0.9"), CARGO_TOML, true),
        (
            inherited.replace("edition.workspace = true\n", ""),
            inherited.as_str(),
            false,
        ),
        (inherited.clone(), inherited.as_str(), true),
    ] {
        let repo = Repo::create(
            &[
                ("Cargo.toml", &old),
                ("src/lib.rs", LIB),
                ("tests/t.rs", &test),
            ],
            "src/lib.rs",
        )?;
        repo.write("Cargo.toml", new)?;
        confirm(&old, exposed, repo.exposed("src/lib.rs")?)?;
    }
    let legacy = format!("{CARGO_TOML}\n[[test]]\nname = \"t\"\nedition = \"2015\"\n");
    confirm(
        "test target overrides the package edition",
        false,
        reading(
            &[("Cargo.toml", &legacy), ("tests/t.rs", &test)],
            "src/lib.rs",
        )?,
    )?;
    let redirect = format!("extern crate helper as r#fx;\nmod cases {{ {test} }}\n");
    confirm(
        "an extern crate alias in the integration root redirects the path",
        false,
        reading(
            &[
                ("Cargo.toml", CARGO_TOML_WITH_HELPER),
                ("helper/Cargo.toml", HELPER_TOML),
                ("helper/src/lib.rs", TWIN),
                ("tests/t.rs", &redirect),
            ],
            "src/lib.rs",
        )?,
    )?;
    let test = format!("{local}use fx::*;\n#[/**/cfg(any())] use ::fx::scale;\n{TEST}");
    confirm(
        "a disabled absolute import leaves the callable from the glob",
        false,
        reading(&[("tests/t.rs", &test)], "src/lib.rs")?,
    )?;
    for body in [
        "use{fx::scale};",
        "{ use ::fx::scale; let _ = scale; } use fx::scale;",
        "let scale = |n: u32| n * 5;",
    ] {
        let test = format!(
            "{local}use ::fx::scale;\n#[test]\nfn scales() {{ {body} assert_eq!(scale(2), 10); }}\n"
        );
        confirm(
            body,
            false,
            reading(&[("tests/t.rs", &test)], "src/lib.rs")?,
        )?;
    }
    Ok(())
}

// RIPR-SPEC-0197 (#22022): a use declaration and a discarded path do
// not run the function. Only scale(2) tells the two versions apart.
#[test]
fn an_absolute_import_is_not_a_second_call() -> Result<(), String> {
    let local = "mod fx { #[allow(non_upper_case_globals)] pub static scale: u32 = 5; }\n";
    for (outside, inside) in [
        ("use ::fx::scale;", "let _ = fx::scale;"),
        ("", "use ::fx::scale;"),
        ("", "use ::fx::scale; let _ = fx::scale;"),
        ("", "use ::fx::{scale};"),
    ] {
        for (other_call, exposed) in [("", false), ("assert_eq!(scale(2), 10);", true)] {
            let test = format!(
                "{local}{outside}\n#[test]\nfn scales() {{ {inside} assert_eq!(scale(0), 0); {other_call} }}\n"
            );
            confirm(
                &test,
                exposed,
                reading(&[("tests/t.rs", &test)], "src/lib.rs")?,
            )?;
        }
    }
    // A mention whose role is unclear must not turn scale(0) into a
    // distinguishing input. These all pass on both library revisions.
    for other in [
        "let _ = scale;",
        "let _value = fx::scale;",
        "let _ = self::fx::scale;",
        "let spare = scale(2);",
        "assert_eq!(fx::scale, 5);",
        "let _ = fx::scale; assert!(true);",
    ] {
        let test = format!(
            "{local}use ::fx::scale;\n#[test]\nfn scales() {{ {other} assert_eq!(scale(0), 0); }}\n"
        );
        confirm(
            &test,
            false,
            reading(&[("tests/t.rs", &test)], "src/lib.rs")?,
        )?;
    }
    Ok(())
}

// RIPR-SPEC-0197 (#22022): credit only the comparison that actually runs.
// The distinguishing input can sit in a dead branch or another function.
#[test]
fn an_absolute_import_needs_a_distinguishing_assertion() -> Result<(), String> {
    for (other, extra, exposed) in [
        ("", "if false { assert_eq!(scale(2), 10); }", false),
        ("", "assert_eq!(scale(2), 10);", true),
        ("pub fn unused() -> u32 { scale(1) }", "", false),
        (
            "pub fn unused() -> u32 { scale(1) }",
            "assert_eq!(scale(2), 10);",
            true,
        ),
    ] {
        let lib = format!("{LIB}{other}\n");
        let test = format!(
            "mod fx {{ {TWIN}}}\nuse ::fx::scale;\n#[test]\nfn scales() {{ assert_eq!(scale(0), 0); {extra} }}\n"
        );
        confirm(
            &format!("{lib}{test}"),
            exposed,
            reading(&[("src/lib.rs", &lib), ("tests/t.rs", &test)], "src/lib.rs")?,
        )?;
    }
    // An old value also distinguishes the versions. A literal that
    // neither returns and an input the comparison cannot read do not.
    for (assertion, exposed) in [
        ("assert_eq!(6, scale(2));", true),
        ("assert_eq!(11, scale(2));", false),
        (
            "let n = std::hint::black_box(2); assert_eq!(scale(n), 10);",
            false,
        ),
    ] {
        let test = format!(
            "mod fx {{ {TWIN}}}\n#[test]\nfn scales() {{ use ::fx::scale; {assertion} }}\n"
        );
        confirm(
            &test,
            exposed,
            reading(&[("tests/t.rs", &test)], "src/lib.rs")?,
        )?;
    }
    Ok(())
}

#[test]
fn a_library_name_bound_to_something_else_is_not_the_library() -> Result<(), String> {
    let helper_lib = format!("{TWIN}pub mod fx {{ {TWIN}}}\n");
    let helper: [(&str, &str); 3] = [
        ("Cargo.toml", CARGO_TOML_WITH_HELPER),
        ("helper/Cargo.toml", HELPER_TOML),
        ("helper/src/lib.rs", &helper_lib),
    ];
    let common = format!("pub mod fx {{ {TWIN}}}\n");
    let module_import = with_test("mod common;\nuse common::fx;\nuse fx::scale;\n");
    confirm(
        "import of a module of the name",
        false,
        reading(
            &[
                ("tests/t.rs", &module_import),
                ("tests/common/mod.rs", &common),
            ],
            "src/lib.rs",
        )?,
    )?;
    let through_self = with_test("use helper::fx::{self};\nuse fx::scale;\n");
    let mut files = helper.to_vec();
    files.push(("tests/t.rs", &through_self));
    confirm("import through self", false, reading(&files, "src/lib.rs")?)?;
    let child = with_test("use fx::scale;\n");
    let mut files = helper.to_vec();
    files.push(("tests/t/main.rs", "extern crate helper as fx;\nmod h;\n"));
    files.push(("tests/t/h.rs", &child));
    confirm(
        "extern crate alias in the target root",
        false,
        reading(&files, "src/lib.rs")?,
    )?;
    confirm(
        "same target without the alias",
        true,
        reading(
            &[("tests/t/main.rs", "mod h;\n"), ("tests/t/h.rs", &child)],
            "src/lib.rs",
        )?,
    )?;
    let value_import = with_test("mod common;\nuse common::fx;\nuse fx::scale;\n");
    confirm(
        "import of a function of the name",
        true,
        reading(
            &[
                ("tests/t.rs", &value_import),
                ("tests/common/mod.rs", "pub fn fx() {}\n"),
            ],
            "src/lib.rs",
        )?,
    )?;
    let in_body = "mod common;\n#[test]\nfn scales() {\n    use common::fx;\n    use fx::scale;\n    assert_eq!(scale(2), 10);\n}\n";
    confirm(
        "import of a module of the name in the test body",
        false,
        reading(
            &[("tests/t.rs", in_body), ("tests/common/mod.rs", &common)],
            "src/lib.rs",
        )?,
    )?;
    let through_glob = with_test("mod common;\nuse common::fx;\nuse fx::scale;\n");
    confirm(
        "import of a module of the name that a glob re-exports",
        false,
        reading(
            &[
                ("tests/t.rs", &through_glob),
                ("tests/common/mod.rs", "mod helpers;\npub use helpers::*;\n"),
                ("tests/common/helpers.rs", &common),
            ],
            "src/lib.rs",
        )?,
    )?;
    let raw_alias = with_test("use helper::fx as r#fx;\nuse fx::scale;\n");
    let mut files = helper.to_vec();
    files.push(("tests/t.rs", &raw_alias));
    confirm(
        "rename under a raw spelling",
        false,
        reading(&files, "src/lib.rs")?,
    )?;
    let dropped = with_test("mod common;\n#[cfg(any())]\nuse common::fx;\nuse fx::scale;\n");
    confirm(
        "import of a module of the name that the build drops",
        true,
        reading(
            &[
                ("tests/t.rs", &dropped),
                (
                    "tests/common/mod.rs",
                    "pub mod fx { pub fn helper() -> u32 { 1 } }\n",
                ),
            ],
            "src/lib.rs",
        )?,
    )?;
    confirm(
        "module of the name in the parent of the test's module",
        true,
        reading(
            &[
                (
                    "tests/t.rs",
                    "mod fx;\nmod a {\n    use fx::scale;\n    #[test]\n    fn scales() { assert_eq!(scale(2), 10); }\n}\n",
                ),
                ("tests/fx/mod.rs", "pub fn helper() {}\n"),
            ],
            "src/lib.rs",
        )?,
    )?;
    let beside_private = "mod common;\nuse common::fx;\nuse fx::scale;\n#[test]\nfn scales() { fx(); assert_eq!(scale(2), 10); }\n";
    confirm(
        "import of a function beside a private module of the name",
        true,
        reading(
            &[
                ("tests/t.rs", beside_private),
                ("tests/common/mod.rs", "mod fx {}\npub fn fx() {}\n"),
            ],
            "src/lib.rs",
        )?,
    )?;
    let from_parent = with_test("use super::common::fx;\nuse fx::scale;\n");
    confirm(
        "import of a module of the name through the parent file",
        false,
        reading(
            &[
                ("tests/t.rs", "mod common;\nmod suite;\n"),
                ("tests/common/mod.rs", &common),
                ("tests/suite/mod.rs", &from_parent),
            ],
            "src/lib.rs",
        )?,
    )?;
    // The library's own module `fx` hands the function on: followed.
    let forwarding = with_test("use fx::fx;\nuse fx::scale;\n");
    confirm(
        "import of a library module of the name that re-exports the function",
        true,
        reading(
            &[
                ("tests/t.rs", &forwarding),
                (
                    "src/lib.rs",
                    "pub fn scale(n: u32) -> u32 { n * 3 }\npub mod fx { pub use super::scale; pub fn helper() {} }\n",
                ),
            ],
            "src/lib.rs",
        )?,
    )?;
    let forwarding_common = "pub mod fx { pub use fx::*; pub fn setup() {} }\n";
    for (case, test) in [
        (
            "module of the name that globs the library",
            with_test("mod common;\nuse common::fx;\nuse fx::scale;\n"),
        ),
        (
            "module of the name that globs the library, imported in the body",
            "mod common;\n#[test]\nfn scales() {\n    use common::fx;\n    use fx::scale;\n    assert_eq!(scale(2), 10);\n}\n".to_string(),
        ),
    ] {
        confirm(
            case,
            true,
            reading(
                &[
                    ("tests/t.rs", &test),
                    ("tests/common/mod.rs", forwarding_common),
                ],
                "src/lib.rs",
            )?,
        )?;
    }
    let shared = with_test("mod common;\nuse common::fx;\nuse fx::scale;\n");
    confirm(
        "module of the name in a helper file two targets mount",
        false,
        reading(
            &[
                ("tests/t.rs", &shared),
                ("tests/other.rs", "mod common;\n#[test]\nfn o() {}\n"),
                ("tests/common/mod.rs", &common),
            ],
            "src/lib.rs",
        )?,
    )?;
    let chained = format!("mod held {{ {TWIN}}}\npub mod fx {{ pub use super::held::scale; }}\n");
    confirm(
        "module of the name that re-exports another item of the owner's name",
        false,
        reading(
            &[("tests/t.rs", &shared), ("tests/common/mod.rs", &chained)],
            "src/lib.rs",
        )?,
    )?;
    let shadowed = format!(
        "mod held {{ {TWIN}}}\npub mod fx {{ pub use super::held::*; pub use ::fx::scale; }}\n"
    );
    confirm(
        "module of the name whose explicit re-export of the library shadows a glob",
        true,
        reading(
            &[("tests/t.rs", &shared), ("tests/common/mod.rs", &shadowed)],
            "src/lib.rs",
        )?,
    )?;
    let restricted =
        format!("pub mod inner {{ pub(super) mod fx {{ {TWIN}}} pub fn fx() {{}} }}\n");
    let reaches_fn = with_test("mod common;\nuse common::inner::fx;\nuse fx::scale;\n");
    confirm(
        "module of the name the test cannot see beside a function of the name",
        true,
        reading(
            &[
                ("tests/t.rs", &reaches_fn),
                ("tests/common/mod.rs", &restricted),
            ],
            "src/lib.rs",
        )?,
    )?;
    for (case, module) in [
        (
            "look-alike a build drops beside a forward of the library",
            format!("pub mod fx {{ pub use ::fx::*; #[cfg(any())] {TWIN}}}\n"),
        ),
        (
            "braced struct of the owner's name beside a forward of the library",
            "pub mod fx { pub use ::fx::scale; #[allow(non_camel_case_types)] pub struct scale { pub a: u32 } }\n".to_string(),
        ),
        (
            "forward of the library renamed and renamed back",
            "pub mod fx { pub mod inner { pub use ::fx::scale as five; } pub use self::inner::five as scale; }\n".to_string(),
        ),
    ] {
        confirm(
            case,
            true,
            reading(
                &[("tests/t.rs", &shared), ("tests/common/mod.rs", &module)],
                "src/lib.rs",
            )?,
        )?;
    }
    let dropped_module = format!("#[cfg(any())]\nmod fx {{ {TWIN}}}\nuse fx::scale;\n{TEST}");
    confirm(
        "module of the name that the build drops",
        true,
        reading(&[("tests/t.rs", &dropped_module)], "src/lib.rs")?,
    )?;
    let nested_block = "mod common;\n#[test]\nfn scales() {\n    { use common::fx; let _ = fx::scale; }\n    use fx::scale;\n    assert_eq!(scale(2), 10);\n}\n";
    confirm(
        "import of a module of the name in a nested block of the body",
        true,
        reading(
            &[
                ("tests/t.rs", nested_block),
                ("tests/common/mod.rs", &common),
            ],
            "src/lib.rs",
        )?,
    )?;
    let cfg_test_twin = format!("pub mod fx {{ #[cfg(test)] {TWIN}}}\n");
    confirm(
        "look-alike under cfg(test) in the test's own crate",
        false,
        reading(
            &[
                ("tests/t.rs", &shared),
                ("tests/common/mod.rs", &cfg_test_twin),
            ],
            "src/lib.rs",
        )?,
    )?;
    let body_forward = format!(
        "mod fx {{ {TWIN}}}\nmod good {{ pub mod fx {{ pub use ::fx::scale; }} }}\n#[test]\nfn scales() {{ use good::fx; use fx::scale; assert_eq!(scale(2), 10); }}\n"
    );
    confirm(
        "body import of a forwarding module over a look-alike module beside the test",
        true,
        reading(&[("tests/t.rs", &body_forward)], "src/lib.rs")?,
    )?;
    let twin_pair = format!(
        "pub fn scale(n: u32) -> u32 {{ n * 3 }}\n#[cfg(not(test))]\nmod sys {{ {TWIN}}}\n#[cfg(test)]\nmod sys {{ pub use crate::scale; }}\n#[cfg(test)]\nmod tests {{\n    mod fx {{ pub use crate::sys::scale; }}\n    use fx::scale;\n    #[test]\n    fn scales() {{ assert_eq!(scale(2), 10); }}\n}}\n"
    );
    confirm(
        "module pair under cfg(test) and cfg(not(test))",
        true,
        reading(&[("src/lib.rs", &twin_pair)], "src/lib.rs")?,
    )?;
    let mut files = helper.to_vec();
    files.push((
        "tests/t/main.rs",
        "#[cfg(any())]\nextern crate helper as fx;\nmod h;\n",
    ));
    files.push(("tests/t/h.rs", &child));
    confirm(
        "extern crate alias in the target root that the build drops",
        true,
        reading(&files, "src/lib.rs")?,
    )?;
    let crate_wide = "pub mod fx { #[allow(non_upper_case_globals)] pub(crate) static scale: fn(u32) -> u32 = |n| n * 5; }\n".to_string();
    confirm(
        "crate-wide look-alike in a helper file two targets mount",
        false,
        reading(
            &[
                ("tests/a.rs", "mod common;\n#[test]\nfn o() {}\n"),
                ("tests/t.rs", &shared),
                ("tests/common/mod.rs", &crate_wide),
            ],
            "src/lib.rs",
        )?,
    )?;
    let by_glob = format!(
        "pub fn scale(n: u32) -> u32 {{ n * 3 }}\nmod fx {{ {TWIN}}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    use fx::scale;\n    #[test]\n    fn scales() {{ assert_eq!(scale(2), 10); }}\n}}\n"
    );
    confirm(
        "module of the name that a glob brings to the test's module",
        false,
        reading(&[("src/lib.rs", &by_glob)], "src/lib.rs")?,
    )?;
    // A glob through another crate, listed first, does not hide the module.
    let glob_first = format!(
        "pub fn scale(n: u32) -> u32 {{ n * 3 }}\nmod fx {{ {TWIN}}}\n#[cfg(test)]\nmod tests {{\n    use std::fmt::Write as _;\n    use std::sync::atomic::*;\n    use core::cmp::*;\n\n    use super::*;\n    use fx::scale;\n    #[test]\n    fn scales() {{ assert_eq!(scale(2), 10); }}\n}}\n"
    );
    confirm(
        "module of the name brought by a glob after globs of other crates",
        false,
        reading(&[("src/lib.rs", &glob_first)], "src/lib.rs")?,
    )?;
    let glob_in_module = format!(
        "mod sys {{ {TWIN}}}\npub mod fx {{ pub use std::cmp::*; pub use super::sys::*; }}\n"
    );
    confirm(
        "module of the name with a glob of another crate before the look-alike's",
        false,
        reading(
            &[
                ("tests/t.rs", &shared),
                ("tests/common/mod.rs", &glob_in_module),
            ],
            "src/lib.rs",
        )?,
    )?;
    // A forward under a `cfg` shadows the look-alike's glob where it is kept.
    for attribute in [
        "#[cfg_attr(unix, doc(hidden))]",
        "#[cfg(any(unix, windows))]",
        "#[cfg(not(feature = \"mock\"))]",
    ] {
        let gated_forward = format!(
            "pub mod twins {{ {TWIN}}}\npub mod fx {{ pub use super::twins::*; {attribute} pub use ::fx::scale; }}\n"
        );
        confirm(
            attribute,
            true,
            reading(
                &[
                    ("tests/t.rs", &shared),
                    ("tests/common/mod.rs", &gated_forward),
                ],
                "src/lib.rs",
            )?,
        )?;
    }
    let gated_module = format!(
        "pub mod twins {{ pub mod math {{ {TWIN}}} }}\npub mod fx {{ pub use super::twins::*; #[cfg(any(unix, windows))] pub mod math {{ pub use ::fx::math::scale; }} }}\n"
    );
    confirm(
        "module under a cfg on the path over a glob's look-alike",
        true,
        reading(
            &[
                (
                    "src/lib.rs",
                    "pub mod math { pub fn scale(n: u32) -> u32 { n * 3 } }\n",
                ),
                (
                    "tests/t.rs",
                    &with_test("mod common;\nuse common::fx;\nuse fx::math::scale;\n"),
                ),
                ("tests/common/mod.rs", &gated_module),
            ],
            "src/lib.rs",
        )?,
    )?;
    // What a body's block binds and what the module scope binds are two
    // answers, also when the block holds no import the reading takes.
    let gated_in_body = "#[test]\nfn a() {\n    // uses fx\n    #[cfg(any(unix, windows))]\n    use fx::scale;\n    assert_eq!(scale(2), 10);\n}\n";
    let imports = "mod common;\nuse common::fx;\n";
    let library_in_body = "#[test]\nfn c() {\n    extern crate fx;\n    #[cfg(any(unix, windows))]\n    use fx::scale;\n    assert_eq!(scale(2), 10);\n}\n";
    for (case, wanted, test) in [
        (
            "gated import in a body that names the library twice",
            false,
            format!("{imports}{gated_in_body}"),
        ),
        (
            "the same body before a test of the module scope",
            false,
            format!("{imports}use fx::scale;\n{gated_in_body}{TEST}"),
        ),
        (
            "library bound in a body after a test of the module scope",
            true,
            format!("{imports}use fx::scale;\n{TEST}{library_in_body}"),
        ),
    ] {
        confirm(
            case,
            wanted,
            reading(
                &[("tests/t.rs", &test), ("tests/common/mod.rs", &common)],
                "src/lib.rs",
            )?,
        )?;
    }
    let braced_gated_forward = format!(
        "mod fx {{ {TWIN}}}\nmod common {{ pub mod fx {{ pub use ::fx::scale; }} }}\n#[test]\nfn a() {{\n    #[cfg(any(unix, windows))]\n    use common::{{fx}};\n    use fx::scale;\n    assert_eq!(scale(2), 10);\n}}\n"
    );
    confirm(
        "braced import of a forward under a cfg in the body",
        true,
        reading(&[("tests/t.rs", &braced_gated_forward)], "src/lib.rs")?,
    )?;
    let self_in_body = format!(
        "mod fx {{ {TWIN}pub fn other() {{}} }}\n#[test]\nfn a() {{\n    use fx::{{self, scale}};\n    fx::other();\n    assert_eq!(scale(2), 10);\n}}\n"
    );
    confirm(
        "import of the name's own module through self in the body",
        false,
        reading(&[("tests/t.rs", &self_in_body)], "src/lib.rs")?,
    )?;
    // The whole path decides, not the module at its head.
    let nested_lib = "pub mod math { pub fn scale(n: u32) -> u32 { n * 3 } }\n";
    let nested_use = with_test("mod common;\nuse common::fx;\nuse fx::math::scale;\n");
    let nested_body = "mod common;\n#[test]\nfn scales() {\n    use common::fx;\n    use fx::math::scale;\n    assert_eq!(scale(2), 10);\n}\n".to_string();
    let beside_forward = format!("pub mod fx {{ pub use fx::math; {TWIN}}}\n");
    let nested_twin = format!("pub mod fx {{ pub mod math {{ {TWIN}}} }}\n");
    for test in [&nested_use, &nested_body] {
        for (case, wanted, module) in [
            (
                "look-alike beside the module the path enters",
                true,
                &beside_forward,
            ),
            (
                "look-alike in the module the path enters",
                false,
                &nested_twin,
            ),
        ] {
            confirm(
                case,
                wanted,
                reading(
                    &[
                        ("src/lib.rs", nested_lib),
                        ("tests/t.rs", test),
                        ("tests/common/mod.rs", module),
                    ],
                    "src/lib.rs",
                )?,
            )?;
        }
    }
    let bare_rename =
        "pub mod fx { pub fn other(n: u32) -> u32 { n * 5 } pub use other as scale; }\n";
    confirm(
        "module of the name that renames its own function to the owner's name",
        false,
        reading(
            &[
                ("tests/t.rs", &shared),
                ("tests/common/mod.rs", bare_rename),
            ],
            "src/lib.rs",
        )?,
    )?;
    confirm(
        "the library under its own name by extern crate self",
        true,
        reading(
            &[
                (
                    "src/lib.rs",
                    "extern crate self as fx;\npub fn scale(n: u32) -> u32 { n * 3 }\n#[cfg(test)]\nmod tests;\n",
                ),
                ("src/tests.rs", &with_test("use fx::scale;\n")),
            ],
            "src/lib.rs",
        )?,
    )?;
    // What the test's own block or module binds the name to comes
    // before a look-alike further out.
    let forwarding = "pub mod fx { pub use ::fx::scale; }\n";
    for (case, test) in [
        (
            "body import of the library over a module look-alike",
            format!(
                "mod fx {{ {TWIN}}}\n#[test]\nfn scales() {{\n    use ::fx;\n    use fx::scale;\n    assert_eq!(scale(2), 10);\n}}\n"
            ),
        ),
        (
            "attributed body extern crate over a module look-alike",
            format!(
                "mod fx {{ {TWIN}}}\n#[test]\nfn scales() {{\n    #[cfg(test)]\n    extern crate fx;\n    use fx::scale;\n    assert_eq!(scale(2), 10);\n}}\n"
            ),
        ),
        (
            "extern crate in the module over a look-alike a glob brings",
            format!(
                "mod fx {{ {TWIN}}}\nmod tests {{\n    use super::*;\n    extern crate fx;\n    use fx::scale;\n    #[test]\n    fn scales() {{\n        assert_eq!(scale(2), 10);\n    }}\n}}\n"
            ),
        ),
        (
            "import under a cfg over a look-alike a glob brings",
            format!(
                "mod common;\nmod fx {{ {TWIN}}}\nmod tests {{\n    use super::*;\n    #[cfg(unix)]\n    use crate::common::fx;\n    use fx::scale;\n    #[test]\n    fn scales() {{\n        assert_eq!(scale(2), 10);\n    }}\n}}\n"
            ),
        ),
    ] {
        confirm(
            case,
            true,
            reading(
                &[("tests/t.rs", &test), ("tests/common/mod.rs", forwarding)],
                "src/lib.rs",
            )?,
        )?;
    }
    // `use fx::fx;` imports the library's own function `fx`: values only.
    let own_item = with_test("use fx::fx;\nuse fx::scale;\n");
    confirm(
        "import of the library's own item of its name",
        true,
        reading(
            &[
                ("tests/t.rs", &own_item),
                (
                    "src/lib.rs",
                    "pub fn scale(n: u32) -> u32 { n * 3 }\npub fn fx() -> u32 { 1 }\n",
                ),
            ],
            "src/lib.rs",
        )?,
    )
}

#[test]
fn a_first_line_the_compiler_reads_as_an_attribute_is_not_a_shebang() -> Result<(), String> {
    for (case, first, wanted) in [
        (
            "block comment before the bracket",
            "#!/**/[cfg(any())]\n",
            false,
        ),
        (
            "line comment before the bracket",
            "#!//\n[cfg(any())]\n",
            false,
        ),
        ("a real shebang", "#!/usr/bin/env run-cargo-script\n", true),
        ("a plain inner attribute", "#![allow(unused)]\n", true),
        (
            "a comment before a harmless attribute",
            "#!/**/[allow(unused)]\n",
            true,
        ),
        (
            "a cfg as the second attribute with space inside its marker",
            "#!/**/[allow(unused)] # ![cfg(any())]\n",
            false,
        ),
        (
            "an inner cfg of an item written on the hidden line",
            "#!/**/[allow(unused)] mod z { #![cfg(any())] }\n",
            true,
        ),
        (
            "a doc comment keeps the line a shebang",
            "#!/** d */[cfg(any())]\n",
            true,
        ),
    ] {
        let test = with_test(&format!("{first}use fx::scale;\n"));
        confirm(
            case,
            wanted,
            reading(&[("tests/t.rs", &test)], "src/lib.rs")?,
        )?;
    }
    let child = with_test("use fx::scale;\n");
    confirm(
        "a hidden cfg on the first line of the file that mounts the test's file",
        false,
        reading(
            &[
                ("tests/t/main.rs", "#!/**/[cfg(any())]\nmod h;\n"),
                ("tests/t/h.rs", &child),
            ],
            "src/lib.rs",
        )?,
    )?;
    let long = with_test(&format!(
        "#!/**/[cfg(any(feature = \"{}\"))]\nuse fx::scale;\n",
        "\u{e9}".repeat(200)
    ));
    confirm(
        "a long hidden cfg whose text is not ASCII",
        false,
        reading(&[("tests/t.rs", &long)], "src/lib.rs")?,
    )?;
    let second = with_test("#!/**/[allow(unused)] #![cfg(any())]\nuse fx::scale;\n");
    confirm(
        "a cfg as the second attribute on the hidden line",
        false,
        reading(&[("tests/t.rs", &second)], "src/lib.rs")?,
    )?;
    Ok(())
}

#[test]
fn a_cfg_under_its_raw_spelling_is_a_cfg() -> Result<(), String> {
    let call = "#[test]\nfn scales() { assert_eq!(fx::rates::scale(2), 10); }\n";
    let gated = format!(
        "pub mod rates {{ #![r#cfg(any())]\npub fn scale(n: u32) -> u32 {{ n * 3 }} }}\nmod holder {{ pub mod rates {{ {TWIN} }} }}\npub use holder::*;\n"
    );
    confirm(
        "raw cfg inside the module",
        false,
        reading(
            &[("src/lib.rs", &gated), ("tests/t.rs", call)],
            "src/lib.rs",
        )?,
    )?;
    confirm(
        "the same module without it",
        true,
        reading(
            &[
                (
                    "src/lib.rs",
                    "pub mod rates {\npub fn scale(n: u32) -> u32 { n * 3 } }\n",
                ),
                ("tests/t.rs", call),
            ],
            "src/lib.rs",
        )?,
    )
}

#[test]
fn an_item_written_beside_a_glob_takes_the_name() -> Result<(), String> {
    let glob_test = with_test("use fx::*;\ninclude!(\"tw.in\");\n");
    for (case, wanted, pasted) in [
        ("pasted file that declares the name", false, TWIN),
        (
            "pasted file of helpers",
            true,
            "pub fn helper() -> u32 { 1 }\n",
        ),
        (
            "pasted file under a cfg inside",
            true,
            "#[cfg(any())]\n#[must_use]\npub static scale: fn(u32) -> u32 = |n| n * 5;\n",
        ),
        (
            "pasted wrapper that calls the function",
            true,
            "pub fn scale(n: u32) -> u32 { fx::scale(n) }\n",
        ),
        (
            "pasted wrapper that imports the function in braces",
            true,
            "pub fn scale(n: u32) -> u32 { use fx::{scale as real}; real(n) }\n",
        ),
        (
            "pasted wrapper that imports the function by glob",
            true,
            "pub fn scale(n: u32) -> u32 { use fx::*; scale(n) }\n",
        ),
        (
            "pasted static that holds the function",
            true,
            "#[doc(hidden)]\npub static scale: fn(u32) -> u32 = fx::scale;\n",
        ),
        (
            "pasted item that names the function in a comment",
            false,
            "/// Not fx::scale.\npub fn scale(n: u32) -> u32 { n * 5 }\n",
        ),
        (
            "pasted file that pastes one declaring the name",
            false,
            "include!(\"deep.in\");\n",
        ),
    ] {
        confirm(
            case,
            wanted,
            reading(
                &[
                    ("tests/t.rs", &glob_test),
                    ("tests/tw.in", pasted),
                    ("tests/deep.in", TWIN),
                ],
                "src/lib.rs",
            )?,
        )?;
    }
    for (case, wanted, imports) in [
        (
            "paste under a cfg",
            true,
            "use fx::*;\n#[cfg(any())]\ninclude!(\"tw.in\");\n",
        ),
        (
            "paste of a computed path, which is not read",
            true,
            "use fx::*;\ninclude!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/tests/tw.in\"));\n",
        ),
        (
            "include imported from another crate",
            true,
            "use outside::include;\nuse fx::*;\ninclude!(\"tw.in\");\n",
        ),
    ] {
        let test = with_test(imports);
        confirm(
            case,
            wanted,
            reading(
                &[("tests/t.rs", &test), ("tests/tw.in", TWIN)],
                "src/lib.rs",
            )?,
        )?;
    }
    // The library's macro takes the name `include` inside a pasted file.
    let library =
        format!("#[macro_export]\nmacro_rules! noop {{ ($path:literal) => {{}}; }}\n{LIB}");
    let shim_library = format!("{library}pub mod shim {{ pub use crate::noop as include; }}\n");
    let shim_root = with_test("use fx::shim as std;\nuse fx::*;\nstd::include!(\"tw.in\");\n");
    confirm(
        "include through an import named like the standard library",
        true,
        reading(
            &[
                ("src/lib.rs", &shim_library),
                ("tests/t.rs", &shim_root),
                ("tests/tw.in", TWIN),
            ],
            "src/lib.rs",
        )?,
    )?;
    let shimmed = with_test("use fx::*;\nstd::include!(\"shim.in\");\n");
    for (case, wanted, shim) in [
        (
            "pasted file that imports another macro as include",
            true,
            "use fx::noop as include;\ninclude!(\"tw.in\");\n",
        ),
        (
            "pasted file that imports the macro without a name",
            false,
            "use fx::noop as _;\ninclude!(\"tw.in\");\n",
        ),
    ] {
        confirm(
            case,
            wanted,
            reading(
                &[
                    ("src/lib.rs", &library),
                    ("tests/t.rs", &shimmed),
                    ("tests/shim.in", shim),
                    ("tests/tw.in", TWIN),
                ],
                "src/lib.rs",
            )?,
        )?;
    }
    // A chain too long to follow ends in a file that is also pasted
    // directly; the first reading does not stand for the second.
    let chained = with_test("use fx::*;\ninclude!(\"c0.in\");\ninclude!(\"c7.in\");\n");
    let links: Vec<(String, String)> = (0..7)
        .map(|link| {
            (
                format!("tests/c{link}.in"),
                format!("include!(\"c{}.in\");\n", link + 1),
            )
        })
        .collect();
    let mut files = vec![
        ("tests/t.rs", chained.as_str()),
        ("tests/c7.in", "include!(\"tw.in\");\n"),
        ("tests/tw.in", TWIN),
    ];
    files.extend(
        links
            .iter()
            .map(|(name, text)| (name.as_str(), text.as_str())),
    );
    confirm(
        "pasted file first met past the hop limit",
        false,
        reading(&files, "src/lib.rs")?,
    )?;
    // A byte-order mark does not hide the pasted items.
    let marked = format!("\u{feff}{TWIN}");
    confirm(
        "pasted file behind a byte-order mark",
        false,
        reading(
            &[("tests/t.rs", &glob_test), ("tests/tw.in", &marked)],
            "src/lib.rs",
        )?,
    )?;
    // Two targets paste one file whose own `include!` is the builtin in
    // the first and a local macro in the second, which keeps the function.
    let builtin = with_test("use fx::*;\ninclude!(\"shared.in\");\n");
    let local = with_test(
        "use fx::*;\nmacro_rules! include { ($path:literal) => {}; }\nstd::include!(\"shared.in\");\n",
    );
    confirm(
        "pasted file whose include is a local macro in one target",
        true,
        reading(
            &[
                ("tests/a.rs", &builtin),
                ("tests/b.rs", &local),
                ("tests/shared.in", "include!(\"deep.in\");\n"),
                ("tests/deep.in", TWIN),
            ],
            "src/lib.rs",
        )?,
    )?;
    // The call is the library's exported macro; the local definition of
    // the name is compiled out.
    let imported = with_test(
        "#[cfg(windows)]\n#[macro_use]\nmod win;\n#[cfg(not(windows))]\nuse fx::setup;\nuse fx::*;\nsetup!();\n",
    );
    let shim = format!("macro_rules! setup {{ () => {{ {TWIN} }} }}\n");
    confirm(
        "library macro whose local namesake is compiled out",
        true,
        reading(
            &[
                ("tests/t.rs", &imported),
                ("tests/win/mod.rs", &shim),
                (
                    "src/lib.rs",
                    "pub fn scale(n: u32) -> u32 { n * 3 }\n#[macro_export]\nmacro_rules! setup { () => {}; }\n",
                ),
            ],
            "src/lib.rs",
        )?,
    )?;
    // A definition that is not in scope at the call is not the macro
    // called: the mount comes after the call, or carries no
    // `#[macro_use]`, and the call is the standard library's.
    let local_thread_local =
        format!("macro_rules! thread_local {{ ($($t:tt)*) => {{ {TWIN} }} }}\n");
    for (case, wanted, imports) in [
        (
            "definition mounted after the call",
            true,
            "use fx::*;\nthread_local! { static TL: u32 = 0; }\n#[macro_use]\nmod common;\n",
        ),
        (
            "definition mounted without macro_use",
            true,
            "use fx::*;\nmod common;\nthread_local! { static TL: u32 = 0; }\n",
        ),
        (
            "definition mounted before the call",
            false,
            "use fx::*;\n#[macro_use]\nmod common;\nthread_local! { static TL: u32 = 0; }\n",
        ),
    ] {
        let test = with_test(imports);
        confirm(
            case,
            wanted,
            reading(
                &[
                    ("tests/t.rs", &test),
                    ("tests/common/mod.rs", &local_thread_local),
                ],
                "src/lib.rs",
            )?,
        )?;
    }
    // One helper file in two targets: only the first brings a local
    // definition into scope, so the call in the second is the standard
    // library's and its test reaches the function.
    let shared = with_test("use fx::*;\nthread_local! { static TL: u32 = 0; }\n");
    confirm(
        "helper file two targets mount under different macros",
        true,
        reading(
            &[
                (
                    "tests/a.rs",
                    "#[macro_use]\n#[path = \"dt.rs\"]\nmod defs;\nmod common;\n",
                ),
                ("tests/dt.rs", &local_thread_local),
                ("tests/b.rs", "mod common;\n"),
                ("tests/common/mod.rs", &shared),
            ],
            "src/lib.rs",
        )?,
    )?;
    // The helper file is also a target of its own.
    confirm(
        "helper file that is its own target too",
        true,
        reading(
            &[
                ("tests/a.rs", "#[macro_use]\nmod defs;\nmod util;\n"),
                ("tests/defs/mod.rs", &local_thread_local),
                ("tests/util.rs", &shared),
            ],
            "src/lib.rs",
        )?,
    )?;
    // The pasted file defines the macro it calls.
    let pastes_own = with_test("use fx::*;\n#[macro_use]\nmod d;\ninclude!(\"own.in\");\n");
    let outer_twin = format!("macro_rules! m {{ () => {{ {TWIN} }} }}\n");
    for (case, wanted, own) in [
        (
            "pasted file with its own definition of the macro",
            true,
            "macro_rules! m { () => { pub fn helper() -> u32 { 1 } } }\nm!();\n",
        ),
        ("pasted file that calls the mounted macro", false, "m!();\n"),
    ] {
        confirm(
            case,
            wanted,
            reading(
                &[
                    ("tests/t/main.rs", &pastes_own),
                    ("tests/t/d.rs", &outer_twin),
                    ("tests/t/own.in", own),
                ],
                "src/lib.rs",
            )?,
        )?;
    }
    let by_raw_path = "use fx::*;\ninclude!(\"tw.in\");\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n    assert_eq!(fx::r#scale(2), 10);\n}\n";
    confirm(
        "test that also names the function by its raw path",
        true,
        reading(
            &[("tests/t.rs", by_raw_path), ("tests/tw.in", TWIN)],
            "src/lib.rs",
        )?,
    )?;
    // The same test also calls the function by path.
    let by_path = "use fx::*;\ninclude!(\"tw.in\");\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n    assert_eq!(fx::scale(2), 10);\n}\n";
    confirm(
        "test that also names the function by path",
        true,
        reading(
            &[("tests/t.rs", by_path), ("tests/tw.in", TWIN)],
            "src/lib.rs",
        )?,
    )?;
    let chained = with_test("use fx::*;\n#[macro_use]\nmod a;\n#[macro_use]\nmod b;\nouter!();\n");
    let inner_twin = format!("macro_rules! inner {{ () => {{ {TWIN} }} }}\n");
    let inner_in_fn =
        format!("macro_rules! inner {{ () => {{ pub fn holder() {{ {TWIN} }} }} }}\n");
    let inner_two_arms = format!(
        "macro_rules! inner {{ () => {{ pub fn helper() {{}} }}; (twin) => {{ {TWIN} }} }}\n"
    );
    for (case, wanted, inner) in [
        (
            "macro chain that declares the name",
            false,
            inner_twin.as_str(),
        ),
        (
            "macro that declares the name inside a function",
            true,
            inner_in_fn.as_str(),
        ),
        (
            "macro with a second arm that declares the name",
            true,
            inner_two_arms.as_str(),
        ),
        (
            "macro that declares a helper",
            true,
            "macro_rules! inner { () => { pub fn helper() {} } }\n",
        ),
    ] {
        confirm(
            case,
            wanted,
            reading(
                &[
                    ("tests/t/main.rs", &chained),
                    (
                        "tests/t/a.rs",
                        "macro_rules! outer { () => { inner!(); } }\n",
                    ),
                    ("tests/t/b.rs", inner),
                ],
                "src/lib.rs",
            )?,
        )?;
    }
    Ok(())
}
