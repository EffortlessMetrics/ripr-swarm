//! End-to-end witness for #16078: a call spelled through another crate
//! (`pricing::discount(..)`, `std::thread::sleep(..)`) runs that crate's
//! function, so it is not a call of a same-named workspace function. Every
//! spelling the files do not settle keeps the name-only relation.

use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const ROOT_TOML: &str = "[workspace]\nmembers = [\"wscore\", \"app\"]\nresolver = \"2\"\n";
const CORE_TOML: &str = "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const CORE_LIB: &str = "pub fn discount(price: u32) -> u32 {\n    price + 2\n}\n\n\
     pub fn total(price: u32) -> u32 {\n    if price > 100 { discount(price) } else { price }\n}\n";
const APP_DEPENDENCIES: &str = "wscore = { path = \"../wscore\" }\npricing = \"1\"\n";

fn app_toml(dependencies: &str) -> String {
    format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependencies}"
    )
}

/// `t1` in `app/tests/t.rs` with `body`, under the `uses` lines.
fn app_test(uses: &str, body: &str) -> String {
    format!("{uses}#[test]\nfn t1() {{\n{body}}}\n")
}

/// Names of the tests related to the `return_value` finding on the line of
/// `changed` holding `+ 2` (it was `+ 1`). `files` are workspace-relative.
fn related(files: &[(&str, &str)], changed: &str) -> Result<Vec<String>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-foreign-crate-call-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {parent:?}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    let mut source = None;
    for (path, text) in files {
        write(path, text)?;
        if *path == changed {
            source = Some(*text);
        }
    }
    let source = source.ok_or_else(|| format!("fixture has no `{changed}`"))?;
    let lines = source.lines().collect::<Vec<_>>();
    let at = lines
        .iter()
        .position(|line| line.contains("+ 2"))
        .ok_or_else(|| "fixture lost `+ 2`".to_string())?;
    let mut body = String::new();
    for (number, line) in lines.iter().enumerate() {
        if number == at {
            body.push_str(&format!("-{}\n+{line}\n", line.replace("+ 2", "+ 1")));
        } else {
            body.push_str(&format!(" {line}\n"));
        }
    }
    write(
        "diff.patch",
        &format!(
            "diff --git a/{changed} b/{changed}\nindex 0000000..1111111 100644\n--- a/{changed}\n+++ b/{changed}\n@@ -1,{count} +1,{count} @@\n{body}",
            count = lines.len(),
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    let findings = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == at + 1)
        .collect::<Vec<Finding>>();
    let finding = findings
        .iter()
        .find(|finding| finding.probe.family.as_str() == "return_value")
        .ok_or_else(|| format!("no return_value finding on the changed line: {findings:?}"))?;
    let mut names = finding
        .related_tests
        .iter()
        .map(|test| test.name.clone())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    Ok(names)
}

/// The two-package workspace with `test` as `app/tests/t.rs`.
fn across_packages(root: &str, dependencies: &str, test: &str) -> Result<Vec<String>, String> {
    related(
        &[
            ("Cargo.toml", root),
            ("wscore/Cargo.toml", CORE_TOML),
            ("wscore/src/lib.rs", CORE_LIB),
            ("app/Cargo.toml", &app_toml(dependencies)),
            ("app/src/lib.rs", ""),
            ("app/tests/t.rs", test),
        ],
        "wscore/src/lib.rs",
    )
}

fn t1() -> Vec<String> {
    vec!["t1".to_string()]
}

