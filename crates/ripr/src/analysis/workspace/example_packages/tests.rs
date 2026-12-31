use super::{may_hold_a_test, only_the_folder_uses};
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

fn used_only_inside(outside: &str) -> Result<bool, String> {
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
    Ok(only_the_folder_uses(
        &manifests,
        Path::new("examples"),
        Path::new("examples/demo"),
    ))
}

#[test]
fn a_manifest_outside_the_folder_must_exist_and_leave_the_demo_alone() -> Result<(), String> {
    let package = "[package]\nname = \"app\"\n";
    assert!(used_only_inside(package)?);
    assert!(used_only_inside(&format!(
        "{package}[dependencies]\nnear = {{ path = \"../../examples/demo-kit\" }}\n"
    ))?);
    for used in [
        "[dev-dependencies]\ndemo = { path = \"../../examples/demo\" }\n",
        "[target.'cfg(unix)'.dependencies]\ndemo = { path = \"../../examples/demo\" }\n",
        "[[test]]\nname = \"demo\"\npath = \"../../examples/demo/src/main.rs\"\n",
        "[dependencies]\ndemo = { path = \"/work/examples/demo\" }\n",
    ] {
        assert!(!used_only_inside(&format!("{package}{used}"))?, "{used}");
    }
    assert!(!used_only_inside("[workspace]\nmembers = []\n")?);
    Ok(())
}
