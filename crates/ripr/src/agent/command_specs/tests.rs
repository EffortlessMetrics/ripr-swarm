#![cfg(not(ripr_lib_test_skip = "agent"))]
use super::*;

/// A unique scratch directory removed on drop, so a failed assertion or
/// an early `?` does not leave it behind (#7005).
struct ScratchDir {
    path: std::path::PathBuf,
}

impl ScratchDir {
    fn new(label: &str) -> Result<Self, String> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{label}-{}-{nonce}", std::process::id()));
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
use crate::agent::loop_commands::{
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT, WORKFLOW_AGENT_RECEIPT_ARTIFACT,
    WORKFLOW_AGENT_VERIFY_ARTIFACT, WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
};

#[test]
fn legacy_command_display_readiness_rejects_empty_whitespace_and_mixed_lists() -> Result<(), String>
{
    let valid = vec!["cargo test -p ripr".to_string(), "pytest tests".to_string()];
    if !command_displays_are_complete(&valid) {
        return Err("nonblank compatibility displays were rejected".to_string());
    }
    for invalid in [
        Vec::<String>::new(),
        vec!["".to_string()],
        vec![" \t ".to_string()],
        vec!["cargo test -p ripr".to_string(), "  ".to_string()],
    ] {
        if command_displays_are_complete(&invalid) {
            return Err(format!(
                "content-free command list was accepted: {invalid:?}"
            ));
        }
    }
    Ok(())
}

/// Issue #3872: absolute funnel write targets relativize against the
/// command's own `--root`, keeping root-relative expected writes under
/// the shared validator; anything unresolvable stays legacy-string-only
/// (`None` here).
#[test]
fn relativize_write_against_root_keeps_typed_recovery_fail_closed() -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|err| format!("read test cwd: {err}"))?;
    let display = |path: &std::path::Path| path.to_string_lossy().replace('\\', "/");
    let under_cwd = display(&cwd.join("target/ripr/workflow/agent-verify.json"));
    if super::relativize_write_against_root(
        ".",
        &under_cwd,
        &super::bound_root_path(std::path::Path::new(".")),
    )
    .as_deref()
        != Some("target/ripr/workflow/agent-verify.json")
    {
        return Err("absolute target under --root must relativize".to_string());
    }
    if super::relativize_write_against_root(
        ".",
        "target/ripr/workflow/agent-verify.json",
        &super::bound_root_path(std::path::Path::new(".")),
    )
    .as_deref()
        != Some("target/ripr/workflow/agent-verify.json")
    {
        return Err("relative target must pass through untouched".to_string());
    }
    // A target outside the resolved root cannot gain typed authority.
    // The unaligned path derives from the working directory (never a
    // hardcoded machine path) so the local-context policy gate stays
    // clean on every checkout.
    let parent = cwd
        .parent()
        .ok_or_else(|| "test working directory must have a parent".to_string())?;
    let outside = format!(
        "{}/outside-scope/out.json",
        parent.to_string_lossy().replace('\\', "/")
    );
    if super::relativize_write_against_root(
        ".",
        &outside,
        &super::bound_root_path(std::path::Path::new(".")),
    )
    .is_some()
    {
        return Err(format!(
            "unaligned absolute target must stay legacy-string-only: {outside}"
        ));
    }
    // Traversal out of the root fails closed even when the lexical
    // prefix lines up.
    let traversal = display(&cwd.join("../escape.json"));
    if super::relativize_write_against_root(
        ".",
        &traversal,
        &super::bound_root_path(std::path::Path::new(".")),
    )
    .is_some()
    {
        return Err("traversing target must stay legacy-string-only".to_string());
    }
    // The anchor itself names no file.
    let bare_anchor = display(&cwd);
    if super::relativize_write_against_root(
        ".",
        &bare_anchor,
        &super::bound_root_path(std::path::Path::new(".")),
    )
    .is_some()
    {
        return Err("bare-anchor target must stay legacy-string-only".to_string());
    }
    // An absolute --root anchors without the working directory.
    let absolute_root = display(&cwd.join("workspace-root"));
    let absolute_target = format!("{absolute_root}/out.json");
    if super::relativize_write_against_root(
        &absolute_root,
        &absolute_target,
        &super::bound_root_path(std::path::Path::new(".")),
    )
    .as_deref()
        != Some("out.json")
    {
        return Err("absolute root must anchor directly".to_string());
    }
    // Review #3938: the anchor is cleaned like the rendered target, so
    // a `--root` carrying traversal segments still prefix-matches.
    let base = display(&cwd);
    let traversing_root = format!("{base}/sub/../tail");
    let traversing_target = format!("{base}/tail/out.json");
    if super::relativize_write_against_root(
        &traversing_root,
        &traversing_target,
        &super::bound_root_path(std::path::Path::new(".")),
    )
    .as_deref()
        != Some("out.json")
    {
        return Err("traversing root must still anchor its own target".to_string());
    }
    // Review #3938: a `--root` with no value (immediately before the
    // redirect) falls back to `.` instead of parsing `>` as the root.
    let dangling = super::agent_command_spec_from_display(
        "ripr agent verify --before a.json --after b.json --root > out.json",
        std::path::Path::new("."),
    )
    .ok_or_else(|| "dangling --root display must still recover".to_string())?;
    if dangling.expected_writes != ["out.json".to_string()] {
        return Err(format!(
            "dangling --root must recover the redirect write: {:?}",
            dangling.expected_writes
        ));
    }
    Ok(())
}