#[test]
fn a_call_through_another_crate_is_not_a_call_of_the_workspace_function() -> Result<(), String> {
    let cases = [
        (
            "a registry dependency's path",
            app_test("", "    assert!(pricing::discount(5) > 0);\n"),
        ),
        (
            "an import from a registry dependency",
            app_test(
                "use pricing::discount;\n\n",
                "    assert!(discount(5) > 0);\n",
            ),
        ),
        (
            "an import from a registry dependency inside the body",
            app_test(
                "",
                "    use pricing::discount;\n    assert!(discount(5) > 0);\n",
            ),
        ),
        (
            "an attributed import from a registry dependency inside the body",
            app_test(
                "",
                "    #[rustfmt::skip]\n    use pricing::discount;\n    assert!(discount(5) > 0);\n",
            ),
        ),
        (
            "a grouped import from a registry dependency inside the body",
            app_test(
                "",
                "    use pricing::{discount, tax};\n    assert!(discount(tax(5)) > 0);\n",
            ),
        ),
        (
            "a renamed import from a registry dependency beside its path call",
            app_test(
                "",
                "    use pricing::discount as cut;\n    assert!(cut(5) > pricing::discount(5));\n",
            ),
        ),
        (
            "a std path",
            app_test("", "    assert!(std::cmp::discount(5) > 0);\n"),
        ),
        (
            "a module imported from std",
            app_test("use std::cmp;\n\n", "    assert!(cmp::discount(5) > 0);\n"),
        ),
        (
            "an extern-prelude path",
            app_test("", "    assert!(::pricing::discount(5) > 0);\n"),
        ),
        (
            "an extern-prelude std path",
            app_test("", "    assert!(::std::cmp::discount(5) > 0);\n"),
        ),
        (
            "an extern-prelude import from a registry dependency",
            app_test(
                "use ::pricing::discount;\n\n",
                "    assert!(discount(5) > 0);\n",
            ),
        ),
        (
            "an extern-prelude import of a registry module",
            app_test(
                "use ::pricing::rates;\n\n",
                "    assert!(rates::discount(5) > 0);\n",
            ),
        ),
        (
            "an extern-prelude import inside the body beside its path call",
            app_test(
                "",
                "    use ::pricing::discount as cut;\n    assert!(cut(5) > pricing::discount(5));\n",
            ),
        ),
        (
            "an extern-prelude path past a module named like the dependency",
            app_test(
                "mod pricing {\n    pub use wscore::discount;\n}\n\n",
                "    assert!(::pricing::discount(5) > 0);\n",
            ),
        ),
        (
            "a core path with the owner only quoted",
            app_test(
                "",
                "    assert!(core::cmp::discount(5) > 0);\n    let _ = stringify!(wscore::discount(5));\n",
            ),
        ),
    ];
    let mut kept = Vec::new();
    for (case, test) in &cases {
        let related = across_packages(ROOT_TOML, APP_DEPENDENCIES, test)
            .map_err(|error| format!("{case}: {error}"))?;
        if !related.is_empty() {
            kept.push((*case, related));
        }
    }
    assert_eq!(kept, Vec::new());
    Ok(())
}

