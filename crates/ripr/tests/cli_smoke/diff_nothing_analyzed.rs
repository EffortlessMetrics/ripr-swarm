//! A non-empty unparseable `--diff` maps to `unsupported_input`, so the agent
//! and github formats take the incomplete-analysis path and never report a
//! clean result (#13658). The empty-diff `no_scope` case is pinned elsewhere.
use super::{DeclaredHunkScratch, run_command, unique_external_workspace};
use std::fs;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[test]
fn unparseable_diff_routes_to_incomplete_analysis_not_a_clean_result() -> TestResult {
    let root = unique_external_workspace("diff-unparseable-routing")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::create_dir_all(&root)?;
    let diff = root.join("garbage.diff");
    fs::write(&diff, "this is not a diff\n")?;
    let diff = diff.to_string_lossy().into_owned();
    let agent = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--diff", &diff, "--format", "agent", "--quiet"],
    )?;
    let agent = String::from_utf8_lossy(&agent.stdout).into_owned();
    assert!(agent.contains("outcome=unsupported_input"), "{agent}");
    assert!(agent.contains("\nstop=analysis incomplete"), "{agent}");
    assert!(!agent.contains("done="), "{agent}");
    assert!(!agent.contains("verify=complete"), "{agent}");
    let github = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--diff", &diff, "--format", "github", "--quiet"],
    )?;
    let github = String::from_utf8_lossy(&github.stdout).into_owned();
    assert!(
        github.contains("::warning title=ripr analysis incomplete::"),
        "{github}"
    );
    assert!(
        !github.contains("No static exposure findings found"),
        "{github}"
    );
    Ok(())
}

/// A real docs-only git-style diff parses to one changed file and no analyzable
/// source, so the producer reports a complete-but-empty outcome. The agent and
/// github formats must say nothing was analyzed instead of reporting a clean
/// result (#13658).
#[test]
fn docs_only_diff_is_not_reported_clean_on_stdout() -> TestResult {
    let root = unique_external_workspace("diff-docs-only")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::create_dir_all(&root)?;
    let diff = root.join("docs.diff");
    fs::write(
        &diff,
        "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1,2 @@\n # Title\n+More words.\n",
    )?;
    let diff = diff.to_string_lossy().into_owned();
    let run = |format: &str| -> TestResult<String> {
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &["check", "--diff", &diff, "--format", format, "--quiet"],
        )?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };

    // Pin the stimulus first: one parsed changed file, no analyzable source.
    let json: serde_json::Value = serde_json::from_str(&run("json")?)?;
    let outcome = &json["analysis_outcome"]["outcome"];
    assert!(
        matches!(
            outcome["kind"].as_str(),
            Some("no_changed_lines" | "no_behavioral_candidates")
        ),
        "{outcome}"
    );
    assert_eq!(outcome["counts"]["changed_file_count"], 1, "{outcome}");
    assert_eq!(json["summary"]["changed_rust_files"], 0, "{json}");

    let agent = run("agent")?;
    assert!(
        agent.contains("\nstop=nothing was analyzed (no changed source in scope)"),
        "{agent}"
    );
    assert!(!agent.contains("done="), "{agent}");
    assert!(!agent.contains("verify=complete"), "{agent}");
    let github = run("github")?;
    assert!(
        github.contains("::warning title=ripr nothing analyzed::"),
        "{github}"
    );
    assert!(
        !github.contains("No static exposure findings found"),
        "{github}"
    );
    // #17736: missed-txt must not print zero bytes, the clean-run shape.
    let missed = run("missed-txt")?;
    assert_eq!(
        missed,
        "# ripr: nothing analyzed: No changed source was analyzed (no analyzable source in scope). This is NOT a clean result; no behavior was examined.\n",
        "{missed}"
    );
    Ok(())
}

/// #17736: an empty `--diff` has no analysis scope. missed-txt says so in a
/// comment line instead of printing zero bytes, the fully analyzed clean shape.
#[test]
fn empty_diff_missed_txt_is_not_zero_bytes() -> TestResult {
    let root = unique_external_workspace("diff-empty-missed-txt")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::create_dir_all(&root)?;
    let diff = root.join("empty.diff");
    fs::write(&diff, "")?;
    let diff = diff.to_string_lossy().into_owned();
    let run = |format: &str| -> TestResult<String> {
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &["check", "--diff", &diff, "--format", format, "--quiet"],
        )?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    // Pin the stimulus: the producer reports no analysis scope.
    let json: serde_json::Value = serde_json::from_str(&run("json")?)?;
    assert_eq!(
        json["analysis_outcome"]["outcome"]["kind"], "no_scope",
        "{json}"
    );
    let missed = run("missed-txt")?;
    assert_eq!(
        missed,
        "# ripr: nothing analyzed: Nothing was in scope, so zero findings is not a clean result. Check that the diff is a valid unified diff or pass --base REV.\n",
        "{missed}"
    );
    Ok(())
}