#[test]
fn typed_agent_routes_preserve_argv_and_disclose_shell_redirection() -> Result<(), String> {
    let verify = agent_verify_command_spec(
        ".",
        WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
        Some(WORKFLOW_AGENT_VERIFY_ARTIFACT),
    );
    if verify.execution_mode != CommandExecutionMode::ShellRequired {
        return Err("verify redirect was not marked shell_required".to_string());
    }
    if verify.args.get(0..2) != Some(["agent".to_string(), "verify".to_string()].as_slice()) {
        return Err(format!("unexpected verify argv: {:?}", verify.args));
    }
    verify.validate().map_err(|err| err.to_string())?;

    let receipt = agent_receipt_command_spec(
        ".",
        WORKFLOW_AGENT_VERIFY_ARTIFACT,
        "seam-a",
        Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
    );
    if receipt.execution_mode != CommandExecutionMode::Direct {
        return Err("receipt --out route was not marked direct".to_string());
    }
    if !receipt
        .args
        .windows(2)
        .any(|pair| pair == ["--out", WORKFLOW_AGENT_RECEIPT_ARTIFACT])
    {
        return Err(format!("receipt argv omitted --out: {:?}", receipt.args));
    }
    receipt.validate().map_err(|err| err.to_string())
}

#[test]
fn traversing_relative_root_display_keeps_no_typed_authority() -> Result<(), String> {
    let selected = std::path::Path::new(".");
    for root in [
        "../victim",
        "sub/../../victim",
        "..",
        "'..\\victim'",
        "'a\\..\\b'",
    ] {
        let display =
            format!("ripr agent verify --root {root} --before a.json --after b.json --json");
        if agent_command_spec_from_display(&display, selected).is_some() {
            return Err(format!("traversing root kept typed authority: {display}"));
        }
    }
    let benign = "ripr agent verify --root . --before a.json --after b.json --json";
    agent_command_spec_from_display(benign, selected)
        .ok_or_else(|| "`--root .` display must still recover".to_string())?;
    Ok(())
}

/// #3948/#3999 controls 11, 12 and 15: two equivalent checkouts render
/// different concrete displays but recover the same typed route and the
/// same digest, while a display whose root was swapped for another
/// absolute directory loses typed authority.
#[test]
fn relocated_checkouts_share_identity_and_substituted_roots_fail_closed() -> Result<(), String> {
    use crate::agent::loop_commands::{agent_verify_command, bound_root, shell_arg};
    use crate::domain::CommandSpecDigest;
    let scratch = ScratchDir::new("ripr-relocated-identity")?;
    let base = scratch.path().to_path_buf();
    let root_a = base.join("checkout a");
    let root_b = base.join("checkout b's");
    let render = |root: &Path| -> Result<(String, String), String> {
        std::fs::create_dir_all(root).map_err(|err| err.to_string())?;
        let bound = bound_root(&root.to_string_lossy());
        let display = agent_verify_command(
            &bound,
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
            WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
            Some(WORKFLOW_AGENT_VERIFY_ARTIFACT),
        );
        Ok((bound, display))
    };
    (|| {
        let (bound_a, display_a) = render(&root_a)?;
        let (bound_b, display_b) = render(&root_b)?;
        let spec_a = agent_command_spec_from_display(&display_a, &root_a)
            .ok_or_else(|| format!("checkout A display did not recover: {display_a}"))?;
        let spec_b = agent_command_spec_from_display(&display_b, &root_b)
            .ok_or_else(|| format!("checkout B display did not recover: {display_b}"))?;
        if spec_a.display == spec_b.display {
            return Err("relocated checkouts must render their own roots".to_string());
        }
        if spec_a.args != spec_b.args
            || spec_a.cwd != spec_b.cwd
            || spec_a.expected_writes != spec_b.expected_writes
        {
            return Err(format!(
                "relocated checkouts recovered different routes: {spec_a:?} vs {spec_b:?}"
            ));
        }
        if !spec_a
            .args
            .windows(2)
            .any(|pair| pair == ["--root", PORTABLE_ROOT])
        {
            return Err(format!("concrete root entered argv: {:?}", spec_a.args));
        }
        if spec_a.command_spec_sha256()? != spec_b.command_spec_sha256()? {
            return Err("relocated checkouts must share one command digest".to_string());
        }

        // Swap only the `--root` value: the redirect still targets A.
        let root_flag_a = format!("--root {}", shell_arg(&bound_a));
        let root_flag_b = format!("--root {}", shell_arg(&bound_b));
        let swapped_root = display_a.replacen(&root_flag_a, &root_flag_b, 1);
        if swapped_root == display_a {
            return Err(format!(
                "tamper fixture did not change the root: {display_a}"
            ));
        }
        if let Some(spec) = agent_command_spec_from_display(&swapped_root, &root_a) {
            return Err(format!("substituted --root kept typed authority: {spec:?}"));
        }
        // Swap the root everywhere: a coherent display for B is still not
        // authority when the consumer selected A.
        if let Some(spec) = agent_command_spec_from_display(&display_b, &root_a) {
            return Err(format!(
                "foreign checkout display gained authority: {spec:?}"
            ));
        }
        Ok(())
    })()
}