/// Controls: the same test keeps its relation wherever the call may still
/// be the workspace function.
#[test]
fn a_call_that_may_be_the_workspace_function_keeps_its_relation() -> Result<(), String> {
    let through_pricing = app_test("", "    assert!(pricing::discount(5) > 0);\n");
    let unrelated_patch =
        format!("{ROOT_TOML}\n[patch.crates-io]\ninner = {{ path = \"wscore\" }}\n");
    let patched = format!("{ROOT_TOML}\n[patch.crates-io]\npricing = {{ path = \"wscore\" }}\n");
    let cases = [
        (
            "the owner's own crate name",
            ROOT_TOML,
            APP_DEPENDENCIES,
            app_test("", "    assert!(wscore::discount(5) > 0);\n"),
        ),
        (
            "an import from the owner's crate",
            ROOT_TOML,
            APP_DEPENDENCIES,
            app_test(
                "use wscore::discount;\n\n",
                "    assert!(discount(5) > 0);\n",
            ),
        ),
        (
            "one call through each crate",
            ROOT_TOML,
            APP_DEPENDENCIES,
            app_test(
                "",
                "    assert!(pricing::discount(5) > 0);\n    assert!(wscore::discount(6) > 0);\n",
            ),
        ),
        (
            "the name is a path dependency on the owner",
            ROOT_TOML,
            "pricing = { path = \"../wscore\", package = \"wscore\" }\n",
            through_pricing.clone(),
        ),
        (
            "a patch redirects the registry name",
            patched.as_str(),
            APP_DEPENDENCIES,
            through_pricing.clone(),
        ),
        (
            "a glob may bind the first segment",
            ROOT_TOML,
            APP_DEPENDENCIES,
            app_test(
                "use wscore::*;\n\n",
                "    assert!(pricing::discount(5) > 0);\n",
            ),
        ),
        (
            "a renamed import is not read",
            ROOT_TOML,
            APP_DEPENDENCIES,
            app_test(
                "use wscore as pricing;\n\n",
                "    assert!(pricing::discount(5) > 0);\n",
            ),
        ),
        (
            "a patch redirects the package a renamed entry names",
            patched.as_str(),
            "wscore = { path = \"../wscore\" }\nrates = { package = \"pricing\", version = \"1\" }\n",
            app_test("", "    assert!(rates::discount(5) > 0);\n"),
        ),
        (
            "a path dependency takes a sysroot crate's name",
            ROOT_TOML,
            "alloc = { path = \"../wscore\", package = \"wscore\" }\n",
            app_test("", "    assert!(alloc::discount(5) > 0);\n"),
        ),
        (
            "only the build script sees the registry name",
            ROOT_TOML,
            "wscore = { path = \"../wscore\" }\n\n[build-dependencies]\npricing = \"1\"\n",
            through_pricing.clone(),
        ),
        (
            "a patch of another package, which the registry crate may re-export",
            unrelated_patch.as_str(),
            APP_DEPENDENCIES,
            through_pricing.clone(),
        ),
        (
            "a bare call no import binds",
            ROOT_TOML,
            APP_DEPENDENCIES,
            app_test("use wscore::*;\n\n", "    assert!(discount(5) > 0);\n"),
        ),
        (
            "an extern-prelude path through the owner's crate",
            ROOT_TOML,
            APP_DEPENDENCIES,
            app_test("", "    assert!(::wscore::discount(5) > 0);\n"),
        ),
        (
            "an extern-prelude path through a path dependency on the owner",
            ROOT_TOML,
            "pricing = { path = \"../wscore\", package = \"wscore\" }\n",
            app_test("", "    assert!(::pricing::discount(5) > 0);\n"),
        ),
        (
            "an extern crate alias takes the dependency's name",
            ROOT_TOML,
            APP_DEPENDENCIES,
            app_test(
                "extern crate wscore as pricing;\n\n",
                "    assert!(::pricing::discount(5) > 0);\n",
            ),
        ),
    ];
    let mut dropped = Vec::new();
    for (case, root, dependencies, test) in &cases {
        let related = across_packages(root, dependencies, test)
            .map_err(|error| format!("{case}: {error}"))?;
        if related != t1() {
            dropped.push((*case, related));
        }
    }
    assert_eq!(dropped, Vec::new());
    Ok(())
}

/// A test that reaches the function through the public `total` in front of
/// it keeps that relation whether or not it also calls a namesake of
/// another crate.
#[test]
fn a_namesake_call_takes_no_other_relation_away() -> Result<(), String> {
    for namesake in ["", "    let _ = pricing::discount(1);\n"] {
        let test = app_test(
            "",
            &format!("{namesake}    assert_eq!(solo::total(200), 202);\n"),
        );
        let related = related(
            &[
                (
                    "Cargo.toml",
                    "[package]\nname = \"solo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\npricing = \"1\"\n\n[workspace]\n",
                ),
                ("src/lib.rs", CORE_LIB),
                ("tests/t.rs", &test),
            ],
            "src/lib.rs",
        )?;
        assert_eq!(
            related,
            t1(),
            "`solo::total` reaches the function (namesake call: {})",
            !namesake.is_empty()
        );
    }
    Ok(())
}

/// A test that takes the function by reference and calls it through the
/// binding runs it, whatever namesake of another crate it also calls.
#[test]
fn a_reference_to_the_function_keeps_its_relation_beside_a_namesake_call() -> Result<(), String> {
    let mut readings = Vec::new();
    for namesake in ["", "    assert!(pricing::discount(5) > 0);\n"] {
        let test = app_test(
            "",
            &format!("    let f = wscore::discount;\n    assert_eq!(f(1), 3);\n{namesake}"),
        );
        readings.push(across_packages(ROOT_TOML, APP_DEPENDENCIES, &test)?);
    }
    assert_eq!(readings, vec![t1(), t1()]);
    Ok(())
}

