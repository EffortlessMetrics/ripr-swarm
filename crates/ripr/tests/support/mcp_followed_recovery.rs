//! #20434: each failed `ripr_refresh` names a next step that works when
//! followed. Every case produces the failure on a throwaway repository over
//! `ripr mcp --stdio`, then does what the answer printed.

use super::*;

const LIMIT: Duration = Duration::from_mins(3);
const BOUNDARY: &str = "pub fn f(x: i32) -> bool { x > 3 }\n";

/// A directory outside every Git work tree: the repository's cargo config
/// points TMPDIR inside its own checkout, so `/tmp` is used.
fn scratch(label: &str) -> Result<(PathBuf, FixtureGuard), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let base = PathBuf::from("/tmp").join(format!(
        "ripr-mcp-followed-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&base).map_err(|error| error.to_string())?;
    let base = base.canonicalize().map_err(|error| error.to_string())?;
    let guard = FixtureGuard { root: base.clone() };
    Ok((base, guard))
}

fn write_source(root: &Path, text: &str) -> Result<(), String> {
    std::fs::write(root.join("src/lib.rs"), text).map_err(|error| error.to_string())
}

fn init_crate(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"followed\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    write_source(root, BOUNDARY)?;
    fixture_git_ok(root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(root, &["config", "user.name", "ripr fixture"])?;
    fixture_git_ok(root, &["config", "user.email", "fixture@ripr.invalid"])
}

/// `main` and the checked-out `feat`, which changes the boundary.
fn init_feature_repo(root: &Path) -> Result<(), String> {
    init_crate(root)?;
    commit_fixture(root, "base")?;
    fixture_git_ok(root, &["checkout", "-qb", "feat"])?;
    write_source(root, &BOUNDARY.replace('>', ">="))?;
    commit_fixture(root, "change")
}

fn session(root: &Path) -> Result<SequentialStdio, String> {
    let mut session = SequentialStdio::spawn(root)?;
    session.call("discover", "server/discover", json!({}), LIMIT)?;
    Ok(session)
}

fn refresh(session: &mut SequentialStdio, arguments: Value) -> Result<Value, String> {
    let reply = session.call_tool("refresh", "ripr_refresh", arguments, LIMIT)?;
    reply
        .pointer("/result/structuredContent")
        .cloned()
        .ok_or_else(|| format!("refresh carried no document: {reply}"))
}

fn failure_text(document: &Value, field: &str) -> Result<String, String> {
    document
        .pointer(&format!("/attempt/failure/{field}"))
        .or_else(|| document.pointer(&format!("/failure/{field}")))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("no failure {field}: {document}"))
}

fn require_completed(document: &Value, step: &str) -> Result<(), String> {
    if document.pointer("/attempt/state").and_then(Value::as_str) == Some("completed") {
        Ok(())
    } else {
        Err(format!("following {step} must complete: {document}"))
    }
}

/// The literal `ripr_refresh` argument objects a recovery prints, in order.
fn printed_arguments(recovery: &str) -> Vec<Value> {
    recovery
        .match_indices("{\"")
        .filter_map(|(at, _)| {
            serde_json::Deserializer::from_str(&recovery[at..])
                .into_iter::<Value>()
                .next()?
                .ok()
        })
        .collect()
}

/// The `--root <dir>` a recovery prints, without its shell quotes.
fn printed_root(recovery: &str) -> Result<PathBuf, String> {
    recovery
        .split_once("--root ")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(root, _)| PathBuf::from(root.trim_matches('\'')))
        .ok_or_else(|| format!("recovery names no root: {recovery}"))
}