/// Writes a one-crate workspace whose `src/lib.rs` matches the new side of
/// `lib_section`, and the patch built from `sections`.
fn intake_workspace(name: &str, sections: &[&str]) -> TestResult<(std::path::PathBuf, String)> {
    let root = unique_external_workspace(name)?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"intake\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    fs::write(
        root.join("src/lib.rs"),
        "// note\npub fn keep(x: u32) -> u32 {\n    x + 1\n}\n",
    )?;
    let diff = root.join("intake.diff");
    fs::write(&diff, sections.concat())?;
    let diff = diff.to_string_lossy().into_owned();
    Ok((root, diff))
}

const LIB_COMMENT: &str = "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -0,0 +1 @@\n+// note\n";
const DELETED_PRICING: &str = "diff --git a/src/pricing.rs b/src/pricing.rs\ndeleted file mode 100644\nindex 3333333..0000000\n--- a/src/pricing.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-pub fn price(qty: u32) -> u32 {\n-    qty * 9\n-}\n";
const BINARY_TAX: &str = "diff --git a/src/tax.rs b/src/tax.rs\nindex 4444444..5555555 100644\nBinary files a/src/tax.rs and b/src/tax.rs differ\n";
const BINARY_ARTIFACT: &str = "diff --git a/target/ripr/cache/x.rs b/target/ripr/cache/x.rs\nindex 8888888..9999999 100644\nBinary files a/target/ripr/cache/x.rs and b/target/ripr/cache/x.rs differ\n";
const BINARY_QUOTED: &str = "diff --git \"a/src/caf\\303\\251.rs\" \"b/src/caf\\303\\251.rs\"\nindex 4444444..5555555 100644\nBinary files \"a/src/caf\\303\\251.rs\" and \"b/src/caf\\303\\251.rs\" differ\n";
const BINARY_COPY: &str = "diff --git a/src/lib.rs b/src/fee.rs\nsimilarity index 80%\ncopy from src/lib.rs\ncopy to src/fee.rs\nindex 4444444..5555555 100644\nBinary files a/src/lib.rs and b/src/fee.rs differ\n";
const BINARY_NOPREFIX: &str = "diff --git src/tax.rs src/tax.rs\nindex 4444444..5555555 100644\nBinary files src/tax.rs and src/tax.rs differ\n";
const BINARY_LOGO: &str = "diff --git a/logo.png b/logo.png\nindex 6666666..7777777 100644\nBinary files a/logo.png and b/logo.png differ\n";

/// #15324: a deleted source file beside another changed file is named on
/// stderr, and the run still reads complete over the other change.
#[test]
fn a_deleted_file_beside_another_change_is_named() -> TestResult {
    let (root, diff) = intake_workspace(
        "diff-deleted-beside-change",
        &[LIB_COMMENT, DELETED_PRICING],
    )?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    let output = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--diff", &diff, "--format", "json"],
    )?;
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let outcome = &json["analysis_outcome"]["outcome"];
    // Pin the stimulus: lib.rs is the one parsed changed file.
    assert_eq!(outcome["counts"]["changed_file_count"], 1, "{outcome}");
    assert_eq!(json["summary"]["changed_rust_files"], 1, "{json}");
    assert_eq!(
        json["analysis_outcome"]["analysis_complete"], true,
        "{json}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(
            "ripr: diff deleted 1 file(s) (src/pricing.rs); deleted files produce no probes \
             (deleted behavior has no new-side code to analyze), so this result covers only \
             the other changed files."
        ),
        "{stderr}"
    );
    let (control_root, control) = intake_workspace("diff-no-deletion-control", &[LIB_COMMENT])?;
    let _control_cleanup = DeclaredHunkScratch(control_root.clone());
    let output = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&control_root),
        &["check", "--diff", &control, "--format", "json"],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("diff deleted"), "{stderr}");
    Ok(())
}