/// #3231: inside single quotes a backslash is literal, so a
/// single-quoted Windows-like token round-trips byte-for-byte through
/// the bounded recovery parser — the renderer (`shell_arg`) and the
/// parser must agree on bash single-quote semantics. The token is built
/// at runtime so no literal drive-letter path sits in the source tree.
#[test]
fn single_quoted_backslash_tokens_round_trip_through_recovery() -> Result<(), String> {
    // The Windows-like token rides in `--before`: `--root` is bound to an
    // absolute selected root (#3999), so the byte-exact quoting contract
    // is exercised on a path argument the builders pass through verbatim.
    let windows_before = format!("C:{}ws{}before.json", '\\', '\\');
    let display =
        format!("ripr agent verify --root . --before '{windows_before}' --after after.json --json");
    let spec = agent_command_spec_from_display(&display, std::path::Path::new("."))
        .ok_or("quoted route was not recoverable")?;
    if !spec
        .args
        .windows(2)
        .any(|pair| pair == ["--before", windows_before.as_str()])
    {
        return Err(format!(
            "single-quoted Windows-like token lost its backslashes: {:?}",
            spec.args
        ));
    }
    // Renderer agreement: the same token rendered by `shell_arg` (inside
    // `agent_verify_command`) recovers to the identical argv entry. The
    // quoting form is host-dependent (#7729: single quotes off Windows,
    // double quotes on it), so the expectation comes from the renderer
    // itself rather than a hardcoded quote character.
    let rendered =
        crate::agent::loop_commands::agent_verify_command(".", &windows_before, "after.json", None);
    let quoted = crate::agent::loop_commands::shell_arg(&windows_before);
    if !rendered.contains(&quoted) {
        return Err(format!("renderer left the token unquoted: {rendered}"));
    }
    let round_tripped = agent_command_spec_from_display(&rendered, std::path::Path::new("."))
        .ok_or("rendered route was not recoverable")?;
    if !round_tripped
        .args
        .windows(2)
        .any(|pair| pair == ["--before", windows_before.as_str()])
    {
        return Err(format!(
            "rendered token did not round-trip byte-for-byte: {:?}",
            round_tripped.args
        ));
    }
    Ok(())
}

/// #3231: outside single quotes the backslash keeps its escape meaning on
/// bash — unquoted and double-quoted tokens consume it as an escape. On the
/// Windows console the unquoted form is a literal separator (cmd.exe and
/// PowerShell keep it; the #7729 renderer emits it literally), so a pasted
/// native root stays one token there. Both host parses are pinned through
/// the pure `shell_words_for` core; the host-dependent `shell_words` alias
/// is deliberately not asserted here.
#[test]
fn backslash_outside_single_quotes_keeps_escape_semantics() -> Result<(), String> {
    if shell_words_for(r"a\b c", false) != Some(vec!["ab".to_string(), "c".to_string()]) {
        return Err("bash unquoted backslash must escape the next character".to_string());
    }
    if shell_words_for(r"a\b c", true) != Some(vec!["a\\b".to_string(), "c".to_string()]) {
        return Err("Windows unquoted backslash must stay a literal separator".to_string());
    }
    if shell_words_for(r#""a\b" c"#, false) != Some(vec!["ab".to_string(), "c".to_string()]) {
        return Err("bash double-quoted backslash must escape the next character".to_string());
    }
    if shell_words_for(r#""a\b" c"#, true) != Some(vec!["a\\b".to_string(), "c".to_string()]) {
        return Err("Windows double-quoted backslash must stay literal".to_string());
    }
    if shell_words_for(r"'a\b' c", false) != Some(vec!["a\\b".to_string(), "c".to_string()]) {
        return Err("single-quoted backslash must stay literal".to_string());
    }
    Ok(())
}

/// A pasted native Windows root stays one token unquoted, so the binder's
/// safety check can tell an inside root from a foreign one instead of
/// escape-eating the separators (advisory lane: `bind_portable_command`
/// with a pasted native drive root).
#[test]
fn windows_unquoted_native_root_stays_one_token() -> Result<(), String> {
    let root = format!("{}:\\ws\\sub", 'D');
    let command = format!("ripr agent verify --root {root} --json");
    let words = shell_words_for(&command, true)
        .ok_or_else(|| "Windows route was not recoverable".to_string())?;
    let expected: Vec<String> = ["ripr", "agent", "verify", "--root", root.as_str(), "--json"]
        .into_iter()
        .map(str::to_string)
        .collect();
    if words != expected {
        return Err(format!("native root did not remain one token: {words:?}"));
    }
    Ok(())
}

/// #7729: on Windows the renderer double-quotes values (cmd.exe and
/// PowerShell form, interior quote doubled), and the recovery parser must
/// rebuild exactly the original bytes — the spaced drive-letter root that
/// motivates the fix, plus an interior-quote value exercising the `""`
/// escape pair. Pure-core assertions so both directions run on any host.
/// #8152 review adds the routine case the original review flagged: a root
/// ending in a separator, where the renderer doubles the trailing run
/// before the closing quote.
#[test]
fn windows_double_quoted_tokens_round_trip_through_recovery() -> Result<(), String> {
    for value in [
        format!("C:{}tmp{}probe win space", '\\', '\\'),
        "with\"quote".to_string(),
        format!("C:{}repo{}", '\\', '\\'),
        "folder space\\".to_string(),
    ] {
        let rendered_token = crate::agent::loop_commands::shell_arg_for(&value, true);
        let command = format!("ripr check --root {rendered_token} --base main");
        let words = shell_words_for(&command, true)
            .ok_or_else(|| format!("Windows-quoted route was not recoverable: {command}"))?;
        if !words
            .windows(2)
            .any(|pair| pair == ["--root", value.as_str()])
        {
            return Err(format!(
                "Windows-quoted token did not round-trip: rendered {rendered_token:?}, parsed {words:?}"
            ));
        }
    }
    // #8152 review: a value carrying `$` or backtick keeps the
    // single-quote form on Windows (both console shells expand it inside
    // double quotes). The recovery parser fails closed on expansion
    // characters in every quote context — pre-existing policy that this
    // rendering now reaches on Windows too — so recovery is withheld for
    // these values rather than mistrusted; pasting stays safe in Git Bash
    // and PowerShell either way.
    for value in ["$(whoami)".to_string(), "price `$100".to_string()] {
        let rendered_token = crate::agent::loop_commands::shell_arg_for(&value, true);
        let command = format!("ripr check --root {rendered_token} --base main");
        if shell_words_for(&command, true).is_some() {
            return Err(format!(
                "expansion-bearing value must stay unrecoverable: rendered {rendered_token:?}"
            ));
        }
    }
    Ok(())
}

