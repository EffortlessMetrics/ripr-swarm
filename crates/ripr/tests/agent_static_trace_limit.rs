#![cfg(feature = "lang-rust")]
//! DX audit claim: an `infection_unknown` whose missing link is a named
//! transitive Rust helper path carries the human surface's limitation-specific
//! action through check, human-full, explain and the compact agent surfaces.

use ripr::{
    CheckInput, ExposureClass, OutputFormat, check_workspace, explain_finding_with_input,
    render_check,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"tracefixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";

const SOURCE: &str = r#"fn is_bulk(qty: u32) -> bool {
    let bulk = 10 < qty;
    bulk
}

pub fn order_discount(qty: u32) -> u32 {
    if is_bulk(qty) { 5 } else { 0 }
}

pub mod flat {
    pub fn order_discount(qty: u32) -> u32 {
        qty / 2
    }

    #[cfg(test)]
    mod tests {
        use super::order_discount;

        #[test]
        fn discount_boundary() {
            assert_eq!(order_discount(10), 5);
            assert_eq!(order_discount(9), 4);
        }
    }
}
"#;

const DIFF: &str = r#"--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,4 +1,4 @@
 fn is_bulk(qty: u32) -> bool {
-    let bulk = qty >= 10;
+    let bulk = 10 < qty;
     bulk
 }
"#;

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-agent-static-trace-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let workspace = Self(root);
        workspace.write("Cargo.toml", MANIFEST)?;
        workspace.write("src/lib.rs", SOURCE)?;
        workspace.write("diff.patch", DIFF)?;
        Ok(workspace)
    }

    fn write(&self, relative: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(relative), text).map_err(|error| error.to_string())
    }

    fn input(&self) -> CheckInput {
        CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("diff.patch")),
            ..CheckInput::default()
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn flowed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn infection_unknown_static_trace_limit_shares_its_action_across_surfaces() -> Result<(), String> {
    let workspace = Workspace::new()?;
    let input = workspace.input();
    let output = check_workspace(input.clone())?;
    assert_eq!(output.findings.len(), 1, "{:#?}", output.findings);
    let finding = &output.findings[0];
    assert_eq!(finding.class, ExposureClass::InfectionUnknown);
    assert_eq!(
        finding.static_limit_kind.map(|kind| kind.as_str()),
        Some("rust_transitive_reach_unresolved")
    );
    assert!(
        finding.evidence.iter().any(|line| line.starts_with(
            "limitation_first_unresolved_edge: entry `order_discount` -> owner `is_bulk`"
        )),
        "{:#?}",
        finding.evidence
    );
    assert!(
        finding.evidence.iter().any(|line| line
            == "limitation_direct_test_route: `is_bulk` is declared in src/lib.rs, where the test `discount_boundary` already lives"),
        "{:#?}",
        finding.evidence
    );
    // The producer's raw recommendation is deliberately more cautious; the
    // shared output owner reconciles the named edge into this human-surface
    // action. Pin the action itself, not the pre-reconciliation field.
    // #18998: the reaching test lives in the owner's own file, so the action
    // names the direct-test route instead of saying tests cannot close it.
    // #21363: it opens with the sentence TypeScript and Python findings share.
    let action = "No test calls `is_bulk` directly, but `src/lib.rs` uses `order_discount`, whose code appears to lead to it. ripr cannot tell whether that test would notice this change. Read `discount_boundary` (line ";
    let route = "If it would not fail when this line is wrong, add a test that would. `is_bulk` is declared in src/lib.rs, where the test `discount_boundary` already lives: a test there that calls it directly and asserts its result is one ripr can read. This limitation does not establish a missing test";
    let shows = |text: &str| text.contains(action) && text.contains(route);

    let human = render_check(&output, &OutputFormat::Human)?;
    assert!(shows(&flowed(&human)), "{human}");
    let human_full = render_check(&output, &OutputFormat::HumanFull)?;
    assert!(shows(&flowed(&human_full)), "{human_full}");
    let agent = render_check(&output, &OutputFormat::Agent)?;
    assert!(shows(&agent), "{agent}");
    assert!(
        agent.contains("missing test; static advisory, not runtime proof"),
        "{agent}"
    );
    assert!(
        !agent.contains("the documented route is a co-located test"),
        "{agent}"
    );

    let explain = explain_finding_with_input(input.clone(), &finding.id)?;
    assert!(shows(&flowed(&explain)), "{explain}");

    let root = workspace.0.display().to_string();
    let diff = workspace.0.join("diff.patch").display().to_string();
    let agent_explain = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "explain",
            "--root",
            &root,
            "--diff",
            &diff,
            "--format",
            "agent",
            &finding.id,
        ])
        .output()
        .map_err(|error| format!("spawn ripr explain --format agent: {error}"))?;
    assert!(
        agent_explain.status.success(),
        "explain --format agent failed: {}",
        String::from_utf8_lossy(&agent_explain.stderr)
    );
    let agent_explain = String::from_utf8_lossy(&agent_explain.stdout);
    assert!(
        agent_explain.starts_with("#ripr explain agent static-advisory class=infection_unknown"),
        "{agent_explain}"
    );
    assert!(shows(&agent_explain), "{agent_explain}");
    assert!(
        agent_explain.contains("missing test; static advisory, not runtime proof"),
        "{agent_explain}"
    );
    assert!(
        !agent_explain.contains("the documented route is a co-located test"),
        "{agent_explain}"
    );
    Ok(())
}