/// #15324: a source file git printed as binary (a `-diff` attribute) is not
/// analyzed, so the outcome is incomplete with a typed limitation naming the
/// file, the cause and the recovery. A binary asset, a binary source outside
/// the requested scope (matched by its decoded name), or one under ripr's own
/// artifact root changes nothing.
#[test]
fn a_source_file_rendered_as_binary_makes_the_outcome_incomplete() -> TestResult {
    let limitation_for = |name: &str, sections: &[&str]| -> TestResult<serde_json::Value> {
        let (root, diff) = intake_workspace(name, sections)?;
        let _cleanup = DeclaredHunkScratch(root.clone());
        let mut args = vec!["check", "--diff", &diff, "--format", "json", "--quiet"];
        // The scope control asks only for lib.rs, so tax.rs was not requested.
        if name.ends_with("source-scope-control") {
            args.extend(["--path", "src/lib.rs"]);
        }
        // The decoded name is what an exact exclude matches.
        if name.ends_with("quoted-exclude-control") {
            args.extend(["--exclude", "src/café.rs"]);
        }
        if name.ends_with("noprefix-exclude-control") {
            args.extend(["--exclude", "src/tax.rs"]);
        }
        let output = run_command(env!("CARGO_BIN_EXE_ripr"), Some(&root), &args)?;
        let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        // Pin the stimulus: the text hunk on lib.rs parsed.
        assert_eq!(json["summary"]["changed_rust_files"], 1, "{json}");
        Ok(json)
    };

    let json = limitation_for("diff-binary-source", &[LIB_COMMENT, BINARY_TAX])?;
    assert_eq!(
        json["analysis_outcome"]["analysis_complete"], false,
        "{json}"
    );
    let limitations = json["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .ok_or("limitations missing")?;
    let limitation = limitations
        .iter()
        .find(|item| item["kind"] == "language_scope_unsupported")
        .ok_or("a binary-rendered source file must carry a typed limitation")?;
    assert_eq!(limitation["producer_stage"], "diff_parse", "{limitation}");
    assert_eq!(limitation["affected_items"], 1, "{limitation}");
    assert!(
        limitation["bounded_detail"]
            .as_str()
            .is_some_and(
                |text| text.contains("rendered by git as binary") && text.ends_with("src/tax.rs")
            ),
        "{limitation}"
    );
    assert!(
        limitation["recovery"]["detail"]
            .as_str()
            .is_some_and(|text| text.contains("`-diff` or `binary` attribute")
                && text.contains("git diff --text")),
        "{limitation}"
    );

    let quoted = limitation_for("diff-binary-quoted-source", &[LIB_COMMENT, BINARY_QUOTED])?;
    assert_eq!(
        quoted["analysis_outcome"]["analysis_complete"], false,
        "{quoted}"
    );
    assert!(
        quoted.to_string().contains("not analyzed: src/café.rs"),
        "{quoted}"
    );

    // #15665: a `--no-prefix` binary section is named by its whole path.
    let noprefix = limitation_for(
        "diff-binary-noprefix-source",
        &[LIB_COMMENT, BINARY_NOPREFIX],
    )?;
    assert_eq!(
        noprefix["analysis_outcome"]["analysis_complete"], false,
        "{noprefix}"
    );
    assert!(
        noprefix.to_string().contains("not analyzed: src/tax.rs"),
        "{noprefix}"
    );

    for (name, sections) in [
        ("diff-binary-asset-control", &[LIB_COMMENT, BINARY_LOGO][..]),
        ("diff-text-only-control", &[LIB_COMMENT][..]),
        (
            "diff-binary-source-scope-control",
            &[LIB_COMMENT, BINARY_TAX][..],
        ),
        (
            "diff-binary-artifact-control",
            &[LIB_COMMENT, BINARY_ARTIFACT][..],
        ),
        (
            "diff-binary-quoted-exclude-control",
            &[LIB_COMMENT, BINARY_QUOTED][..],
        ),
        (
            "diff-binary-noprefix-exclude-control",
            &[LIB_COMMENT, BINARY_NOPREFIX][..],
        ),
    ] {
        let json = limitation_for(name, sections)?;
        assert_eq!(
            json["analysis_outcome"]["analysis_complete"], true,
            "{name}: {json}"
        );
    }
    Ok(())
}

/// #15324: a binary-rendered copy destination is read whole as added source
/// (#15121), so it is analyzed and is not named as unread.
#[test]
fn a_binary_rendered_copy_read_as_added_source_is_not_named_unread() -> TestResult {
    let (root, diff) = intake_workspace("diff-binary-copy", &[LIB_COMMENT, BINARY_COPY])?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::write(
        root.join("src/lib.rs"),
        "// note\npub mod fee;\npub fn keep(x: u32) -> u32 {\n    x + 1\n}\n",
    )?;
    fs::write(
        root.join("src/fee.rs"),
        "pub fn fee(q: u32) -> u32 {\n    q * 2\n}\n",
    )?;
    let output = run_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&root),
        &["check", "--diff", &diff, "--format", "json", "--quiet"],
    )?;
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    // Pin the stimulus: the copy destination was read as an added Rust file.
    assert_eq!(json["summary"]["changed_rust_files"], 2, "{json}");
    assert!(
        !json.to_string().contains("rendered by git as binary"),
        "{json}"
    );
    Ok(())
}