/// #3231 drift test: producer-owned typed routes carry the semantic
/// Windows-like token directly in `args[]`, built from semantic inputs —
/// they never parse their own display text through `shell_words`. A drift
/// here would re-establish display text as argv authority (#1906).
#[test]
fn producer_owned_routes_preserve_windows_argv_without_display_parsing() -> Result<(), String> {
    // Path arguments keep their semantic Windows bytes in argv; the root
    // is the portable role whatever the producer's concrete root (#3999).
    let windows_root = format!("C:{}ws{}repo", '\\', '\\');
    let windows_before = format!("C:{}ws{}before.json", '\\', '\\');
    let verify = agent_verify_command_spec(&windows_root, &windows_before, "after.json", None);
    if !verify
        .args
        .windows(2)
        .any(|pair| pair == ["--before", windows_before.as_str()])
        || !verify
            .args
            .windows(2)
            .any(|pair| pair == ["--root", PORTABLE_ROOT])
    {
        return Err(format!(
            "verify spec lost the semantic Windows token or the portable root in args: {:?}",
            verify.args
        ));
    }
    let receipt = agent_receipt_command_spec(&windows_root, &windows_before, "seam-a", None);
    if !receipt
        .args
        .windows(2)
        .any(|pair| pair == ["--verify-json", windows_before.as_str()])
        || !receipt
            .args
            .windows(2)
            .any(|pair| pair == ["--root", PORTABLE_ROOT])
    {
        return Err(format!(
            "receipt spec lost the semantic Windows token or the portable root in args: {:?}",
            receipt.args
        ));
    }
    Ok(())
}

#[test]
fn typed_route_recovery_rejects_arbitrary_test_commands() -> Result<(), String> {
    if agent_command_spec_from_display("cargo test pricing", std::path::Path::new(".")).is_some() {
        return Err("arbitrary test command was promoted without a producer".to_string());
    }
    if agent_command_spec_from_display(
        "ripr agent verify --root . --before before.json --after after.json --json && whoami",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err("compound shell command crossed the typed route boundary".to_string());
    }
    if agent_command_spec_from_display(
        "ripr agent verify --root . --before before.json --after after.json --json || whoami",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err(
            "alternate compound shell command crossed the typed route boundary".to_string(),
        );
    }
    if agent_command_spec_from_display(
        "ripr agent verify --root . --before before.json --after after.json --json \">\" verify.json", std::path::Path::new(".")
    )
    .is_some()
    {
        return Err("quoted redirection operator crossed the typed route boundary".to_string());
    }
    let verify = agent_command_spec_from_display(
        "ripr agent verify --root . --before before.json --after after.json --json > verify.json",
        std::path::Path::new("."),
    )
    .ok_or_else(|| "canonical verify route was not recoverable".to_string())?;
    if verify.execution_mode != CommandExecutionMode::ShellRequired {
        return Err("recovered verify redirect was not shell_required".to_string());
    }
    if verify.args.get(0..2) != Some(["agent".to_string(), "verify".to_string()].as_slice()) {
        return Err(format!(
            "recovered verify argv omitted route words: {:?}",
            verify.args
        ));
    }
    verify.validate().map_err(|err| err.to_string())?;

    let receipt = agent_command_spec_from_display(
        "ripr agent receipt --root . --verify-json verify.json --seam-id seam-a --json --out receipt.json", std::path::Path::new(".")
    )
    .ok_or_else(|| "canonical receipt route was not recoverable".to_string())?;
    if receipt.args.get(0..2) != Some(["agent".to_string(), "receipt".to_string()].as_slice()) {
        return Err(format!(
            "recovered receipt argv omitted route words: {:?}",
            receipt.args
        ));
    }
    if receipt.expected_writes != ["receipt.json".to_string()] {
        return Err(format!(
            "recovered receipt output path was not preserved: {:?}",
            receipt.expected_writes
        ));
    }
    if agent_command_spec_from_display(
        "ripr agent receipt --root . --verify-json verify.json --seam-id seam-a --json --out",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err("receipt route accepted a missing --out path".to_string());
    }
    receipt.validate().map_err(|err| err.to_string())
}

