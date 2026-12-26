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

const MARKED: &str = "<<<<<<< HEAD\npub fn f(x: i32) -> bool { x >= 3 }\n=======\npub fn f(x: i32) -> bool { x > 9 }\n>>>>>>> other\n";

/// The one `git ... grep` command a recovery prints, run as printed; `true`
/// when it finds a marker line.
#[cfg(unix)]
fn printed_grep_finds(recovery: &str) -> Result<bool, String> {
    let command = recovery
        .split('`')
        .find(|part| part.starts_with("git -C ") && part.contains(" grep "))
        .ok_or_else(|| format!("recovery prints no grep: {recovery}"))?;
    let status = Command::new("sh")
        .args(["-c", command])
        .current_dir("/")
        .stdout(Stdio::null())
        .status()
        .map_err(|error| error.to_string())?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        other => Err(format!("`{command}` failed: {other:?}")),
    }
}

/// Markers with no unmerged index entry: there is nothing for `git status` to
/// list and no committed read to offer while `HEAD` holds them.
#[cfg(unix)]
#[test]
fn markers_outside_an_operation_say_find_and_remove_them() -> Result<(), String> {
    for (label, committed, arguments) in [
        ("dirty-edit", true, json!({})),
        ("staged", false, json!({})),
        (
            "committed-read",
            true,
            json!({"base": "main", "source": "committed"}),
        ),
    ] {
        let (root, _guard) = scratch(label)?;
        init_feature_repo(&root)?;
        write_source(&root, MARKED)?;
        if committed {
            commit_fixture(&root, "markers")?;
        } else {
            fixture_git_ok(&root, &["add", "src/lib.rs"])?;
        }
        if label == "dirty-edit" {
            let manifest = root.join("Cargo.toml");
            let mut text = std::fs::read_to_string(&manifest).map_err(|error| error.to_string())?;
            text.push_str("# unrelated\n");
            std::fs::write(&manifest, text).map_err(|error| error.to_string())?;
        }
        let mut session = session(&root)?;
        let recovery = failure_text(&refresh(&mut session, arguments)?, "recovery")?;
        if recovery.contains("conflicted files")
            || recovery.contains("meanwhile")
            || !printed_grep_finds(&recovery)?
        {
            return Err(format!("{label}: wrong recovery: {recovery}"));
        }
        let retry = printed_arguments(&recovery)
            .first()
            .cloned()
            .ok_or_else(|| format!("{label}: no call: {recovery}"))?;
        write_source(&root, &BOUNDARY.replace("> 3", ">= 9"))?;
        if label == "committed-read" {
            commit_fixture(&root, "remove markers")?;
        }
        require_completed(&refresh(&mut session, retry)?, label)?;
    }
    Ok(())
}

/// Removing committed markers leaves them on the removed side of a diff
/// against `HEAD`; the answer's last call, after a commit, reads past them.
#[cfg(unix)]
#[test]
fn markers_left_only_in_removed_lines_say_commit_the_removal() -> Result<(), String> {
    let (root, _guard) = scratch("removed")?;
    init_feature_repo(&root)?;
    write_source(&root, MARKED)?;
    commit_fixture(&root, "markers")?;
    write_source(&root, BOUNDARY)?;
    let mut session = session(&root)?;
    let failed = refresh(&mut session, json!({"base": "HEAD", "source": "worktree"}))?;
    let recovery = failure_text(&failed, "recovery")?;
    if printed_grep_finds(&recovery)? || !recovery.contains("commit the removal") {
        return Err(format!("wrong recovery: {recovery}"));
    }
    let after = printed_arguments(&recovery)
        .pop()
        .ok_or_else(|| format!("no call: {recovery}"))?;
    commit_fixture(&root, "remove markers")?;
    require_completed(&refresh(&mut session, after)?, "commit the removal")
}