/// A `use` inside the body that may bind the workspace function is still a
/// mention of it: the test keeps its relation beside a namesake call.
#[test]
fn a_body_use_that_may_bind_the_function_keeps_its_relation() -> Result<(), String> {
    let cases = [
        (
            "the function renamed by a body import",
            "    use wscore::discount as cut;\n    assert_eq!(cut(1), 3);\n    assert!(pricing::discount(5) > 0);\n",
        ),
        (
            "the function renamed by an attributed body import",
            "    #[rustfmt::skip]\n    use wscore::discount as cut;\n    assert_eq!(cut(1), 3);\n    assert!(pricing::discount(5) > 0);\n",
        ),
        (
            "a conditional body import over a file-level import of the function",
            "    #[cfg(feature = \"external-pricing\")]\n    use pricing::discount;\n    assert_eq!(discount(1), 3);\n",
        ),
        (
            "a conditional body import compiled out under test",
            "    #[cfg(not(test))]\n    use pricing::discount;\n    assert_eq!(discount(1), 3);\n",
        ),
        (
            "a conditional body import that is never compiled",
            "    #[cfg(any())]\n    use pricing::discount;\n    assert_eq!(discount(1), 3);\n",
        ),
        (
            "a conditional attribute on the body import",
            "    #[cfg_attr(test, rustfmt::skip)]\n    use pricing::discount;\n    assert_eq!(discount(1), 3);\n",
        ),
        (
            "a conditional body import beneath another attribute",
            "    #[cfg(feature = \"external-pricing\")]\n    #[rustfmt::skip]\n    use pricing::discount;\n    assert_eq!(discount(1), 3);\n",
        ),
        (
            "the function imported in a nested block",
            "    {\n        use wscore::discount;\n        assert_eq!(discount(1), 3);\n    }\n    assert!(pricing::discount(5) > 0);\n",
        ),
        (
            "a brace-first import",
            "    use {pricing::discount as cut};\n    assert!(cut(5) > pricing::discount(5));\n",
        ),
        (
            "a module of the test file named like the dependency",
            "    mod pricing {\n        pub use wscore::discount;\n    }\n    use pricing::discount as cut;\n    assert!(cut(5) > pricing::discount(5));\n",
        ),
    ];
    let mut dropped = Vec::new();
    for (case, body) in cases {
        // The conditional imports sit over a file-level import of the
        // workspace function, which binds the call when they compile out.
        let uses = if case.starts_with("a conditional") {
            "use wscore::discount;\n\n"
        } else {
            ""
        };
        let related = across_packages(ROOT_TOML, APP_DEPENDENCIES, &app_test(uses, body))
            .map_err(|error| format!("{case}: {error}"))?;
        if related != t1() {
            dropped.push((case, related));
        }
    }
    assert_eq!(dropped, Vec::new());
    Ok(())
}

/// The same rule inside the owner's own crate: a unit test in another
/// module that calls `std::thread::sleep` does not call the crate's `sleep`.
#[test]
fn a_unit_test_calling_a_std_namesake_is_not_related() -> Result<(), String> {
    let single = |uses: &str, body: &str| {
        let other = format!(
            "pub fn total() -> u64 {{\n    7\n}}\n\n\
             #[cfg(test)]\nmod tests {{\n{uses}    #[test]\n    fn t1() {{\n{body}    }}\n}}\n"
        );
        related(
            &[
                (
                    "Cargo.toml",
                    "[package]\nname = \"solo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
                ),
                (
                    "src/lib.rs",
                    "pub mod other;\n\npub fn sleep(ticks: u64) -> u64 {\n    ticks + 2\n}\n",
                ),
                ("src/other.rs", &other),
            ],
            "src/lib.rs",
        )
    };
    let zero = "std::time::Duration::ZERO";
    for (case, uses, body) in [
        (
            "a std path",
            "",
            format!("        std::thread::sleep({zero});\n"),
        ),
        (
            "a module imported from std",
            "    use std::thread;\n",
            format!("        thread::sleep({zero});\n"),
        ),
        (
            "a std path beside a glob of the enclosing module",
            "    use super::*;\n",
            format!("        let _ = total();\n        std::thread::sleep({zero});\n"),
        ),
    ] {
        assert_eq!(single(uses, &body)?, Vec::<String>::new(), "{case}");
    }
    // A module in its own file: `use super::*;` there brings in what the
    // declaring file binds, which this file does not show.
    let out_of_line = related(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"solo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            ),
            (
                "src/lib.rs",
                "mod std {\n    pub use crate::sleep;\n}\n\n#[cfg(test)]\nmod checks;\n\npub fn sleep(ticks: u64) -> u64 {\n    ticks + 2\n}\n",
            ),
            (
                "src/checks.rs",
                "use super::*;\n\n#[test]\nfn t1() {\n    assert_eq!(std::sleep(1), 3);\n}\n",
            ),
        ],
        "src/lib.rs",
    )?;
    assert_eq!(out_of_line, t1(), "a glob of a module in another file");
    for (case, uses, body) in [
        (
            "the crate's own function",
            "",
            "        assert_eq!(crate::sleep(1), 3);\n",
        ),
        (
            "a bare call through a glob of the crate",
            "    use crate::*;\n",
            "        assert_eq!(sleep(1), 3);\n",
        ),
        (
            "a std path beside a glob that is not the enclosing module",
            "    use crate::*;\n",
            "        std::thread::sleep(std::time::Duration::ZERO);\n",
        ),
    ] {
        assert_eq!(single(uses, body)?, t1(), "{case}");
    }
    Ok(())
}

