#![cfg(not(ripr_lib_test_skip = "lsp"))]
//! #4001: the TypeScript repair hover's verify and receipt commands name the
//! selected workspace root, and one that cannot be bound is withheld.

use super::finding_hover_response_among;
use crate::domain::Finding;
use crate::output::typescript_packet_projection::tests::complete_finding;
use std::path::Path;
#[cfg(not(windows))]
use std::path::PathBuf;
use tower_lsp_server::ls_types::HoverContents;

const SECTION: &str = "## Repair instructions (TypeScript preview, advisory)";
const WITHHELD: &str = "not shown: the recorded command cannot be bound to this workspace root";

fn finding(verify: &str, package_root: &str) -> Finding {
    let mut finding = complete_finding();
    for line in &mut finding.evidence {
        if line.starts_with("typescript_verify_command: ") {
            *line = format!("typescript_verify_command: {verify}");
        } else if line.starts_with("typescript_package_root: ") {
            *line = format!("typescript_package_root: {package_root}");
        }
    }
    finding
}

/// The section's `Verify: ` and `Receipt: ` values from the production hover.
fn commands(root: &Path, finding: &Finding) -> Result<(String, String), String> {
    let diagnostic = crate::lsp::diagnostics::diagnostic_for_finding(root, finding);
    let HoverContents::Markup(markup) =
        finding_hover_response_among(root, finding, &diagnostic, &[]).contents
    else {
        return Err("expected markup hover".to_string());
    };
    let (_, section) = markup
        .value
        .split_once(SECTION)
        .ok_or_else(|| format!("missing repair section in:\n{}", markup.value))?;
    let line = |label: &str| {
        section
            .lines()
            .find_map(|line| line.strip_prefix(label))
            .map(ToOwned::to_owned)
            .ok_or_else(|| format!("missing {label:?} in:\n{section}"))
    };
    Ok((line("Verify: ")?, line("Receipt: ")?))
}

fn bound(root: &Path) -> String {
    crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ))
}

#[test]
fn portable_root_names_the_workspace_and_follows_a_relocated_one() -> Result<(), String> {
    let finding = finding("ripr agent verify --root . --json", ".");
    // The second root needs shell quoting where the first does not.
    for root in [Path::new("/workspace"), Path::new("/relocated checkout")] {
        let (verify, receipt) = commands(root, &finding)?;
        assert_eq!(
            verify,
            format!("`ripr agent verify --root {} --json`", bound(root))
        );
        // The receipt records the verify command as quoted data; it carries
        // no root of its own, so the shared binder leaves it as recorded.
        assert!(
            receipt.starts_with("`ripr receipt write --gap "),
            "{receipt}"
        );
        assert!(
            receipt.contains("--verify-command 'ripr agent verify --root . --json'"),
            "{receipt}"
        );
    }
    Ok(())
}

#[test]
fn producer_test_runner_command_stays_as_recorded() -> Result<(), String> {
    let runner = "npx --no-install jest --coverage=false tests/discount.test.ts";
    let (verify, receipt) = commands(Path::new("/workspace"), &finding(runner, "."))?;
    assert_eq!(verify, format!("`{runner}`"));
    assert!(
        receipt.contains(&format!("--verify-command '{runner}'")),
        "{receipt}"
    );
    Ok(())
}

/// A test path that needs quotes, such as a Next.js route folder, is quoted
/// again inside the receipt; the receipt stays shown.
#[cfg(not(windows))]
#[test]
fn a_quoted_test_path_keeps_both_commands() -> Result<(), String> {
    let workspace = Workspace::new("ts-quoted")?;
    for path in [
        "src/[id]/m.test.ts",
        "src/(app)/page.test.ts",
        "tests/my mod.test.ts",
    ] {
        let runner = format!("npx --no-install jest --coverage=false '{path}'");
        for package in [".", "packages/pricing"] {
            let (verify, receipt) = commands(&workspace.0, &finding(&runner, package))?;
            assert!(verify.contains(&runner), "{package}: {verify}");
            assert!(
                receipt.contains("ripr receipt write --gap "),
                "{package}: {receipt}"
            );
            assert!(receipt.contains(path), "{package}: {receipt}");
        }
    }
    Ok(())
}

#[test]
fn unsafe_verify_command_withholds_both_commands() -> Result<(), String> {
    let finding = finding("ripr agent verify --root . --json; echo injected", ".");
    let (verify, receipt) = commands(Path::new("/workspace"), &finding)?;
    assert_eq!((verify.as_str(), receipt.as_str()), (WITHHELD, WITHHELD));
    Ok(())
}

#[test]
fn foreign_root_verify_command_withholds_both_commands() -> Result<(), String> {
    // The payload check refuses the first two; `sub` stays inside the
    // workspace, so only the binder's root check refuses it.
    for foreign in ["../elsewhere", "/elsewhere", "sub"] {
        let command = format!("ripr agent verify --root {foreign} --json");
        let (verify, receipt) = commands(Path::new("/workspace"), &finding(&command, "."))?;
        assert_eq!(
            (verify.as_str(), receipt.as_str()),
            (WITHHELD, WITHHELD),
            "{foreign}"
        );
    }
    Ok(())
}

/// The scratch workspace both `#[cfg(not(windows))]` tests above and below
/// build their hover in. It is compiled only where they are, so native Windows
/// Clippy (`--all-targets -- -D warnings`) does not read it as dead code
/// (#19665; the Windows-only class is #5427).
#[cfg(not(windows))]
struct Workspace(PathBuf);

#[cfg(not(windows))]
impl Workspace {
    fn new(label: &str) -> Result<Self, String> {
        let root = super::seam_hover_tests::unique_hover_root(label)?;
        std::fs::create_dir_all(root.join("packages/pricing"))
            .map_err(|err| format!("create {}: {err}", root.display()))?;
        Ok(Self(root))
    }
}

#[cfg(not(windows))]
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// #18019 keeps the root-relative route on Windows, so the nested `cd` form
/// exists on Unix only.
#[cfg(not(windows))]
#[test]
fn nested_package_verify_names_the_package_directory_under_the_root() -> Result<(), String> {
    let workspace = Workspace::new("ts-nested")?;
    let runner = "npx --no-install jest --coverage=false tests/discount.test.ts";
    let nested = finding(runner, "packages/pricing");
    let (verify, receipt) = commands(&workspace.0, &nested)?;
    let directory = workspace
        .0
        .join("packages/pricing")
        .canonicalize()
        .map_err(|err| err.to_string())?;
    assert_eq!(
        verify,
        format!("`(cd -P -- {} && {runner})`", bound(&directory))
    );
    assert!(
        receipt.contains(&format!(
            "--verify-command '(cd -- packages/pricing && {runner})'"
        )),
        "{receipt}"
    );

    // The wrapper's own `&&` must not excuse an unsafe command inside it, and
    // a directory that is not in the workspace binds nothing.
    for withheld in [
        finding(
            "npx --no-install jest a.test.ts && echo injected",
            "packages/pricing",
        ),
        finding(runner, "packages/absent"),
    ] {
        let (verify, receipt) = commands(&workspace.0, &withheld)?;
        assert_eq!((verify.as_str(), receipt.as_str()), (WITHHELD, WITHHELD));
    }
    Ok(())
}