// Real `git diff --binary` output: a `chmod +x` and a changed PNG (#15862).
const MODE_ONLY_LIB: &str =
    "diff --git a/src/lib.rs b/src/lib.rs\nold mode 100644\nnew mode 100755\n";
const BINARY_PATCH_LOGO: &str = "diff --git a/logo.png b/logo.png\nindex 8352675d67aed6625ece79af41c27fdb4ee2e867..1592e5c60f1a460928916dc5681fee1a9bd10868 100644\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nKcmZQzWC8#H2LJ>B\n\n";
/// #17362: the same binary payload on a routed source path keeps the
/// non-text refusal; on an asset (above) it is an empty scope.
const BINARY_PATCH_SOURCE: &str = "diff --git a/src/blob.rs b/src/blob.rs\nindex 8352675d67aed6625ece79af41c27fdb4ee2e867..1592e5c60f1a460928916dc5681fee1a9bd10868 100644\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nKcmZQzWC8#H2LJ>B\n\n";
const BINARY_SOURCE: &str = "diff --git a/src/blob.rs b/src/blob.rs\nindex 6666666..7777777 100644\nBinary files a/src/blob.rs and b/src/blob.rs differ\n";
// Lookalikes with the same valid header: not a Git mode, a bare marker, and
// a size line followed by text that is not a base85 data line.
const INVALID_MODE_LIB: &str =
    "diff --git a/src/lib.rs b/src/lib.rs\nold mode invalid\nnew mode invalid\n";
const BARE_BINARY_MARKER: &str = "diff --git a/logo.png b/logo.png\nGIT binary patch\nliteral 0\n";
const NON_PAYLOAD_BINARY: &str =
    "diff --git a/logo.png b/logo.png\nGIT binary patch\nliteral 0\nnot payload\n";
// A valid forward block whose reverse block is not payload, and an
// unfinished patch after a valid mode pair.
const CORRUPT_REVERSE_BINARY: &str = "diff --git a/logo.png b/logo.png\nindex 8352675d67aed6625ece79af41c27fdb4ee2e867..1592e5c60f1a460928916dc5681fee1a9bd10868 100644\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nnot payload\n\n";
const MODE_THEN_BARE_MARKER: &str =
    "diff --git a/src/lib.rs b/src/lib.rs\nold mode 100644\nnew mode 100755\nGIT binary patch\n";

/// #15862: a well-formed binary- or mode-only diff keeps the `malformed_diff`
/// schema token, but the human limitation line must not call it unparseable
/// next to the detail that says it is well formed. Lookalikes with an invalid
/// mode or a bare binary marker, and garbage input, keep the parse label.
#[test]
fn a_mode_only_diff_is_not_labelled_unparseable() -> TestResult {
    let run = |name: &str, sections: &[&str]| -> TestResult<(String, String, serde_json::Value)> {
        let (root, diff) = intake_workspace(name, sections)?;
        let _cleanup = DeclaredHunkScratch(root.clone());
        let human = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &["check", "--diff", &diff],
        )?;
        let json = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &["check", "--diff", &diff, "--format", "json"],
        )?;
        let json: serde_json::Value = serde_json::from_slice(&json.stdout)?;
        // Every case carries the same schema token.
        let limitations = &json["analysis_outcome"]["outcome"]["limitations"];
        assert_eq!(limitations[0]["kind"], "malformed_diff", "{name}: {json}");
        Ok((
            String::from_utf8_lossy(&human.stdout).into_owned(),
            String::from_utf8_lossy(&human.stderr).into_owned(),
            json,
        ))
    };
    for (name, section) in [
        ("diff-binary-patch-label", BINARY_PATCH_SOURCE),
        ("diff-binary-sentinel-label", BINARY_SOURCE),
    ] {
        let (human, stderr, json) = run(name, &[section])?;
        let detail = &json["analysis_outcome"]["outcome"]["limitations"][0]["bounded_detail"];
        assert!(
            detail
                .as_str()
                .is_some_and(|detail| detail.contains("well formed")),
            "{name}: {json}"
        );
        assert!(
            human.contains("Limitation: the diff has only binary or file-mode changes during"),
            "{name}: {human}"
        );
        assert!(!human.contains("could not be parsed"), "{name}: {human}");
        assert!(
            stderr.contains("only binary files or file modes"),
            "{name}: {stderr}"
        );
        assert!(
            !stderr.contains("not a valid unified diff"),
            "{name}: {stderr}"
        );
    }
    for (name, section) in [
        ("diff-invalid-mode-label", INVALID_MODE_LIB),
        ("diff-bare-binary-marker-label", BARE_BINARY_MARKER),
        ("diff-non-payload-binary-label", NON_PAYLOAD_BINARY),
        ("diff-corrupt-reverse-binary-label", CORRUPT_REVERSE_BINARY),
        ("diff-mode-then-bare-marker-label", MODE_THEN_BARE_MARKER),
        ("diff-garbage-label-control", "this is not a diff\n"),
    ] {
        let (human, stderr, json) = run(name, &[section])?;
        assert!(
            human.contains("Limitation: the diff could not be parsed during"),
            "{name}: {human}"
        );
        assert!(!human.contains("binary or file-mode"), "{name}: {human}");
        assert!(!json.to_string().contains("well formed"), "{name}: {json}");
        assert!(
            !stderr.contains("only binary files or file modes"),
            "{name}: {stderr}"
        );
    }
    Ok(())
}