/// Edition 2015 reads a leading `::` from the crate root, where an
/// `extern crate` or a module of the test file may bind the segment, so the
/// same extern-prelude spellings keep their relation there, both on the
/// package's own edition and with no edition declared.
#[test]
fn a_leading_path_separator_under_edition_2015_keeps_its_relation() -> Result<(), String> {
    let cases = [
        (
            "a call",
            app_test("", "    assert!(::pricing::discount(5) > 0);\n"),
        ),
        (
            "an import",
            app_test(
                "use ::pricing::discount;\n\n",
                "    assert!(discount(5) > 0);\n",
            ),
        ),
    ];
    let manifests = [
        app_toml(APP_DEPENDENCIES).replace("edition = \"2021\"\n", "edition = \"2015\"\n"),
        app_toml(APP_DEPENDENCIES).replace("edition = \"2021\"\n", ""),
    ];
    let mut dropped = Vec::new();
    for manifest in &manifests {
        for (case, test) in &cases {
            let related = related(
                &[
                    ("Cargo.toml", ROOT_TOML),
                    ("wscore/Cargo.toml", CORE_TOML),
                    ("wscore/src/lib.rs", CORE_LIB),
                    ("app/Cargo.toml", manifest),
                    ("app/src/lib.rs", ""),
                    ("app/tests/t.rs", test),
                ],
                "wscore/src/lib.rs",
            )
            .map_err(|error| format!("{case}: {error}"))?;
            if related != t1() {
                dropped.push((*case, related));
            }
        }
    }
    assert_eq!(dropped, Vec::new());
    Ok(())
}

/// An edition inherited from `[workspace.package]` reads `::` as the
/// extern prelude just as the package's own edition does.
#[test]
fn an_inherited_edition_reads_the_extern_prelude() -> Result<(), String> {
    let root = format!("{ROOT_TOML}\n[workspace.package]\nedition = \"2021\"\n");
    let manifest =
        app_toml(APP_DEPENDENCIES).replace("edition = \"2021\"\n", "edition.workspace = true\n");
    let related = related(
        &[
            ("Cargo.toml", &root),
            ("wscore/Cargo.toml", CORE_TOML),
            ("wscore/src/lib.rs", CORE_LIB),
            ("app/Cargo.toml", &manifest),
            ("app/src/lib.rs", ""),
            (
                "app/tests/t.rs",
                &app_test("", "    assert!(::pricing::discount(5) > 0);\n"),
            ),
        ],
        "wscore/src/lib.rs",
    )?;
    assert_eq!(related, Vec::<String>::new());
    Ok(())
}

/// A `cfg`-gated import of another crate's function in a module may be
/// compiled out, leaving the name to the enclosing file's import of the
/// workspace function through `use super::*;`, so the test keeps its
/// relation: absolute or relative, the gated import settles nothing.
#[test]
fn a_conditional_module_import_keeps_its_relation() -> Result<(), String> {
    let mut dropped = Vec::new();
    for import in ["::pricing::discount", "pricing::discount"] {
        let test = format!(
            "use wscore::discount;\n\nmod inner {{\n    use super::*;\n    #[cfg(feature = \"foreign\")]\n    use {import};\n\n    #[test]\n    fn t1() {{\n        assert_eq!(discount(1), 3);\n    }}\n}}\n"
        );
        let related = across_packages(ROOT_TOML, APP_DEPENDENCIES, &test)?;
        if related.is_empty() {
            dropped.push(import);
        }
    }
    assert_eq!(dropped, Vec::<&str>::new());
    Ok(())
}