/// Mid-merge on a branch whose `HEAD` already holds markers: the committed
/// read would fail, so it is not offered.
#[cfg(unix)]
#[test]
fn a_conflict_over_committed_markers_offers_no_committed_read() -> Result<(), String> {
    let (root, _guard) = scratch("merge-marked")?;
    init_feature_repo(&root)?;
    std::fs::write(root.join("src/marked.rs"), MARKED).map_err(|error| error.to_string())?;
    commit_fixture(&root, "markers")?;
    fixture_git_ok(&root, &["checkout", "-qb", "other", "main"])?;
    write_source(&root, &BOUNDARY.replace("3", "9"))?;
    commit_fixture(&root, "other")?;
    fixture_git_ok(&root, &["checkout", "-q", "feat"])?;
    if fixture_git_ok(&root, &["merge", "other"]).is_ok() {
        return Err("the merge must stop on a conflict".to_string());
    }
    let recovery = failure_text(&refresh(&mut session(&root)?, json!({}))?, "recovery")?;
    if !recovery.contains("conflicted files") || recovery.contains("meanwhile") {
        return Err(format!("wrong recovery: {recovery}"));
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
    commit_fixture(&root, "first")?;
    require_completed(&refresh(&mut session, json!({}))?, "after a first commit")?;
    // Control: with a commit, a bad base keeps the other-base route.
    let bad = refresh(&mut session, json!({"base": "nope", "source": "committed"}))?;
    let recovery = failure_text(&bad, "recovery")?;
    if recovery.contains("no commit yet") || !recovery.contains("different `base`") {
        return Err(format!("a born repository keeps its route: {recovery}"));
    }

    // An orphan branch beside committed ones: a first commit there would
    // share no history with them, so only the staged route is offered.
    let (orphan, _orphan_guard) = scratch("orphan")?;
    init_crate(&orphan)?;
    commit_fixture(&orphan, "base")?;
    fixture_git_ok(&orphan, &["branch", "-m", "trunk"])?;
    fixture_git_ok(&orphan, &["checkout", "-q", "--orphan", "new"])?;
    let mut session = self::session(&orphan)?;
    let recovery = failure_text(&refresh(&mut session, json!({}))?, "recovery")?;
    if !recovery.contains("no commit yet") || recovery.contains("commit once") {
        return Err(format!("wrong orphan recovery: {recovery}"));
    }
    let printed = printed_arguments(&recovery);
    let [call] = printed.as_slice() else {
        return Err(format!("expected one call: {recovery}"));
    };
    require_completed(&refresh(&mut session, call.clone())?, "the orphan's call")?;

    // The same orphan where the default base resolves (`main` exists): the
    // failure is not a base failure, and a plain retry would repeat it.
    let (beside, _beside_guard) = scratch("orphan-beside-main")?;
    init_crate(&beside)?;
    commit_fixture(&beside, "base")?;
    fixture_git_ok(&beside, &["checkout", "-q", "--orphan", "new"])?;
    let mut session = self::session(&beside)?;
    let mut recovery = String::new();
    for arguments in [
        json!({}),
        json!({"base": "main", "source": "committed"}),
        json!({"source": "worktree"}),
    ] {
        recovery = failure_text(&refresh(&mut session, arguments.clone())?, "recovery")?;
        if !recovery.contains("no commit yet") || !recovery.contains("check out a branch") {
            return Err(format!(
                "wrong recovery beside main for {arguments}: {recovery}"
            ));
        }
    }
    let printed = printed_arguments(&recovery);
    let [call] = printed.as_slice() else {
        return Err(format!("expected one call: {recovery}"));
    };
    require_completed(
        &refresh(&mut session, call.clone())?,
        "the call beside main",
    )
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

    // The status tool and resource say the same next step, without a path.
    let status_texts = |root: &Path| -> Result<[String; 2], String> {
        let mut session = session(root)?;
        let tool = session.call_tool("status", "ripr_workspace_status", json!({}), LIMIT)?;
        let resource = session.call(
            "status-resource",
            "resources/read",
            json!({ "uri": "ripr://workspace/status" }),
            LIMIT,
        )?;
        let text = |reply: &Value, pointer: &str| {
            reply
                .pointer(pointer)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("no recovery text: {reply}"))
        };
        Ok([
            text(&tool, "/result/content/1/text")?,
            text(&resource, "/result/contents/1/text")?,
        ])
    };
    for (root, step) in [
        (repo.join("src"), "already inside that repository"),
        (bare.clone(), "this is a bare repository"),
    ] {
        for text in status_texts(&root)? {
            if !text.contains(step) || text.contains(base.to_string_lossy().as_ref()) {
                return Err(format!("status next step for {}: {text}", root.display()));
            }
        }
    }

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

    // A directory inside the bare repository is that repository, so the
    // command names the Git directory, not the configured root.
    let (_, inside, _) = answer(&bare.join("refs"))?;
    if !inside.contains(&format!("git {git_dir} worktree add <path>")) {
        return Err(format!("must name the bare repository: {inside}"));
    }

    // An inherited `GIT_DIR` does not make a plain directory a bare repository.
    let stray = worktree_ripr()
        .args(["mcp", "--stdio", "--root"])
        .arg(&plain)
        .env("GIT_DIR", &bare)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| error.to_string())?;
    let stray = String::from_utf8_lossy(&stray.stderr);
    if !stray.contains("run `git init` there") {
        return Err(format!("GIT_DIR answered for a plain directory: {stray}"));
    }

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