/// #17359: a `chmod +x` changes no byte, so a mode-only diff is a complete
/// empty scope that exits 0 with its own stderr note, never `unsupported_input`
/// and never the "not a valid unified diff" hedge. #17362: a changed asset no
/// adapter routes (`logo.png`) is the same empty scope, while a routed source
/// file Git printed as binary keeps the non-text refusal (#8831).
#[test]
fn a_mode_only_diff_is_a_complete_empty_scope() -> TestResult {
    for (name, section, complete, exit) in [
        ("diff-mode-only-complete", MODE_ONLY_LIB, true, 0),
        ("diff-asset-patch-complete", BINARY_PATCH_LOGO, true, 0),
        ("diff-asset-sentinel-complete", BINARY_LOGO, true, 0),
        (
            "diff-binary-source-refused-control",
            BINARY_PATCH_SOURCE,
            false,
            2,
        ),
    ] {
        let (root, diff) = intake_workspace(name, &[section])?;
        let _cleanup = DeclaredHunkScratch(root.clone());
        let run = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &["check", "--diff", &diff, "--format", "json"],
        )?;
        let stderr = String::from_utf8_lossy(&run.stderr);
        let json: serde_json::Value = serde_json::from_slice(&run.stdout)?;
        assert_eq!(run.status.code(), Some(exit), "{name}: {stderr}");
        assert_eq!(
            json["analysis_outcome"]["analysis_complete"], complete,
            "{name}: {json}"
        );
        let limitations = json["analysis_outcome"]["outcome"]["limitations"]
            .as_array()
            .ok_or("limitations missing")?;
        assert_eq!(limitations.is_empty(), complete, "{name}: {json}");
        if complete {
            assert_eq!(
                json["analysis_outcome"]["outcome"]["kind"], "no_scope",
                "{name}: {json}"
            );
        }
        assert!(
            stderr.contains("only binary files or file modes"),
            "{name}: {stderr}"
        );
        assert!(
            !stderr.contains("not a valid unified diff"),
            "{name}: {stderr}"
        );
    }
    Ok(())
}