/// FIX #1617: regeneration and inspection specs exist for the retained
/// artifact routes, keep their roles and authority boundaries distinct
/// from verify/receipt, and round-trip semantic argv through shell
/// quoting (spaces, quotes, unicode) without argument loss.
#[test]
fn regeneration_and_inspection_specs_round_trip() -> Result<(), String> {
    // A producer binds its selected root before rendering (#3999).
    let bound = crate::agent::loop_commands::bound_root("./my repo");
    let root = bound.as_str();
    let seam_id = "seam:ünïcode \"quoted\"";
    let out_path = "target/ripr/artifacts/out file.json";

    let regeneration = super::agent_regeneration_command_spec(
        super::AgentArtifactRoute::Packet,
        root,
        seam_id,
        out_path,
    );
    ensure_role(
        &regeneration,
        crate::domain::CommandRole::Regeneration,
        crate::domain::CommandAuthorityBoundary::RegenerationRouteOnly,
    )?;
    if regeneration.execution_mode != crate::domain::CommandExecutionMode::ShellRequired {
        return Err("a redirect-writing regeneration route must be ShellRequired".to_string());
    }
    if regeneration.expected_writes != [out_path.to_string()] {
        return Err(format!(
            "regeneration expected writes must name the redirect target: {:?}",
            regeneration.expected_writes
        ));
    }
    // Semantic argv equality: the program args carry the values whole
    // (spaces, quotes, unicode included) — joining for the shell is the
    // display's job, never the spec's.
    let expected_args = vec![
        "agent".to_string(),
        "packet".to_string(),
        "--root".to_string(),
        PORTABLE_ROOT.to_string(),
        "--seam-id".to_string(),
        seam_id.to_string(),
        "--json".to_string(),
    ];
    if regeneration.args != expected_args {
        return Err(format!(
            "regeneration args must equal the semantic argv: {:?}",
            regeneration.args
        ));
    }
    // The display is produced by the same builder the legacy surfaces
    // render, so byte-parity with existing output is structural.
    if regeneration.display != super::agent_packet_command(root, seam_id, out_path) {
        return Err("regeneration display must match the legacy packet display".to_string());
    }
    regeneration.validate().map_err(|err| err.to_string())?;

    let inspection =
        super::agent_inspection_command_spec(super::AgentArtifactRoute::Brief, root, seam_id);
    ensure_role(
        &inspection,
        crate::domain::CommandRole::Inspection,
        crate::domain::CommandAuthorityBoundary::InspectionRouteOnly,
    )?;
    if inspection.execution_mode != crate::domain::CommandExecutionMode::Direct {
        return Err("a stdout inspection route must be Direct".to_string());
    }
    if !inspection.expected_writes.is_empty() {
        return Err("an inspection route must not declare writes".to_string());
    }
    inspection.validate().map_err(|err| err.to_string())?;

    // Roles are distinct slots: the four canonical ids never collide and
    // each carries its own role.
    let verify = super::agent_verify_command_spec(root, "before.json", "after.json", None);
    let receipt = super::agent_receipt_command_spec(root, "verify.json", seam_id, Some("r.json"));
    let ids = [
        (verify.command_id.as_str(), verify.role),
        (receipt.command_id.as_str(), receipt.role),
        (regeneration.command_id.as_str(), regeneration.role),
        (inspection.command_id.as_str(), inspection.role),
    ];
    for (index, (id, role)) in ids.iter().enumerate() {
        if ids[index + 1..]
            .iter()
            .any(|(other_id, other_role)| other_id == id || other_role == role)
        {
            return Err(format!("route id/role collision at `{id}` ({role:?})"));
        }
    }

    // Display recovery recognizes both artifact routes in both modes
    // and rejects their non-canonical shapes.
    let recovered =
        super::agent_command_spec_from_display(&regeneration.display, std::path::Path::new(root))
            .ok_or("the regeneration display was not recoverable")?;
    if recovered.role != crate::domain::CommandRole::Regeneration
        || recovered.execution_mode != crate::domain::CommandExecutionMode::ShellRequired
        || recovered.expected_writes != [out_path.to_string()]
        || !recovered.same_route(&regeneration)
    {
        return Err("regeneration recovery lost the typed facts".to_string());
    }
    let recovered =
        super::agent_command_spec_from_display(&inspection.display, std::path::Path::new(root))
            .ok_or("the inspection display was not recoverable")?;
    if recovered.role != crate::domain::CommandRole::Inspection
        || recovered.execution_mode != crate::domain::CommandExecutionMode::Direct
    {
        return Err("inspection recovery lost the typed facts".to_string());
    }
    if super::agent_command_spec_from_display(
        "ripr agent packet --root . --seam-id s --json --out out.json",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err(
            "artifact routes must not accept --out (the write is the redirect)".to_string(),
        );
    }
    if super::agent_command_spec_from_display(
        "ripr agent packet --root . --seam-id s --json > out.json extra",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err("artifact routes must not accept a redirect with trailing tokens".to_string());
    }
    // FIX (round-4 review): a traversing expected write fails validation,
    // so recovery keeps the route legacy-string-only.
    if super::agent_command_spec_from_display(
        "ripr agent packet --root . --seam-id s --json > ../outside.json",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err("a traversing expected write must stay legacy-string-only".to_string());
    }
    Ok(())
}

