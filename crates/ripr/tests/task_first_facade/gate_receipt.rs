use super::{
    FIXTURE_BOUNDARY_TEST, FIXTURE_SEAM, Fixture, SECOND_SEAM, assert_exit, git_commit, run_git,
    run_ripr, stderr_text,
};
use sha2::{Digest, Sha256};

#[test]
fn post_repair_receipt_recovers_guidance_for_the_remaining_gap() -> Result<(), String> {
    let fixture = Fixture::two_seam("gate-receipt")?;
    let root = &fixture.root;
    // The committed shipping change leaves a candidate even after the pricing repair.
    let lib = root.join("src/lib.rs");
    let source = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
    std::fs::write(&lib, source.replace("items >=", "items >")).map_err(|e| e.to_string())?;
    run_git(root, &["add", "src/lib.rs"])?;
    git_commit(root, "change the shipping boundary")?;

    assert_exit(&run_ripr(root, &["repair", FIXTURE_SEAM])?, 0, "repair");
    let pricing = root.join("tests/pricing.rs");
    let tests = std::fs::read_to_string(&pricing).map_err(|e| e.to_string())?;
    std::fs::write(pricing, format!("{tests}{FIXTURE_BOUNDARY_TEST}"))
        .map_err(|e| e.to_string())?;
    assert_exit(&run_ripr(root, &["continue"])?, 0, "continue");

    let receipt = "target/ripr/reports/agent-receipt.json";
    let receipt_bytes = std::fs::read(root.join(receipt)).map_err(|e| e.to_string())?;
    let repair: serde_json::Value =
        serde_json::from_slice(&receipt_bytes).map_err(|e| e.to_string())?;
    assert_eq!(repair["repair_attempt"]["seam_id"], FIXTURE_SEAM);
    let refused = run_ripr(root, &["gate", "evaluate", "--agent-receipt", receipt])?;
    assert_exit(&refused, 2, "receipt alone");
    let message = stderr_text(&refused);
    let guidance = "target/ripr/review/comments.json";
    assert!(
        message.contains("--agent-receipt") && message.contains("attach evidence"),
        "{message}"
    );
    assert!(message.contains("--gap-ledger"), "{message}");
    assert!(
        message.contains("`ripr gate check --base <rev>`"),
        "{message}"
    );
    assert!(
        message.contains(&format!("`--pr-guidance {guidance}`")),
        "{message}"
    );
    let decision = root.join("target/ripr/reports/gate-decision.json");
    assert!(!decision.exists() && !root.join(guidance).exists());

    // Substitute the fixture's base revision in the advertised producer.
    let check = run_ripr(root, &["gate", "check", "--base", "HEAD~1"])?;
    assert_exit(&check, 3, "gate check with one remaining blocking gap");
    let guidance_bytes = std::fs::read(root.join(guidance)).map_err(|e| e.to_string())?;
    let evaluated = run_ripr(
        root,
        &[
            "gate",
            "evaluate",
            "--pr-guidance",
            guidance,
            "--agent-receipt",
            receipt,
        ],
    )?;
    assert_exit(&evaluated, 0, "evaluate with guidance and receipt");
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(decision).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    // The repair is still uncommitted, so the guidance was read from files that
    // are not its head commit. That is the only warning (#19107).
    let warnings = report["warnings"].as_array().ok_or("warnings array")?;
    assert_eq!(warnings.len(), 1, "{report}");
    assert!(
        warnings[0]
            .as_str()
            .is_some_and(|warning| warning.starts_with("worktree_differs_from_head: ")),
        "{report}"
    );
    assert_eq!(report["summary"]["evaluated"], 1, "{report}");
    assert_eq!(report["status"], "advisory");
    assert_eq!(report["decisions"][0]["decision"], "advisory");
    assert_eq!(report["decisions"][0]["source"], "pr_guidance");
    assert_eq!(report["decisions"][0]["seam_id"], SECOND_SEAM);
    for (name, bytes) in [
        ("pr_guidance", guidance_bytes),
        ("agent_receipt", receipt_bytes),
    ] {
        assert_eq!(
            report["subject"]["inputs"][name]["content_hash"],
            format!("sha256:{:x}", Sha256::digest(bytes))
        );
    }
    Ok(())
}