// Git's zero-context patch for an edit to an LFS-tracked source file: only the
// pointer's `oid` and `size` lines change (#17383).
const LFS_LIB_EDIT: &str = "diff --git a/src/lib.rs b/src/lib.rs\nindex fdd656f..1a1cc38 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-oid sha256:8b03bb91bf9f1ae9c0121beb8e9f14d23f562002bd3ba6857f8629e30fd3ff99\n+oid sha256:a06957a345d5e3527ae59e6781ba5f508d5e4191079a7fdea59d8e4b9f597029\n";
// A new LFS-tracked source file: the whole pointer is added.
const LFS_NEW_SOURCE: &str = "diff --git a/src/fee.rs b/src/fee.rs\nnew file mode 100644\nindex 0000000..1a1cc38\n--- /dev/null\n+++ b/src/fee.rs\n@@ -0,0 +1,3 @@\n+version https://git-lfs.github.com/spec/v1\n+oid sha256:a06957a345d5e3527ae59e6781ba5f508d5e4191079a7fdea59d8e4b9f597029\n+size 183\n";
// An LFS-tracked asset ripr never routes; its pointer is not a source change.
const LFS_ASSET: &str = "diff --git a/model.bin b/model.bin\nindex fdd656f..1a1cc38 100644\n--- a/model.bin\n+++ b/model.bin\n@@ -2 +2 @@\n-oid sha256:8b03bb91bf9f1ae9c0121beb8e9f14d23f562002bd3ba6857f8629e30fd3ff99\n+oid sha256:a06957a345d5e3527ae59e6781ba5f508d5e4191079a7fdea59d8e4b9f597029\n";
// A source edit that quotes a pointer line inside a raw string: real code, so
// it must stay analyzed.
const QUOTED_POINTER_EDIT: &str = "diff --git a/src/price.rs b/src/price.rs\nindex 1111111..2222222 100644\n--- a/src/price.rs\n+++ b/src/price.rs\n@@ -2 +2,4 @@\n-    if qty > 10 { qty * 2 } else { qty }\n+    if qty >= 10 { qty * 2 } else { qty }\n+}\n+pub const POINTER: &str = r#\"\n+oid sha256:a06957a345d5e3527ae59e6781ba5f508d5e4191079a7fdea59d8e4b9f597029\n";
const PRICE_EDIT: &str = "diff --git a/src/price.rs b/src/price.rs\nindex 1111111..2222222 100644\n--- a/src/price.rs\n+++ b/src/price.rs\n@@ -2 +2 @@\n-    if qty > 10 { qty * 2 } else { qty }\n+    if qty >= 10 { qty * 2 } else { qty }\n";

/// #17383: a source file stored in Git LFS reaches the diff as pointer lines.
/// Analyzing them credited an actionable finding on `oid sha256:...`; the file
/// is now named as unread, the outcome is incomplete, and no finding or probe
/// comes from the pointer. A real edit beside it is still analyzed, and an
/// LFS asset in no routed language changes nothing.
#[test]
fn a_git_lfs_pointer_source_is_named_unread_not_analyzed() -> TestResult {
    let run = |name: &str, sections: &[&str]| -> TestResult<(serde_json::Value, String, i32)> {
        let (root, diff) = intake_workspace(name, sections)?;
        let _cleanup = DeclaredHunkScratch(root.clone());
        fs::write(
            root.join("src/lib.rs"),
            "// note\npub mod price;\npub fn keep(x: u32) -> u32 {\n    x + 1\n}\n",
        )?;
        fs::write(
            root.join("src/price.rs"),
            "pub fn price(qty: u32) -> u32 {\n    if qty >= 10 { qty * 2 } else { qty }\n}\n",
        )?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&root),
            &["check", "--diff", &diff, "--format", "json"],
        )?;
        let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        Ok((json, stderr, output.status.code().unwrap_or(-1)))
    };
    let lfs_limitation = |json: &serde_json::Value| {
        json["analysis_outcome"]["outcome"]["limitations"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| {
                        item["bounded_detail"]
                            .as_str()
                            .is_some_and(|text| text.contains("Git LFS"))
                    })
                    .cloned()
            })
    };

    for (name, section, path) in [
        ("diff-lfs-pointer-edit", LFS_LIB_EDIT, "src/lib.rs"),
        ("diff-lfs-pointer-new", LFS_NEW_SOURCE, "src/fee.rs"),
    ] {
        let (json, stderr, exit) = run(name, &[section])?;
        assert_eq!(exit, 0, "{name}: {stderr}");
        assert!(!json.to_string().contains("oid sha256"), "{name}: {json}");
        assert_eq!(json["summary"]["probes"], 0, "{name}: {json}");
        assert_eq!(
            json["analysis_outcome"]["analysis_complete"], false,
            "{name}: {json}"
        );
        let limitation = lfs_limitation(&json).ok_or("an LFS pointer source must be named")?;
        assert_eq!(
            limitation["kind"], "language_scope_unsupported",
            "{limitation}"
        );
        assert_eq!(limitation["producer_stage"], "diff_parse", "{limitation}");
        assert_eq!(limitation["affected_items"], 1, "{limitation}");
        assert!(
            limitation["bounded_detail"]
                .as_str()
                .is_some_and(|text| text.ends_with(path)),
            "{name}: {limitation}"
        );
        assert!(
            !stderr.contains("no parseable file changes"),
            "{name}: {stderr}"
        );
    }

    // A real edit beside the pointer is still analyzed.
    let (json, stderr, exit) = run("diff-lfs-pointer-beside-edit", &[LFS_LIB_EDIT, PRICE_EDIT])?;
    assert_eq!(exit, 0, "{stderr}");
    assert!(lfs_limitation(&json).is_some(), "{json}");
    assert_eq!(json["summary"]["changed_rust_files"], 1, "{json}");
    let findings = json["findings"].as_array().ok_or("findings missing")?;
    assert!(
        findings
            .iter()
            .any(|finding| finding["probe"]["file"].as_str() == Some("./src/price.rs")),
        "the real edit must still seed a finding: {json}"
    );
    assert!(!json.to_string().contains("oid sha256"), "{json}");

    // A source edit that quotes a pointer line is real code (control).
    let (json, stderr, exit) = run("diff-lfs-quoted-pointer-control", &[QUOTED_POINTER_EDIT])?;
    assert_eq!(exit, 0, "{stderr}");
    assert!(lfs_limitation(&json).is_none(), "{json}");
    assert_eq!(json["summary"]["changed_rust_files"], 1, "{json}");

    // An LFS asset in no routed language adds no limitation (control).
    let (json, stderr, exit) = run("diff-lfs-asset-control", &[PRICE_EDIT, LFS_ASSET])?;
    assert_eq!(exit, 0, "{stderr}");
    assert!(lfs_limitation(&json).is_none(), "{json}");
    Ok(())
}