/// What Git does not accept as an enclosing repository is not named as one:
/// an empty `.git`, a dangling gitfile, or a repository past the ceiling.
#[cfg(unix)]
#[test]
fn only_git_accepted_repositories_enclose_a_root() -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let (base, _guard) = scratch("enclosing")?;
    let empty = base.join("empty");
    std::fs::create_dir_all(empty.join(".git")).map_err(|error| error.to_string())?;
    let dangling = base.join("dangling");
    std::fs::create_dir_all(&dangling).map_err(|error| error.to_string())?;
    std::fs::write(dangling.join(".git"), "gitdir: /nonexistent/ripr-gitdir\n")
        .map_err(|error| error.to_string())?;
    let ceilinged = base.join("repo");
    init_crate(&ceilinged)?;
    // A name that is not UTF-8 cannot be printed, so no lossy path is.
    let unprintable = base.join(std::ffi::OsStr::from_bytes(b"r\xff"));
    let named = init_crate(&unprintable).is_ok();

    let answer = |root: PathBuf, ceiling: Option<&Path>| -> Result<(String, String), String> {
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let mut env = Vec::new();
        if let Some(ceiling) = ceiling {
            env.push((
                "GIT_CEILING_DIRECTORIES",
                ceiling.to_str().ok_or("path is not UTF-8")?,
            ));
        }
        let mut session = SequentialStdio::spawn_with_env(&root, &env)?;
        session.call("discover", "server/discover", json!({}), LIMIT)?;
        let failed = refresh(&mut session, json!({}))?;
        Ok((
            failure_text(&failed, "detail")?,
            failure_text(&failed, "recovery")?,
        ))
    };
    for (root, ceiling) in [
        (empty.join("sub"), None),
        (dangling.join("sub"), None),
        (ceilinged.join("plain"), Some(ceilinged.as_path())),
    ] {
        let (detail, recovery) = answer(root.clone(), ceiling)?;
        if !detail.contains("run `git init` there") || recovery.contains("that contains") {
            return Err(format!("{}: {detail} {recovery}", root.display()));
        }
    }
    // Some filesystems refuse a non-UTF-8 name; there is then nothing to ask.
    if named {
        // ripr reads only UTF-8 arguments, so the name arrives by a link.
        let link = base.join("link");
        std::os::unix::fs::symlink(&unprintable, &link).map_err(|error| error.to_string())?;
        let (_, recovery) = answer(link.join("plain"), None)?;
        if recovery.contains('\u{fffd}') || !recovery.contains("not valid UTF-8") {
            return Err(format!("a lossy path cannot work: {recovery}"));
        }
    }
    Ok(())
}
