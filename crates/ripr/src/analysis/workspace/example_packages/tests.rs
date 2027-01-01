use super::{another_file_mounts, may_hold_a_test, only_untested_demos_use, rust_file_names};
use std::path::{Path, PathBuf};

#[test]
fn only_what_may_declare_a_test_counts() {
    for text in [
        "#[test]\nfn a() {}",
        "#[tokio::test]\nasync fn a() {}",
        "#[cfg(test)]\nmod checks;",
        "#[cfg(all(\n    unix, not(test)))]",
        "mod tests;",
        "proptest! {}",
        "quickcheck::quickcheck! {}",
        "/// ```\n/// a();\n/// ```",
        "/// ~~~\n/// a();\n/// ~~~",
        "#![doc = include_str!(\"../README.md\")]",
        "#[\n    test\n]\nfn a() {}",
        "# [test]\nfn a() {}",
    ] {
        assert!(may_hold_a_test(text), "{text}");
    }
    for text in [
        "fn main() { latest(); }",
        "let tested = test != 1;",
        "// a test program",
        "Surprise test!\",",
    ] {
        assert!(!may_hold_a_test(text), "{text}");
    }
}

fn used_only_inside(outside: &str, other_is_tested: bool) -> Result<bool, String> {
    let manifests = vec![
        (
            PathBuf::from("crates/app"),
            outside.parse().map_err(|error| format!("{error}"))?,
        ),
        (
            PathBuf::from("examples/other"),
            "[package]\nname = \"other\"\n[dependencies]\ndemo = { path = \"../demo\" }\n"
                .parse()
                .map_err(|error| format!("{error}"))?,
        ),
    ];
    Ok(only_untested_demos_use(
        &manifests,
        Path::new("examples"),
        Path::new("examples/demo"),
        |demo| !(other_is_tested && demo == Path::new("examples/other")),
    ))
}

#[test]
fn a_manifest_outside_the_folder_must_exist_and_leave_the_demo_alone() -> Result<(), String> {
    let package = "[package]\nname = \"app\"\n";
    assert!(used_only_inside(package, false)?);
    assert!(used_only_inside(
        &format!("{package}[dependencies]\nnear = {{ path = \"../../examples/demo-kit\" }}\n"),
        false
    )?);
    // The other demo depends on this one.
    assert!(!used_only_inside(package, true)?);
    for used in [
        "[dev-dependencies]\ndemo = { path = \"../../examples/demo\" }\n",
        "[target.'cfg(unix)'.dependencies]\ndemo = { path = \"../../examples/demo\" }\n",
        "[[test]]\nname = \"demo\"\npath = \"../../examples/demo/src/main.rs\"\n",
        "[dependencies]\ndemo = { path = \"/work/examples/demo\" }\n",
    ] {
        assert!(
            !used_only_inside(&format!("{package}{used}"), false)?,
            "{used}"
        );
    }
    assert!(!used_only_inside("[workspace]\nmembers = []\n", false)?);
    Ok(())
}

#[test]
fn a_source_that_mounts_a_file_of_the_demo_is_found() {
    let mounts = |file: &str, text: &str| {
        let named: Vec<_> = rust_file_names(text)
            .map(|name| (PathBuf::from(file), name))
            .collect();
        another_file_mounts(&named, Path::new("examples/demo"))
    };
    for text in [
        "#[path = \"../../examples/demo/src/list.rs\"]\nmod list;",
        "include!(\"../demo/src/list.rs\");",
        "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/examples/demo/build.rs\"));",
    ] {
        assert!(mounts("tests/a.rs", text), "{text}");
        assert!(!mounts("examples/demo/src/main.rs", text), "{text}");
    }
    for text in [
        "// see examples/demo/src/list.rs",
        "let page = \"examples/demo/index.html\";",
        "#[path = \"../demo-kit/src/list.rs\"]\nmod list;",
    ] {
        assert!(!mounts("tests/a.rs", text), "{text}");
    }
}
