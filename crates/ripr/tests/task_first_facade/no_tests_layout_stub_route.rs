//! #15279 item 2: a package with no `tests/` directory and no inline test
//! module used to answer `ripr repair <id>` with "run `ripr pilot`", which
//! lists no route either. The refusal names the stub command that works.

use super::{Fixture, git_commit, init_repo, run_git, run_ripr, stderr_text, stdout_text};

const CARGO_TOML: &str =
    "[package]\nname = \"no_tests_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
const BASE: &str = "pub fn discount(total: u32) -> u32 {\n    if total > 100 {\n        10\n    } else {\n        0\n    }\n}\n";

fn fixture(label: &str) -> Result<Fixture, String> {
    let fixture = Fixture::dir(label)?;
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("Cargo.toml"), CARGO_TOML).map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), BASE).map_err(|e| e.to_string())?;
    init_repo(root)?;
    run_git(root, &["add", "Cargo.toml", "src"])?;
    git_commit(root, "base")?;
    let changed = BASE.replacen("total > 100", "total >= 100", 1);
    assert_ne!(changed, BASE, "the fixture edit must apply");
    std::fs::write(root.join("src/lib.rs"), changed).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src"])?;
    git_commit(root, "discount from 100")?;
    Ok(fixture)
}

#[test]
fn repair_on_a_package_without_tests_names_the_stub_route_that_works() -> Result<(), String> {
    let fixture = fixture("no-tests-layout-stub-route")?;
    let root_arg = fixture.root.to_string_lossy().into_owned();
    let check = run_ripr(
        &fixture.root,
        &[
            "check", "--root", &root_arg, "--base", "HEAD~1", "--quiet", "--format", "agent",
        ],
    )?;
    let stdout = stdout_text(&check);
    let id = stdout
        .lines()
        .filter(|line| line.contains("|total >= 100|"))
        .find_map(|line| line.split('|').find_map(|field| field.strip_prefix("id=")))
        .ok_or_else(|| format!("check must print the changed comparison:\n{stdout}"))?;

    let repair = run_ripr(&fixture.root, &["repair", id, "--root", &root_arg])?;
    let stderr = stderr_text(&repair);
    // The fixture is in the intended state: this is the layout refusal.
    assert!(
        stderr.contains("package has no established tests/ layout")
            && stderr.contains("seam_not_repair_eligible"),
        "expected the no-tests-layout refusal:\n{stderr}"
    );
    let command = stderr
        .split('`')
        .find(|span| span.starts_with("ripr agent stub "))
        .ok_or_else(|| format!("the refusal must name the stub route:\n{stderr}"))?;
    assert!(
        !stderr.contains("the file has no test module yet"),
        "the no-module note belongs to the no-module refusal only:\n{stderr}"
    );

    // The named command runs as printed (the fixture path needs no quoting
    // beyond the quotes the printer may add).
    let args: Vec<&str> = command
        .split_whitespace()
        .skip(1)
        .map(|arg| arg.trim_matches('\''))
        .collect();
    let stubbed = run_ripr(&fixture.root, &args)?;
    let skeleton = stdout_text(&stubbed);
    assert!(
        stubbed.status.success() && skeleton.contains("assert_eq!(discount(total), expected);"),
        "`{command}` must produce a skeleton:\n{skeleton}\n{}",
        stderr_text(&stubbed)
    );
    Ok(())
}