/// FIX #1617 slice 2: the three first_pr recovery surfaces recover
/// typed specs only at their exact token shapes; any deviation — wrong
/// flag order, unknown or missing flags, extra tokens, a compound `&&`
/// command — stays legacy-string-only.
/// #4287: first-pr anchors every gap-ledger path at the bound `--root`,
/// because `reports gap-ledger` resolves them against its working
/// directory. Recovery maps the anchored values back to root-relative
/// argv and writes; a path outside the selected root stays
/// legacy-string-only.
#[test]
fn anchored_gap_ledger_displays_recover_root_relative_argv() -> Result<(), String> {
    use crate::agent::loop_commands::{anchored_redirect_target, bound_root, shell_arg};
    let selected = std::path::Path::new(".");
    let root = bound_root(".");
    let anchored = |path: &str| shell_arg(&anchored_redirect_target(".", path));
    let args = |pairs: &[(&str, &str)]| {
        let mut args = vec!["reports".to_string(), "gap-ledger".to_string()];
        for (flag, value) in pairs {
            args.push((*flag).to_string());
            args.push((*value).to_string());
        }
        args
    };
    let writes = vec![
        "target/ripr/reports/gap-decision-ledger.json".to_string(),
        "target/ripr/reports/gap-decision-ledger.md".to_string(),
    ];

    let repo_exposure = format!(
        "ripr reports gap-ledger --root {} --repo-exposure {} --out {} --out-md {}",
        shell_arg(&root),
        anchored("target/ripr/reports/repo-exposure.json"),
        anchored("target/ripr/reports/gap-decision-ledger.json"),
        anchored("target/ripr/reports/gap-decision-ledger.md"),
    );
    let spec = super::report_regeneration_command_spec_from_display(&repo_exposure, selected)
        .ok_or_else(|| {
            format!("anchored repo-exposure route was not recovered: {repo_exposure}")
        })?;
    if spec.args
        != args(&[
            ("--root", "."),
            ("--repo-exposure", "target/ripr/reports/repo-exposure.json"),
            ("--out", "target/ripr/reports/gap-decision-ledger.json"),
            ("--out-md", "target/ripr/reports/gap-decision-ledger.md"),
        ])
        || spec.expected_writes != writes
    {
        return Err(format!("unexpected anchored repo-exposure spec: {spec:?}"));
    }

    let check_output = format!(
        "ripr reports gap-ledger --check-output {} --root {} --out {} --out-md {}",
        anchored("target/ripr/reports/check.json"),
        shell_arg(&root),
        anchored("target/ripr/reports/gap-decision-ledger.json"),
        anchored("target/ripr/reports/gap-decision-ledger.md"),
    );
    let spec = super::report_regeneration_command_spec_from_display(&check_output, selected)
        .ok_or_else(|| format!("anchored check-output route was not recovered: {check_output}"))?;
    if spec.args
        != args(&[
            ("--check-output", "target/ripr/reports/check.json"),
            ("--root", "."),
            ("--out", "target/ripr/reports/gap-decision-ledger.json"),
            ("--out-md", "target/ripr/reports/gap-decision-ledger.md"),
        ])
        || spec.expected_writes != writes
    {
        return Err(format!("unexpected anchored check-output spec: {spec:?}"));
    }

    // An input or output outside the selected root fails closed.
    let outside = shell_arg(&anchored_redirect_target(
        "../ripr-outside-root",
        "target/ripr/reports/gap-decision-ledger.json",
    ));
    for display in [
        repo_exposure.replacen(
            &anchored("target/ripr/reports/gap-decision-ledger.json"),
            &outside,
            1,
        ),
        check_output.replacen(&anchored("target/ripr/reports/check.json"), &outside, 1),
    ] {
        if super::report_regeneration_command_spec_from_display(&display, selected).is_some() {
            return Err(format!(
                "a path outside the selected root gained a typed spec: {display}"
            ));
        }
    }
    Ok(())
}

/// #4287: a Unix root whose directory name carries a literal `\\` keeps
/// it in the rendered display, and typed recovery binds that display to
/// the same selected root.
#[cfg(unix)]
#[test]
fn backslash_root_display_recovers_its_typed_route() -> Result<(), String> {
    use crate::agent::loop_commands::{bound_root, check_repo_exposure_command};
    let scratch = ScratchDir::new("ripr-backslash-recovery")?;
    let base = scratch.path().to_path_buf();
    let root = base.join("team\\repo");
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let bound = bound_root(&root.to_string_lossy());
    let display = check_repo_exposure_command(&bound, "instant", "target/ripr/out.json");
    let spec = super::report_regeneration_command_spec_from_display(&display, &root);
    let spec = spec.ok_or_else(|| format!("backslash-root display did not recover: {display}"))?;
    if spec.expected_writes != ["target/ripr/out.json"]
        || !spec.args.windows(2).any(|pair| pair == ["--root", "."])
    {
        return Err(format!("unexpected backslash-root spec: {spec:?}"));
    }
    Ok(())
}