/// An empty committed range is not an empty `--diff` file (#20513): `diff` and
/// `pr-evidence` build their own diff, so they name the range and a step that
/// can change the result. A caller-supplied empty `--diff` keeps naming
/// `--diff`.
#[test]
fn an_empty_git_range_names_the_range_not_a_diff_path() -> TestResult {
    let root = unique_external_workspace("diff-empty-range")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::create_dir_all(&root)?;
    super::init_git_fixture_repo(&root)?;
    let empty = root.join(".git").join("empty.diff");
    fs::write(&empty, "")?;
    let empty = empty.to_string_lossy().into_owned();
    for command in ["diff", "pr-evidence"] {
        let stderr = empty_run_stderr(&root, &[command, "--base", "HEAD"])?;
        // Only `diff` narrows its range to the analyzed root.
        let claim = if command == "diff" {
            "the HEAD...HEAD range has no changes under the analyzed root, so nothing was analyzed"
        } else {
            "the HEAD...HEAD range has no changes, so nothing was analyzed"
        };
        assert!(stderr.contains(claim), "{command}: {stderr}");
        assert!(
            stderr.contains("does not read uncommitted edits"),
            "{command}: {stderr}"
        );
        assert!(stderr.contains("run `ripr check`,"), "{command}: {stderr}");
        assert!(!stderr.contains("--diff"), "{command}: {stderr}");
        assert!(!stderr.contains("outside that root"), "{command}: {stderr}");
    }
    let stderr = empty_run_stderr(&root, &["check", "--diff", &empty])?;
    assert!(
        stderr.contains("check that the --diff path points to the diff you meant"),
        "{stderr}"
    );
    assert!(!stderr.contains("range has no changes"), "{stderr}");
    Ok(())
}

/// `diff` scopes its range to `--root`, so changes elsewhere leave it empty:
/// the message claims only the analyzed root. `pr-evidence` does not, so it
/// claims the whole range and gives no `--root` advice. Both keep the typed
/// root, quoted, in the suggested command (#20513).
#[test]
fn an_empty_range_under_a_subdirectory_root_claims_only_what_it_read() -> TestResult {
    let root = unique_external_workspace("diff-empty-range-member")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    let member = "member dir";
    fs::create_dir_all(root.join(member))?;
    super::init_git_fixture_repo(&root)?;
    fs::write(root.join(member).join("kept.txt"), "kept\n")?;
    commit_all(&root)?;
    fs::write(root.join("marker.txt"), "changed outside the member\n")?;
    commit_all(&root)?;
    let check = if cfg!(windows) {
        "run `ripr check --root \"member dir\"`,"
    } else {
        "run `ripr check --root 'member dir'`,"
    };

    let stderr = empty_run_stderr(&root, &["diff", "--root", member, "--base", "HEAD~1"])?;
    assert!(
        stderr.contains("range has no changes under the analyzed root"),
        "{stderr}"
    );
    assert!(
        stderr.contains("pass `--root` naming their directory"),
        "{stderr}"
    );
    assert!(stderr.contains(check), "{stderr}");

    // The same range is not empty for `pr-evidence`.
    let stderr = empty_run_stderr(
        &root,
        &["pr-evidence", "--root", member, "--base", "HEAD~1"],
    )?;
    assert!(!stderr.contains("range has no changes"), "{stderr}");
    let stderr = empty_run_stderr(&root, &["pr-evidence", "--root", member, "--base", "HEAD"])?;
    assert!(
        stderr.contains("range has no changes, so nothing was analyzed"),
        "{stderr}"
    );
    assert!(!stderr.contains("under the analyzed root"), "{stderr}");
    assert!(!stderr.contains("outside that root"), "{stderr}");
    assert!(!stderr.contains("naming their directory"), "{stderr}");
    assert!(stderr.contains(check), "{stderr}");
    Ok(())
}