#[cfg(unix)]
#[test]
fn conflicted_tree_recovery_resolves_and_offers_the_committed_read() -> Result<(), String> {
    for operation in ["merge", "rebase"] {
        let (root, _guard) = scratch(operation)?;
        init_feature_repo(&root)?;
        fixture_git_ok(&root, &["checkout", "-qb", "other", "main"])?;
        write_source(&root, &BOUNDARY.replace("3", "9"))?;
        commit_fixture(&root, "other")?;
        fixture_git_ok(&root, &["checkout", "-q", "feat"])?;
        if fixture_git_ok(&root, &[operation, "other"]).is_ok() {
            return Err(format!("the {operation} must stop on a conflict"));
        }
        let mut session = session(&root)?;
        let failed = refresh(&mut session, json!({}))?;
        let recovery = failure_text(&failed, "recovery")?;
        if failure_text(&failed, "code")? != "unsupported_profile"
            || !recovery.contains("Resolve the conflict")
            || recovery.contains("narrow the diff")
        {
            return Err(format!("{operation}: wrong recovery: {recovery}"));
        }
        let printed = printed_arguments(&recovery);
        let [retry, meanwhile] = printed.as_slice() else {
            return Err(format!("{operation}: expected two calls: {recovery}"));
        };
        require_completed(
            &refresh(&mut session, meanwhile.clone())?,
            "the meanwhile read",
        )?;
        write_source(&root, &BOUNDARY.replace("> 3", ">= 9"))?;
        fixture_git_ok(&root, &["add", "src/lib.rs"])?;
        require_completed(
            &refresh(&mut session, retry.clone())?,
            "resolve, add, retry",
        )?;
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn unborn_repository_recovery_names_steps_that_work() -> Result<(), String> {
    let (root, _guard) = scratch("unborn")?;
    init_crate(&root)?;
    let mut session = session(&root)?;
    let mut recovery = String::new();
    for arguments in [
        json!({}),
        json!({"base": "main", "source": "committed"}),
        json!({"source": "worktree"}),
    ] {
        recovery = failure_text(&refresh(&mut session, arguments)?, "recovery")?;
        if !recovery.contains("no commit yet") || !recovery.contains("add <path>`") {
            return Err(format!("wrong unborn recovery: {recovery}"));
        }
    }
    // Route one: stage, then the printed call.
    fixture_git_ok(&root, &["add", "Cargo.toml", "src/lib.rs"])?;
    let printed = printed_arguments(&recovery);
    let [call] = printed.as_slice() else {
        return Err(format!("expected one call: {recovery}"));
    };
    require_completed(
        &refresh(&mut session, call.clone())?,
        "git add, then the call",
    )?;
    // Route two: commit once, then retry.
    commit_fixture(&root, "first")?;
    require_completed(&refresh(&mut session, json!({}))?, "commit, then retry")?;
    // Control: with a commit, a bad base keeps the other-base route.
    let bad = refresh(&mut session, json!({"base": "nope", "source": "committed"}))?;
    let recovery = failure_text(&bad, "recovery")?;
    if recovery.contains("no commit yet") || !recovery.contains("different `base`") {
        return Err(format!("a born repository keeps its route: {recovery}"));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn marker_less_roots_inside_git_are_never_told_to_git_init() -> Result<(), String> {
    let (base, _guard) = scratch("git-init")?;
    let repo = base.join("repo");
    init_feature_repo(&repo)?;
    let bare = base.join("bare.git");
    let bare_text = bare.to_str().ok_or("path is not UTF-8")?;
    fixture_git_ok(&repo, &["clone", "-q", "--bare", ".", bare_text])?;
    let plain = base.join("plain");
    std::fs::create_dir_all(&plain).map_err(|error| error.to_string())?;

    let answer = |root: &Path| -> Result<(String, String, String), String> {
        let startup = worktree_ripr()
            .args(["mcp", "--stdio", "--root"])
            .arg(root)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| error.to_string())?;
        let failed = refresh(&mut session(root)?, json!({}))?;
        Ok((
            failure_text(&failed, "detail")?,
            failure_text(&failed, "recovery")?,
            String::from_utf8_lossy(&startup.stderr).into_owned(),
        ))
    };

    // A subdirectory: restart at the printed root, then refresh.
    let (detail, recovery, stderr) = answer(&repo.join("src"))?;
    if [&detail, &recovery, &stderr]
        .iter()
        .any(|text| text.contains("git init"))
    {
        return Err(format!("subdirectory told to git init: {detail} {stderr}"));
    }
    let named = printed_root(&recovery)?;
    if named != repo {
        return Err(format!("must name the enclosing root: {recovery}"));
    }
    require_completed(
        &refresh(&mut session(&named)?, json!({}))?,
        "the enclosing root",
    )?;

    // A bare repository: run the printed command, restart in the work tree.
    let (detail, recovery, stderr) = answer(&bare)?;
    if [&detail, &recovery, &stderr]
        .iter()
        .any(|text| text.contains("git init"))
        || !detail.contains("bare repository")
    {
        return Err(format!(
            "bare repository answer: {detail} {recovery} {stderr}"
        ));
    }
    let git_dir = format!("--git-dir={bare_text}");
    if !recovery.contains(&format!("git {git_dir} worktree add <path>")) {
        return Err(format!("must print the work-tree command: {recovery}"));
    }
    let checkout = base.join("checkout");
    let checkout_text = checkout.to_str().ok_or("path is not UTF-8")?;
    fixture_git_ok(&base, &[&git_dir, "worktree", "add", checkout_text])?;
    require_completed(
        &refresh(&mut session(&checkout)?, json!({}))?,
        "the bare work tree",
    )?;

    // Control: a directory that is in no repository keeps the advice.
    let (detail, _, stderr) = answer(&plain)?;
    if !detail.contains("run `git init` there") || !stderr.contains("run `git init` there") {
        return Err(format!("a plain directory keeps git init: {detail}"));
    }
    Ok(())
}

/// The root is removed by a PATH shim at the refresh's `git rev-parse HEAD`,
/// so it vanishes after the analysis read it, with no timing race.
#[cfg(unix)]
#[test]
fn root_deleted_during_a_refresh_answers_restart() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH").ok_or("PATH unavailable")?;
    let git = std::env::split_paths(&path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .ok_or("git executable unavailable")?;
    for source in ["committed", "worktree"] {
        let (base, _guard) = scratch(&format!("deleted-{source}"))?;
        let root = base.join("repo");
        init_feature_repo(&root)?;
        if source == "worktree" {
            write_source(&root, &BOUNDARY.replace("3", "5"))?;
        }
        let shim = format!(
            "#!/bin/sh\nprev=; last=\nfor arg in \"$@\"; do prev=$last; last=$arg; done\n\
             if [ \"$prev $last\" = 'rev-parse HEAD' ]; then rm -rf '{}'; fi\nexec '{}' \"$@\"\n",
            root.display(),
            git.display()
        );
        let shim_path = base.join("git");
        std::fs::write(&shim_path, shim).map_err(|error| error.to_string())?;
        std::fs::set_permissions(&shim_path, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
        let shimmed =
            std::env::join_paths(std::iter::once(base.clone()).chain(std::env::split_paths(&path)))
                .map_err(|error| error.to_string())?;
        let shimmed = shimmed.to_str().ok_or("PATH is not UTF-8")?;
        let mut session = SequentialStdio::spawn_with_env(&root, &[("PATH", shimmed)])?;
        session.call("discover", "server/discover", json!({}), LIMIT)?;
        let mut answers = Vec::new();
        for _ in 0..2 {
            let failed = refresh(&mut session, json!({"base": "main", "source": source}))?;
            if failure_text(&failed, "detail")?.contains("git is installed") {
                return Err(format!("{source}: detail blames git: {failed}"));
            }
            // Only the attempt that lost the root mid-run is this owner's
            // wording; the retry keeps the check producer's own detail.
            if answers.is_empty() && !failure_text(&failed, "detail")?.contains("does not exist") {
                return Err(format!(
                    "{source}: detail must name the gone root: {failed}"
                ));
            }
            answers.push(failure_text(&failed, "recovery")?);
        }
        if root.exists() {
            return Err(format!("{source}: the shim never removed the root"));
        }
        // The in-flight answer is already the one the next call gives.
        if answers[0] != answers[1]
            || !answers[0].contains("do not retry")
            || !answers[0].contains("restart the server")
        {
            return Err(format!(
                "{source}: in-flight and retry answers differ: {answers:?}"
            ));
        }
    }
    Ok(())
}