/// #6960: a root spelled through a symlink and then `..` keeps that
/// spelling when bound, and the display it produces still recovers its
/// typed route: the recovery anchor cleans the same way the producer did.
#[cfg(unix)]
#[test]
fn symlink_parent_root_display_recovers_its_typed_route() -> Result<(), String> {
    use crate::agent::loop_commands::{bound_root, check_repo_exposure_command};
    let scratch = ScratchDir::new("ripr-symlink-recovery")?;
    let base = scratch.path().to_path_buf();
    std::fs::create_dir_all(base.join("outside/child")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(base.join("outside/repo")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(base.join("work")).map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(base.join("outside/child"), base.join("work/link"))
        .map_err(|err| err.to_string())?;
    let root = base.join("work/link/../repo");
    let bound = bound_root(&root.to_string_lossy());
    let display = check_repo_exposure_command(&bound, "instant", "target/ripr/out.json");
    let spec = super::report_regeneration_command_spec_from_display(&display, &root);
    if !bound.ends_with("/work/link/../repo") {
        return Err(format!("bound root lost the symlink's `..`: {bound}"));
    }
    let spec = spec.ok_or_else(|| format!("symlink-parent display did not recover: {display}"))?;
    if spec.expected_writes != ["target/ripr/out.json"]
        || !spec.args.windows(2).any(|pair| pair == ["--root", "."])
    {
        return Err(format!("unexpected symlink-parent spec: {spec:?}"));
    }
    Ok(())
}

#[test]
fn first_pr_report_routes_recover_exact_shapes_and_reject_deviations() -> Result<(), String> {
    // Route 1: the repo-exposure check redirect (route word at index 1),
    // built by the same renderer first_pr emits for byte parity.
    let check_display = crate::agent::loop_commands::check_repo_exposure_command(
        ".",
        "instant",
        "target/ripr/reports/repo-exposure.json",
    );
    let check = super::report_regeneration_command_spec_from_display(
        &check_display,
        std::path::Path::new("."),
    )
    .ok_or("the repo-exposure check route was not recoverable")?;
    ensure_role(
        &check,
        CommandRole::Regeneration,
        CommandAuthorityBoundary::RegenerationRouteOnly,
    )?;
    if check.command_id != "ripr:check:repo-exposure" {
        return Err(format!("unexpected check command id: {}", check.command_id));
    }
    if check.execution_mode != CommandExecutionMode::ShellRequired {
        return Err("the redirect check route must be ShellRequired".to_string());
    }
    if check.expected_writes != ["target/ripr/reports/repo-exposure.json"] {
        return Err(format!(
            "check expected writes must name the redirect target: {:?}",
            check.expected_writes
        ));
    }
    if check.args
        != [
            "check".to_string(),
            "--root".to_string(),
            ".".to_string(),
            "--mode".to_string(),
            "instant".to_string(),
            "--format".to_string(),
            "repo-exposure-json".to_string(),
        ]
    {
        return Err(format!(
            "check argv must stop before the redirect: {:?}",
            check.args
        ));
    }
    check.validate().map_err(|err| err.to_string())?;

    // Route 2: the repo-exposure gap-ledger bridge.
    let repo_exposure_display = "ripr reports gap-ledger --repo-exposure target/ripr/reports/repo-exposure.json --out target/ripr/reports/gap-decision-ledger.json --out-md target/ripr/reports/gap-decision-ledger.md";
    let repo_exposure = super::report_regeneration_command_spec_from_display(
        repo_exposure_display,
        std::path::Path::new("."),
    )
    .ok_or("the repo-exposure gap-ledger route was not recoverable")?;
    ensure_role(
        &repo_exposure,
        CommandRole::Regeneration,
        CommandAuthorityBoundary::RegenerationRouteOnly,
    )?;
    if repo_exposure.command_id != "ripr:reports:gap-ledger" {
        return Err(format!(
            "unexpected gap-ledger command id: {}",
            repo_exposure.command_id
        ));
    }
    if repo_exposure.execution_mode != CommandExecutionMode::Direct {
        return Err("the gap-ledger routes write their own outputs, so must be Direct".to_string());
    }
    if repo_exposure.expected_writes
        != [
            "target/ripr/reports/gap-decision-ledger.json".to_string(),
            "target/ripr/reports/gap-decision-ledger.md".to_string(),
        ]
    {
        return Err(format!(
            "gap-ledger expected writes must name --out then --out-md: {:?}",
            repo_exposure.expected_writes
        ));
    }
    repo_exposure.validate().map_err(|err| err.to_string())?;

    // Route 3: the check-output gap-ledger bridge.
    let check_output = super::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --check-output target/ripr/reports/check.json --root . --out ledger.json --out-md ledger.md", std::path::Path::new(".")
    )
    .ok_or("the check-output gap-ledger route was not recoverable")?;
    if check_output.command_id != "ripr:reports:gap-ledger"
        || check_output.execution_mode != CommandExecutionMode::Direct
        || check_output.expected_writes != ["ledger.json".to_string(), "ledger.md".to_string()]
    {
        return Err("check-output gap-ledger recovery lost the typed facts".to_string());
    }
    check_output.validate().map_err(|err| err.to_string())?;

    // FIX (round-2 review): a display with only --out still writes the
    // Markdown twin derived via with_extension(out, "md") — both actual
    // writes must be represented. Repo-exposure 7-token shape:
    let derived = super::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json",
        std::path::Path::new("."),
    )
    .ok_or("the single-output gap-ledger route was not recoverable")?;
    if derived.expected_writes
        != [
            "ledger.json".to_string(),
            "target/ripr/reports/gap-decision-ledger.md".to_string(),
        ]
    {
        return Err(format!(
            "default Markdown output missing from expected writes: {:?}",
            derived.expected_writes
        ));
    }
    derived.validate().map_err(|err| err.to_string())?;
    // Check-output 9-token shape with the twin derived from a
    // multi-dot name (with_extension replaces the extension).
    let derived = super::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --check-output check.json --root . --out day.one.json",
        std::path::Path::new("."),
    )
    .ok_or("the single-output check-output bridge was not recoverable")?;
    if derived.expected_writes
        != [
            "day.one.json".to_string(),
            "target/ripr/reports/gap-decision-ledger.md".to_string(),
        ]
    {
        return Err(format!(
            "check-output single-override writes must name the CLI default Markdown: {:?}",
            derived.expected_writes
        ));
    }
    // A display without any output flag fails closed: the exact shape
    // cannot state the route's writes.
    if super::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --repo-exposure repo.json",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err(
            "a gap-ledger route without output flags must stay legacy-string-only".to_string(),
        );
    }

    // Values are matched by position: dash-prefixed values keep typed
    // recovery exactly as the CLI would parse them.
    if super::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --repo-exposure -repo.json --out -ledger.json --out-md -ledger.md",
        std::path::Path::new("."),
    )
    .is_none()
    {
        return Err("dash-prefixed positional values must keep typed recovery".to_string());
    }

    // Deviations fail closed. Wrong flag order:
    if super::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --out ledger.json --repo-exposure repo.json --out-md ledger.md",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err("a reordered gap-ledger route must stay legacy-string-only".to_string());
    }
    // Unknown flag:
    if super::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md --format repo-exposure-json", std::path::Path::new(".")
    )
    .is_some()
    {
        return Err("an unknown flag must stay legacy-string-only".to_string());
    }
    // Wrong --format value:
    if super::report_regeneration_command_spec_from_display(
        "ripr check --root . --mode instant --format agent-seam-packets-json > out.json",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err(
            "a non repo-exposure-json check route must stay legacy-string-only".to_string(),
        );
    }
    // FIX (round-2 review): the --mode value must come from the CLI
    // vocabulary (cli/parse/mode.rs); anything else fails closed.
    if super::report_regeneration_command_spec_from_display(
        "ripr check --root . --mode bogus --format repo-exposure-json > out.json",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err("an unsupported mode must stay legacy-string-only".to_string());
    }
    for mode in ["instant", "draft", "fast", "deep", "ready"] {
        let display =
            format!("ripr check --root . --mode {mode} --format repo-exposure-json > repo.json");
        if super::report_regeneration_command_spec_from_display(&display, std::path::Path::new("."))
            .is_none()
        {
            return Err(format!("supported mode `{mode}` must keep typed recovery"));
        }
    }
    // Extra token after the redirect:
    if super::report_regeneration_command_spec_from_display(
        "ripr check --root . --mode instant --format repo-exposure-json > out.json extra",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err("an extra trailing token must stay legacy-string-only".to_string());
    }
    // A compound && command first_pr renders for the default python
    // bridge is two routes in one shell line — neither half alone.
    if super::report_regeneration_command_spec_from_display(
        "ripr check --root . --base origin/main --json > target/ripr/reports/check.json && ripr reports gap-ledger --check-output target/ripr/reports/check.json --root . --out target/ripr/reports/gap-decision-ledger.json --out-md target/ripr/reports/gap-decision-ledger.md", std::path::Path::new(".")
    )
    .is_some()
    {
        return Err("a compound && command must stay legacy-string-only".to_string());
    }
    // FIX (round-1 review): the loop-template routes pass the same
    // validation — a traversing output path stays legacy-string-only.
    if super::report_regeneration_command_spec_from_display(
        "ripr pr-review front-panel --root . --pr-guidance guidance.md --out ../outside.json",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err(
            "a loop route with a traversing write must stay legacy-string-only".to_string(),
        );
    }
    // FIX (round-2 review): the panel requires at least one explicit
    // artifact input — the corpus display with only --root/--out is an
    // invalid command per the CLI and stays legacy-string-only.
    if super::report_regeneration_command_spec_from_display(
        "ripr pr-review front-panel --root . --out panel.json --out-md panel.md",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err(
            "front-panel without an artifact input must stay legacy-string-only".to_string(),
        );
    }
    // Template lookup is by route word: front-panel must not accept an
    // index-only flag, and index requires its own mandatory flags.
    if super::report_regeneration_command_spec_from_display(
        "ripr pr-review front-panel --root . --reports-dir target/ripr/reports --pr-guidance guidance.md --out panel.json --out-md panel.md", std::path::Path::new(".")
    )
    .is_some()
    {
        return Err("front-panel accepted an index-only flag".to_string());
    }
    if super::report_regeneration_command_spec_from_display(
        "ripr reports index --root . --out index.json --out-md index.md",
        std::path::Path::new("."),
    )
    .is_some()
    {
        return Err("index accepted a display missing --reports-dir".to_string());
    }

    // FIX (round-2 review): each supported input family recovers, with
    // the input flag carried in argv and the outputs named as writes.
    for (label, input_flag) in [
        ("pr-guidance", "--pr-guidance"),
        ("ledger", "--ledger"),
        ("receipt", "--receipt"),
    ] {
        let display = format!(
            "ripr pr-review front-panel --root . {input_flag} artifacts/{label}.json --out panel.json --out-md panel.md"
        );
        let panel = super::report_regeneration_command_spec_from_display(
            &display,
            std::path::Path::new("."),
        )
        .ok_or_else(|| format!("the front-panel {label} form must keep recovering"))?;
        if panel.command_id != "ripr:pr-review:front-panel"
            || panel.execution_mode != CommandExecutionMode::Direct
            || panel.expected_writes != ["panel.json".to_string(), "panel.md".to_string()]
        {
            return Err(format!(
                "front-panel {label} recovery lost the typed facts: {:?}",
                panel.expected_writes
            ));
        }
        if !panel.args.contains(&input_flag.to_string()) {
            return Err(format!(
                "front-panel {label} argv must carry the input flag: {:?}",
                panel.args
            ));
        }
        panel.validate().map_err(|err| err.to_string())?;
    }
    // The remaining input families are inside the allowed template.
    if super::report_regeneration_command_spec_from_display(
        "ripr pr-review front-panel --receipt r.json --gate-decision gate.json --zero-status zero.json --coverage-frontier frontier.json --out panel.json --out-md panel.md", std::path::Path::new(".")
    )
    .is_none()
    {
        return Err("front-panel multi-input form must keep recovering".to_string());
    }

    // The pre-existing loop-template routes keep working unchanged.
    let front_panel = super::report_regeneration_command_spec_from_display(
        "ripr pr-review front-panel --root . --assistant-proof proof.json --out panel.json --out-md panel.md", std::path::Path::new(".")
    )
    .ok_or("the front-panel loop route must keep recovering")?;
    if front_panel.command_id != "ripr:pr-review:front-panel" {
        return Err(format!(
            "unexpected front-panel id: {}",
            front_panel.command_id
        ));
    }
    let index = super::report_regeneration_command_spec_from_display(
        "ripr reports index --root . --reports-dir target/ripr/reports --out index.json --out-md index.md", std::path::Path::new(".")
    )
    .ok_or("the reports index loop route must keep recovering")?;
    if index.command_id != "ripr:reports:index" {
        return Err(format!("unexpected reports index id: {}", index.command_id));
    }
    Ok(())
}

#[test]
fn producer_command_specs_never_carry_wire_rejected_command_ids() -> Result<(), String> {
    const REJECTED_PREFIX: &str = "ripr:producer:wire-rejected:";
    const INVALID_FALLBACK: &str = "ripr:producer-wire-invalid";
    let before = WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT;
    let after = WORKFLOW_AFTER_SNAPSHOT_ARTIFACT;
    let verify_out = WORKFLOW_AGENT_VERIFY_ARTIFACT;
    let specs = [
        agent_verify_command_spec(PORTABLE_ROOT, before, after, Some(verify_out)),
        agent_receipt_command_spec(PORTABLE_ROOT, verify_out, "seam:example", None),
        repair_start_command_spec(PORTABLE_ROOT, "seam:example"),
    ];
    for spec in specs {
        let id = spec.command_id.as_str();
        if id == INVALID_FALLBACK || id.starts_with(REJECTED_PREFIX) {
            return Err(format!("producer route must not use fallback id `{id}`"));
        }
    }
    Ok(())
}