/// From a workspace member, a bare `ripr check` widens to the enclosing
/// workspace, so a typed `--root .` has to stay in the suggested command even
/// though it spells the default (#20513).
#[test]
fn an_empty_range_keeps_a_typed_dot_root_from_a_workspace_member() -> TestResult {
    let root = unique_external_workspace("diff-empty-range-dot-root")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    let member = root.join("member");
    fs::create_dir_all(member.join("src"))?;
    super::init_git_fixture_repo(&root)?;
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"member\"]\nresolver = \"2\"\n",
    )?;
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"member\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    fs::write(
        member.join("src").join("lib.rs"),
        "pub fn one() -> u8 { 1 }\n",
    )?;
    commit_all(&root)?;

    for command in ["diff", "pr-evidence"] {
        let stderr = empty_run_stderr(&member, &[command, "--base", "HEAD", "--root", "."])?;
        assert!(
            stderr.contains("run `ripr check --root .`,"),
            "{command}: {stderr}"
        );
    }
    // Without a typed `--root` there is none to carry.
    let stderr = empty_run_stderr(&member, &["pr-evidence", "--base", "HEAD"])?;
    assert!(stderr.contains("run `ripr check`,"), "{stderr}");
    Ok(())
}

/// Committing does not move a range whose base follows `HEAD`, so the message
/// must not ask for that; the step it does name has to leave the empty range.
#[test]
fn the_empty_range_next_step_can_change_the_result() -> TestResult {
    let root = unique_external_workspace("diff-empty-range-step")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::create_dir_all(&root)?;
    super::init_git_fixture_repo(&root)?;
    fs::write(root.join("marker.txt"), "edited\n")?;
    commit_all(&root)?;
    let stderr = empty_run_stderr(&root, &["diff", "--base", "HEAD"])?;
    assert!(!stderr.contains("commit them"), "{stderr}");
    assert!(
        stderr.contains("pass `--base <rev>` naming an earlier commit"),
        "{stderr}"
    );
    // A root commit or a depth-1 clone has no `HEAD~1` to suggest.
    assert!(!stderr.contains("HEAD~1"), "{stderr}");
    let followed = empty_run_stderr(&root, &["diff", "--base", "HEAD~1"])?;
    assert!(!followed.contains("range has no changes"), "{followed}");

    // Another `--head`: neither a commit here nor `ripr check` reaches it.
    super::run_git(&root, &["branch", "side"])?;
    for command in ["diff", "pr-evidence"] {
        let stderr = empty_run_stderr(&root, &[command, "--base", "HEAD", "--head", "side"])?;
        assert!(
            stderr.contains("the HEAD...side range has no changes"),
            "{command}: {stderr}"
        );
        assert!(
            stderr.contains("pass `--base <rev>` naming a commit before `side`"),
            "{command}: {stderr}"
        );
        assert!(!stderr.contains("side~1"), "{command}: {stderr}");
        assert!(!stderr.contains("ripr check"), "{command}: {stderr}");
        assert!(!stderr.contains("commit them"), "{command}: {stderr}");
    }
    let followed = empty_run_stderr(&root, &["diff", "--base", "side~1", "--head", "side"])?;
    assert!(!followed.contains("range has no changes"), "{followed}");
    Ok(())
}

fn empty_run_stderr(root: &std::path::Path, args: &[&str]) -> TestResult<String> {
    let output = run_command(env!("CARGO_BIN_EXE_ripr"), Some(root), args)?;
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(0), "{args:?}: {stderr}");
    Ok(stderr)
}

fn commit_all(root: &std::path::Path) -> TestResult {
    super::run_git(root, &["add", "-A"])?;
    super::run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-m",
            "step",
        ],
    )?;
    Ok(())
}
