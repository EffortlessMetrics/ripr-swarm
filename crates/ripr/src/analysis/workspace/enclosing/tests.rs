#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]

use super::*;

fn lists(workspace: &str, member: &str) -> Result<bool, String> {
    let table = workspace
        .parse::<toml::Table>()
        .map_err(|error| error.to_string())?;
    Ok(lists_member(&table, Path::new(member)))
}

#[test]
fn a_member_is_one_the_manifest_lists_and_does_not_exclude() -> Result<(), String> {
    for (workspace, member, expected) in [
        (r#"members = ["crates/*"]"#, "crates/core", true),
        (r#"members = ["./crates/core/"]"#, "crates/core", true),
        // A nested directory, a sibling prefix and an unlisted path.
        (r#"members = ["crates/*"]"#, "crates/core/src", false),
        (r#"members = ["crates/core"]"#, "crates/core-x", false),
        (r#"members = ["tools"]"#, "fixtures/input", false),
        // Excluded, also through a parent directory.
        (
            "members = [\"crates/*\"]\nexclude = [\"crates/fuzz\"]",
            "crates/fuzz",
            false,
        ),
        (
            "members = [\"crates/*\"]\nexclude = [\"crates\"]",
            "crates/core",
            false,
        ),
        (
            "members = [\"crates/*\"]\nexclude = [\"crates/co\"]",
            "crates/core",
            true,
        ),
        // A pattern the matcher does not read claims nothing.
        (r#"members = ["**"]"#, "crates/core", false),
        ("", "crates/core", false),
    ] {
        if lists(workspace, member)? != expected {
            return Err(format!("{workspace} / {member}: expected {expected}"));
        }
    }
    Ok(())
}
