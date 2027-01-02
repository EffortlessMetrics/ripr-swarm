#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::init_workflow::generated_github_actions_workflow;
use super::*;
use crate::cli::commands_options::InitCi;
use crate::config::generated_init_config;
use crate::domain::LanguageId;
use std::time::{SystemTime, UNIX_EPOCH};

/// #4378: on Windows `ripr init --dry-run --root <drive>:/Temp/demo`
/// printed `<drive>:/Temp/demo\ripr.toml`, two separator styles in one
/// path. The preview uses one convention per host and never rewrites a
/// Unix filename's backslash.
#[test]
fn dry_run_preview_uses_one_separator_convention_per_host() {
    // `check-local-context` forbids drive-letter path literals, so the
    // Windows shape is assembled from parts.
    let root = format!("{}/Temp/demo", "F:");
    let plan = vec![InitTarget {
        path: PathBuf::from(format!(r"{root}\ripr.toml")),
        action: InitAction::Create,
        body: "[analysis]\n".to_string(),
    }];
    let windows = render_init_dry_run(&plan, true);
    assert!(
        windows.contains(&format!("  create         {root}/ripr.toml\n"))
            && windows.contains(&format!("# {root}/ripr.toml\n")),
        "{windows}"
    );
    assert!(!windows.contains('\\'), "{windows}");
    let unix = render_init_dry_run(&plan, false);
    assert!(unix.contains(&format!(r"# {root}\ripr.toml")), "{unix}");
    assert!(
        unix.ends_with("\nRerun without --dry-run to apply.\n"),
        "{unix}"
    );
}

/// #4391: the steps use bash-only syntax, so the job pins `shell: bash`
/// instead of inheriting a runner default (PowerShell on Windows).
#[test]
fn generated_workflow_pins_bash_for_every_run_step() {
    let workflow = generated_github_actions_workflow();
    let defaults_at = workflow
        .find("\ndefaults:\n  run:\n    shell: bash\n")
        .unwrap_or(usize::MAX);
    let jobs_at = workflow.find("\njobs:\n").unwrap_or(usize::MAX);
    assert!(
        defaults_at < jobs_at && jobs_at != usize::MAX,
        "the workflow must pin bash for every job:\n{workflow}"
    );
    assert!(
        workflow.contains("IFS=$'\\t'"),
        "bash-only syntax (ANSI-C quoting) the pin protects"
    );
}

/// Every render-time placeholder is substituted; the shared proof-path
/// labels (#3906) now render in `ripr reports ci-summary`, not the
/// workflow text.
#[test]
fn generated_workflow_substitutes_every_placeholder() {
    let workflow = generated_github_actions_workflow();
    assert!(!workflow.contains("@RIPR_"), "unsubstituted placeholder");
}

/// #4726: the gate reads PR labels from `$GITHUB_EVENT_PATH`, so a run
/// only sees a waiver label that exists when its event fires. Without
/// `labeled`/`unlabeled` triggers, adding `ripr-waive` never re-evaluates
/// an `acknowledgeable` gate and removing it leaves a stale green.
#[test]
fn generated_workflow_reruns_when_pull_request_labels_change() -> Result<(), String> {
    let workflow = generated_github_actions_workflow();
    assert!(
        include_str!("ci_packet.rs").contains("event.pointer(\"/pull_request/labels\")"),
        "labels are no longer read from the event payload; revisit #4726"
    );
    let on_block: Vec<&str> = workflow
        .lines()
        .skip_while(|line| *line != "on:")
        .skip(1)
        .take_while(|line| line.starts_with(' ') || line.is_empty())
        .collect();
    let pull_request = on_block
        .iter()
        .position(|line| *line == "  pull_request:")
        .ok_or_else(|| format!("no pull_request trigger in {on_block:?}"))?;
    let types = on_block
        .iter()
        .skip(pull_request + 1)
        .take_while(|line| line.starts_with("    "))
        .find_map(|line| line.trim().strip_prefix("types:"))
        .ok_or_else(|| format!("pull_request trigger has no types: {on_block:?}"))?;
    let types: Vec<&str> = types
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(str::trim)
        .collect();
    assert_eq!(
        types,
        ["opened", "synchronize", "reopened", "labeled", "unlabeled"]
    );
    Ok(())
}

/// W5: an unpinned install takes whatever release is latest, so CI
/// could run an older ripr that lacks the commands this workflow calls,
/// or change behavior silently on a later release. The action tag and
/// its `version` input pin one exact version (#5409). #5208: released
/// generators pin themselves; unreleased generators pin the latest
/// release (their own version would neither download nor install),
/// with a stderr warning at the `init` call site.
#[test]
fn generated_workflow_pins_a_resolvable_ripr_version() {
    let workflow = generated_github_actions_workflow();
    let version = workflow_install_version(env!("CARGO_PKG_VERSION"));
    let pinned = format!(
        "        uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v{version}\n        with:\n          version: {version}\n"
    );
    assert!(workflow.contains(&pinned), "missing {pinned}");
    assert!(
        !workflow.contains("cargo install"),
        "a second install route"
    );
}

/// #5409: the workflow installs through the release's `ripr-check`
/// action, whose `Install ripr` step downloads the release archive for
/// the runner and refuses a mismatched checksum instead of falling back
/// to a compile; only a runner with no archive, or a failed download,
/// takes `cargo install`. The generated step carries none of that shell.
#[test]
fn generated_workflow_installs_the_checksummed_release_binary() {
    let workflow = generated_github_actions_workflow();
    let step = workflow
        .split("\n\n")
        .find(|block| block.contains("      - name: Install ripr\n"))
        .unwrap_or_default();
    assert!(step.contains("        id: install\n"), "{step}");
    assert!(step.contains("          install-only: true"), "{step}");
    assert!(
        !step.contains("run:"),
        "the generated install step runs no shell: {step}"
    );
    let action = include_str!("../../../../../.github/actions/ripr-check/action.yml");
    let install = action
        .split_once("    - name: Install ripr\n")
        .and_then(|(_, rest)| rest.split("    - name: Run ripr check").next())
        .unwrap_or_default();
    for needle in [
        "Linux-X64) target=x86_64-unknown-linux-gnu ;;",
        "macOS-ARM64) target=aarch64-apple-darwin ;;",
        "Windows-X64) target=x86_64-pc-windows-msvc ;;",
        r#"asset="ripr-server-v$version-$target.$ext""#,
        r#"url="https://github.com/EffortlessMetrics/ripr/releases/download/v$version/$asset""#,
        r#"curl -fsSL --retry 3 -O "$url.sha256" ||"#,
        r#"if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then"#,
        r#"echo "$RUNNER_TEMP/ripr-bin" >> "$GITHUB_PATH""#,
    ] {
        assert!(
            install.contains(needle),
            "action install step missing {needle}"
        );
    }
    // The mismatch branch exits before the `else` that compiles.
    let mismatch = install.find("does not match its published SHA-256");
    let exit = mismatch.and_then(|at| install[at..].find("exit 1").map(|rel| at + rel));
    let extract = install.find("tar -xzf");
    let fallback = install.find("cargo install ripr");
    assert!(
        mismatch < exit && exit < extract && extract < fallback && mismatch.is_some(),
        "a checksum mismatch must fail before extraction and the cargo fallback"
    );
}

/// The `cli_smoke` tests drive `ripr init` as a subprocess, so they prove
/// end-to-end behavior but leave the planning logic uninstrumented. These
/// in-process tests exercise `init_plan` and its precondition helpers
/// directly, which is also where the interesting branches live.
fn temp_root(name: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = crate::testing::fixture_temp_dir()
        .join(format!("ripr-init-{name}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|err| format!("create temp root failed: {err}"))?;
    Ok(root)
}

fn write_package_manifest(path: &Path, name: &str) -> Result<(), String> {
    write(
        path,
        &format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\n"),
    )
}

fn git_init_fixture(root: &Path) -> Result<(), String> {
    crate::git::run_git(root, &["init", "-q"]).map_err(|err| format!("git init failed: {err}"))?;
    Ok(())
}

fn workspace_with_member(label: &str) -> Result<(PathBuf, PathBuf), String> {
    let workspace = temp_root(label)?;
    git_init_fixture(&workspace)?;
    write(
        &workspace.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/alpha\"]\n",
    )?;
    let member = workspace.join("crates/alpha");
    std::fs::create_dir_all(&member).map_err(|err| format!("mkdir member: {err}"))?;
    write_package_manifest(&member.join("Cargo.toml"), "alpha")?;
    Ok((workspace, member))
}

/// #7465: `init` from a workspace member writes `./ripr.toml`, but
/// implicit `check` rebinds to the workspace and never loads that file.
#[test]
fn check_ignores_init_config_warning_names_a_workspace_member() -> Result<(), String> {
    let (workspace, member) = workspace_with_member("ws-member")?;
    let warning = check_ignores_init_config_warning(&member).ok_or_else(|| {
        "init from a workspace member must warn that check will ignore ./ripr.toml".to_string()
    })?;
    let shown_workspace = output::path::human_path(&workspace);
    let shown_config = output::path::human_path(&member.join(CONFIG_FILE_NAME));
    let quoted_workspace = crate::agent::loop_commands::shell_arg(&shown_workspace);
    let quoted_member = crate::agent::loop_commands::shell_arg(&output::path::human_path(&member));
    assert!(
        warning.contains("resolves to the workspace root"),
        "{warning}"
    );
    assert!(warning.contains(&shown_workspace), "{warning}");
    assert!(warning.contains("will ignore"), "{warning}");
    assert!(warning.contains(&shown_config), "{warning}");
    assert!(
        warning.contains(&format!("ripr init --root {quoted_workspace}`")),
        "{warning}"
    );
    assert!(
        warning.contains(&format!("ripr check --root {quoted_member}")),
        "{warning}"
    );
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// Copy-paste recovery must keep a space in `--root` as one argument
/// (#5188 convention via `shell_arg`).
#[test]
fn check_ignores_init_config_warning_quotes_spaced_recovery_roots() -> Result<(), String> {
    let (workspace, member) = workspace_with_member("spaced ws")?;
    assert!(
        workspace
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.contains(' ')),
        "fixture name must contain a space: {}",
        workspace.display()
    );
    let warning = check_ignores_init_config_warning(&member).ok_or_else(|| {
        "a spaced workspace member must still warn that check will ignore ./ripr.toml".to_string()
    })?;
    let quoted_workspace =
        crate::agent::loop_commands::shell_arg(&output::path::human_path(&workspace));
    let quoted_member = crate::agent::loop_commands::shell_arg(&output::path::human_path(&member));
    // Host-aware quote character (#7729): POSIX single quotes off
    // Windows, the Windows console double-quote form on it. The
    // assertion's point is that the spaced path is quoted at all.
    let quote = if cfg!(windows) { '"' } else { '\'' };
    assert!(quoted_workspace.starts_with(quote), "{quoted_workspace}");
    assert!(quoted_member.starts_with(quote), "{quoted_member}");
    assert!(
        warning.contains(&format!("ripr init --root {quoted_workspace}`")),
        "{warning}"
    );
    assert!(
        warning.contains(&format!("ripr check --root {quoted_member}")),
        "{warning}"
    );
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// When the workspace already has `ripr.toml`, a bare `ripr init --root`
/// fails without `--force`. Name the loaded file instead of advertising
/// a command that cannot run.
#[test]
fn check_ignores_init_config_warning_names_an_existing_workspace_config() -> Result<(), String> {
    let (workspace, member) = workspace_with_member("ws-existing-config")?;
    write(&workspace.join(CONFIG_FILE_NAME), "[analysis]\n")?;
    let warning = check_ignores_init_config_warning(&member).ok_or_else(|| {
        "a member init must still warn when the workspace already has ripr.toml".to_string()
    })?;
    let shown_workspace_config = output::path::human_path(&workspace.join(CONFIG_FILE_NAME));
    let quoted_workspace =
        crate::agent::loop_commands::shell_arg(&output::path::human_path(&workspace));
    assert!(warning.contains("will ignore"), "{warning}");
    assert!(warning.contains(&shown_workspace_config), "{warning}");
    assert!(warning.contains("review or edit that file"), "{warning}");
    assert!(
        warning.contains(&format!("ripr init --root {quoted_workspace} --force")),
        "{warning}"
    );
    assert!(warning.contains("resets customizations"), "{warning}");
    assert!(
        !warning.contains(&format!("Re-run `ripr init --root {quoted_workspace}`")),
        "a doomed no-force init must not be the recovery: {warning}"
    );
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// Init at the workspace root writes the file implicit `check` loads.
#[test]
fn check_ignores_init_config_warning_stays_quiet_at_the_workspace_root() -> Result<(), String> {
    let (workspace, _member) = workspace_with_member("ws-root")?;
    assert_eq!(check_ignores_init_config_warning(&workspace), None);
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// A standalone crate is both the init root and the implicit check root.
/// Git-init the fixture so the walk cannot adopt an enclosing workspace
/// (this checkout's `[workspace]` sits above `temp_dir()`).
#[test]
fn check_ignores_init_config_warning_stays_quiet_for_a_standalone_crate() -> Result<(), String> {
    let root = temp_root("solo-crate")?;
    git_init_fixture(&root)?;
    write_package_manifest(&root.join("Cargo.toml"), "solo")?;
    assert_eq!(check_ignores_init_config_warning(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

#[test]
fn unanalyzed_root_warning_names_go_only_repositories() -> Result<(), String> {
    let root = temp_root("go-only")?;
    std::fs::write(root.join("main.go"), "package main\n")
        .map_err(|err| format!("write main.go: {err}"))?;
    let warning = unanalyzed_root_warning(&root).unwrap_or_default();
    assert!(warning.contains("Go (1 file(s))"), "{warning}");
    assert!(
        warning.contains("report their changes as not analyzed"),
        "{warning}"
    );
    // Negative control: Rust source beside the Go file is analyzable.
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("mkdir: {err}"))?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\n")
        .map_err(|err| format!("write lib.rs: {err}"))?;
    assert_eq!(unanalyzed_root_warning(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// A root with nothing ripr can read (a brand-new repository holding only
/// a README) is told so; a bare Cargo.toml, Rust source or Python source
/// each keep init quiet, and a Go-only root keeps its own wording.
#[test]
fn unanalyzed_root_warning_names_a_root_with_no_source() -> Result<(), String> {
    // Exercise a root whose rendered path contains a language name.
    let root = temp_root("Rust-no-source")?;
    std::fs::write(root.join("README.md"), "demo\n")
        .map_err(|err| format!("write README: {err}"))?;
    let warning = unanalyzed_root_warning(&root).unwrap_or_default();
    let root_prefix = format!(
        "ripr: warning: the root `{}` ",
        output::path::human_path(&root)
    );
    let message = warning
        .strip_prefix(&root_prefix)
        .ok_or_else(|| format!("warning does not name the fixture root: {warning}"))?;
    assert!(
        message.contains("has no Cargo.toml and no source file ripr reads yet"),
        "{warning}"
    );
    assert!(message.contains("with `--root <dir>`"), "{warning}");
    // No pasteable `ripr init --force`: without the selected root it
    // would overwrite the configuration of whatever directory it runs in.
    assert!(!message.contains("ripr init --force"), "{warning}");
    // A marker-only root gets its language enabled, so the warning makes
    // no claim about which languages the configuration enables.
    assert!(!message.contains("Rust"), "{warning}");

    std::fs::write(root.join("main.go"), "package main\n")
        .map_err(|err| format!("write main.go: {err}"))?;
    let go = unanalyzed_root_warning(&root).unwrap_or_default();
    assert!(go.contains("Go (1 file(s))"), "{go}");
    assert!(!go.contains("no source file ripr reads yet"), "{go}");
    std::fs::remove_file(root.join("main.go")).map_err(|err| format!("rm: {err}"))?;

    std::fs::write(root.join("app.py"), "def f():\n    return 1\n")
        .map_err(|err| format!("write app.py: {err}"))?;
    assert_eq!(unanalyzed_root_warning(&root), None);
    std::fs::remove_file(root.join("app.py")).map_err(|err| format!("rm: {err}"))?;

    write_package_manifest(&root.join("Cargo.toml"), "bare")?;
    assert_eq!(unanalyzed_root_warning(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// `ripr init` into a project with Python or TypeScript markers used to
/// pin `enabled = ["rust"]` and turn off the preview analysis that
/// no-config detection would have run (#9604, then a warning instead of a
/// fix). The generated file now enables the detected languages itself.
#[cfg(feature = "lang-python")]
#[test]
fn generated_config_enables_a_detected_python_project() -> Result<(), String> {
    let root = temp_root("python-markers")?;
    write(&root.join("pyproject.toml"), "[project]\nname = \"demo\"\n")?;
    let body = generated_init_config_for_root(&root);
    assert!(body.contains("\nenabled = [\"python\"]\n"), "{body}");
    assert!(!body.contains("enabled = [\"rust\"]\n"), "{body}");
    let parsed = crate::config::parse_config_diagnostic(&body)
        .map_err(|err| format!("generated config must parse: {err:?}"))?;
    assert_eq!(parsed.languages().enabled(), [LanguageId::Python]);
    let plan = vec![InitTarget {
        path: root.join(CONFIG_FILE_NAME),
        action: InitAction::Create,
        body,
    }];
    assert_eq!(detected_preview_language_warning(&root, &plan), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// No packaging markers or conventional source directories may mask the
/// flat-layout signal. Parse the generated file rather than its spelling.
#[test]
fn generated_config_handles_flat_python_layout() -> Result<(), String> {
    for mixed in [false, true] {
        let root = temp_root(if mixed {
            "flat-python-rust"
        } else {
            "flat-python"
        })?;
        write(&root.join("shop.py"), "def price():\n    return 1\n")?;
        write(
            &root.join("test_shop.py"),
            "from shop import price\ndef test_price():\n    assert price() == 1\n",
        )?;
        if mixed {
            write(
                &root.join("Cargo.toml"),
                "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n",
            )?;
        }
        assert!(!root.join("src").exists());
        assert!(!root.join("tests").exists());
        assert!(!root.join("pyproject.toml").exists());
        assert!(
            crate::config::language_detection::detect_languages(&root)
                .contains(&LanguageId::Python)
        );
        let body = generated_init_config_for_root(&root);
        let parsed = crate::config::parse_config_diagnostic(&body)
            .map_err(|err| format!("generated config must parse: {err:?}"))?;
        let expected = if cfg!(feature = "lang-python") && mixed {
            vec![LanguageId::Rust, LanguageId::Python]
        } else if cfg!(feature = "lang-python") {
            vec![LanguageId::Python]
        } else {
            vec![LanguageId::Rust]
        };
        assert_eq!(parsed.languages().enabled(), expected);
        let plan = vec![InitTarget {
            path: root.join(CONFIG_FILE_NAME),
            action: InitAction::Create,
            body,
        }];
        let warning = detected_preview_language_warning(&root, &plan);
        if cfg!(feature = "lang-python") {
            assert_eq!(warning, None);
        } else {
            assert!(warning.is_some_and(|text| text.contains("`lang-python` Cargo feature")));
        }
        std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    }
    Ok(())
}

/// TypeScript markers select the adapter only in `lang-typescript`
/// builds; the inert probe elsewhere leaves the pin alone.
#[cfg(feature = "lang-typescript")]
#[test]
fn generated_config_enables_a_detected_typescript_project() -> Result<(), String> {
    let root = temp_root("typescript-markers")?;
    write(&root.join("tsconfig.json"), "{}\n")?;
    let body = generated_init_config_for_root(&root);
    assert!(body.contains("\nenabled = [\"typescript\"]\n"), "{body}");
    let parsed = crate::config::parse_config_diagnostic(&body)
        .map_err(|err| format!("generated config must parse: {err:?}"))?;
    assert_eq!(parsed.languages().enabled(), [LanguageId::TypeScript]);
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// #13788: TypeScript source directly under a child directory such as
/// `web/` is what `ripr doctor` detects, so the explicit config `init`
/// writes enables it, in a Python-led repo and beside a Rust crate alike.
#[cfg(feature = "lang-typescript")]
#[test]
fn generated_config_enables_typescript_source_under_a_child_directory() -> Result<(), String> {
    for (label, rust) in [("ts-under-web-pyts", false), ("ts-under-web-mixed", true)] {
        let root = temp_root(label)?;
        write_nested(&root.join("pyproject.toml"), "[project]\nname = \"shop\"\n")?;
        write_nested(&root.join("package.json"), "{}\n")?;
        write_nested(&root.join("web/pricing.ts"), "export const p = 1;\n")?;
        write_nested(
            &root.join("web/pricing.test.ts"),
            "test(\"p\", () => {});\n",
        )?;
        if rust {
            write_nested(&root.join("Cargo.toml"), "[package]\nname = \"m\"\n")?;
        }
        // Premise: marker-based no-config detection misses this layout.
        assert!(!crate::config::detect_typescript_project(&root), "{label}");
        let body = generated_init_config_for_root(&root);
        let parsed = crate::config::parse_config_diagnostic(&body)
            .map_err(|err| format!("generated config must parse: {err:?}"))?;
        assert!(
            parsed
                .languages()
                .enabled()
                .contains(&LanguageId::TypeScript),
            "{label}: {body}"
        );
        // `init --agents` reads the same written list, so the agent file
        // promises TypeScript instead of naming it as not analyzed.
        let agents =
            super::init_agents::AgentLanguages::detect(&root, parsed.languages().enabled());
        assert!(
            agents.typescript && !agents.typescript_not_enabled,
            "{label}: {agents:?}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    }
    Ok(())
}

/// The child-directory rule needs real, analyzable TypeScript source one
/// level down. A manifest alone, declarations, excluded, hidden or docs
/// trees, deeper nesting beside a crate, and a Rust crate's `test/` fixtures
/// leave the pin alone. (A Rust-free root with deeper source is enabled by the
/// source census, #20301.)
#[cfg(feature = "lang-typescript")]
#[test]
fn generated_config_keeps_typescript_off_without_child_directory_source() -> Result<(), String> {
    let cases: [(&str, &[&str]); 7] = [
        ("ts-manifest-only", &["package.json"]),
        ("ts-declarations-only", &["package.json", "web/types.d.ts"]),
        ("ts-node-modules", &["package.json", "node_modules/x.ts"]),
        ("ts-hidden", &["package.json", ".storybook/x.ts"]),
        ("ts-docs-site", &["package.json", "docs/site.ts"]),
        ("ts-two-deep", &["Cargo.toml", "web/app/x.ts"]),
        ("ts-rust-fixture", &["Cargo.toml", "test/fixture.ts"]),
    ];
    for (label, files) in cases {
        let root = temp_root(label)?;
        for file in files {
            write_nested(&root.join(file), "{}\n")?;
        }
        let body = generated_init_config_for_root(&root);
        assert!(body.contains("\nenabled = [\"rust\"]\n"), "{label}: {body}");
        std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    }
    // `Test/` beside a Cargo.toml follows the host path case rule: it is
    // the Rust fixture directory on a case-insensitive host only.
    let root = temp_root("ts-rust-fixture-cap")?;
    write_nested(&root.join("Cargo.toml"), "{}\n")?;
    write_nested(&root.join("Test/fixture.ts"), "{}\n")?;
    let body = generated_init_config_for_root(&root);
    let pinned = body.contains("\nenabled = [\"rust\"]\n");
    assert_eq!(
        pinned,
        crate::output::path::host_paths_case_insensitive(),
        "Test/ beside Cargo.toml: {body}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// #17738: `lib/` and `__tests__/` joined the package-led source
/// directories, but beside a `Cargo.toml` the child-directory rule still
/// skips only Rust's `test`/`tests`, so TypeScript source in `lib/` or
/// `__tests__/` there keeps enabling TypeScript in the written config.
#[cfg(feature = "lang-typescript")]
#[test]
fn generated_config_reads_lib_and_dunder_tests_beside_a_rust_crate() -> Result<(), String> {
    for dir in ["lib", "__tests__"] {
        let root = temp_root(&format!("ts-{dir}-beside-cargo"))?;
        write_nested(&root.join("Cargo.toml"), "[package]\nname = \"m\"\n")?;
        write_nested(&root.join(dir).join("pricing.ts"), "export const p = 1;\n")?;
        // Premise: no-config marker detection does not read this layout.
        assert!(!crate::config::detect_typescript_project(&root), "{dir}");
        let body = generated_init_config_for_root(&root);
        let parsed = crate::config::parse_config_diagnostic(&body)
            .map_err(|err| format!("generated config must parse: {err:?}"))?;
        assert!(
            parsed
                .languages()
                .enabled()
                .contains(&LanguageId::TypeScript),
            "{dir}/ beside Cargo.toml: {body}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    }
    Ok(())
}

#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
#[test]
fn generated_config_enables_both_detected_languages() -> Result<(), String> {
    let root = temp_root("both-markers")?;
    write(&root.join("pyproject.toml"), "[project]\nname = \"demo\"\n")?;
    write(&root.join("tsconfig.json"), "{}\n")?;
    let body = generated_init_config_for_root(&root);
    assert!(
        body.contains("\nenabled = [\"python\", \"typescript\"]\n"),
        "{body}"
    );
    write(&root.join("Cargo.toml"), "[package]\nname = \"demo\"\n")?;
    let body = generated_init_config_for_root(&root);
    assert!(
        body.contains("\nenabled = [\"rust\", \"python\", \"typescript\"]\n"),
        "{body}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// #21031: `ripr doctor` detects nested Rust crates and nested Python packages
/// below a root that neither claims, so `init` enables both. A Cargo or
/// TypeScript root keeps its own list.
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
#[test]
fn generated_config_enables_python_beside_nested_rust_crates() -> Result<(), String> {
    for (files, expected) in [
        (&["rust/Cargo.toml"][..], "[\"rust\", \"python\"]"),
        (&["crates/core/Cargo.toml"], "[\"rust\", \"python\"]"),
        // #22083: a crate three folders down is read with no config file, and
        // so are the packages; the list keeps both.
        (
            &["services/x/core/Cargo.toml", "services/x/core/src/lib.rs"],
            "[\"rust\", \"python\"]",
        ),
        // The Rust is below a web root here.
        (
            &["tsconfig.json", "services/x/core/src/lib.rs"],
            "[\"rust\", \"python\", \"typescript\"]",
        ),
        // #22769: below a Rust or web root too, as with no config file.
        (&["Cargo.toml"], "[\"rust\", \"python\"]"),
        (
            &["crates/core/Cargo.toml", "tsconfig.json"],
            "[\"rust\", \"python\", \"typescript\"]",
        ),
    ] {
        let root = temp_root("nested-python-packages")?;
        write_nested(
            &root.join("packages/billing/pyproject.toml"),
            "[project]\nname = \"d\"\n",
        )?;
        for file in files {
            write_nested(&root.join(file), "{}\n")?;
        }
        // Premise: the root itself is not a Python project.
        assert!(!crate::config::detect_python_project(&root));
        let body = generated_init_config_for_root(&root);
        assert!(
            body.contains(&format!("\nenabled = {expected}\n")),
            "{files:?}: {body}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    }
    Ok(())
}

/// #17751: `rust` stays first only when Rust is detected; a Rust-free
/// repository lists just what was detected, and an empty one keeps `["rust"]`.
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
#[test]
fn generated_config_lists_rust_only_when_rust_is_detected() -> Result<(), String> {
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let cases: [Case<'_>; 5] = [
        (
            "ts-only",
            &[("tsconfig.json", "{}\n"), ("package.json", "{}\n")],
            "[\"typescript\"]",
        ),
        (
            "py-only",
            &[("pyproject.toml", "[project]\nname = \"d\"\n")],
            "[\"python\"]",
        ),
        (
            "rust-py",
            &[
                ("Cargo.toml", "[package]\nname = \"d\"\n"),
                ("pyproject.toml", "[project]\nname = \"d\"\n"),
            ],
            "[\"rust\", \"python\"]",
        ),
        (
            "nested-rust-ts",
            &[
                ("backend/Cargo.toml", "[package]\nname = \"d\"\n"),
                ("tsconfig.json", "{}\n"),
            ],
            "[\"rust\", \"typescript\"]",
        ),
        ("empty", &[], "[\"rust\"]"),
    ];
    for (label, files, expected) in cases {
        let root = temp_root(label)?;
        for (name, text) in files {
            write_nested(&root.join(name), text)?;
        }
        let body = generated_init_config_for_root(&root);
        assert!(
            body.contains(&format!("\nenabled = {expected}\n")),
            "{label}: {body}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    }
    Ok(())
}

/// No markers: the generated file is the built-in template and its
/// language list is still exactly `["rust"]` (a literal, so a drifting
/// template cannot make the comparison vacuous).
#[test]
fn generated_config_is_unchanged_without_markers() -> Result<(), String> {
    let root = temp_root("no-markers")?;
    let body = generated_init_config_for_root(&root);
    assert_eq!(
        body.matches("\nenabled = [\"rust\"]\n").count(),
        1,
        "the language-list replacement anchors on exactly one line: {body}"
    );
    let parsed = crate::config::parse_config_diagnostic(&body)
        .map_err(|err| format!("generated config must parse: {err:?}"))?;
    assert_eq!(parsed.languages().enabled(), [LanguageId::Rust]);
    assert_eq!(
        generated_init_config_for_root(&root),
        generated_init_config()
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// #17342: the user-facing template carries no internal spec or campaign ids.
#[test]
fn generated_config_carries_no_internal_ids() {
    let body = generated_init_config();
    for banned in ["RIPR-SPEC-", "Campaign", "#1379"] {
        assert!(
            !body.contains(banned),
            "template mentions {banned:?}:\n{body}"
        );
    }
    // The supported-language hint and the TypeScript block remain.
    assert!(body.contains("# Valid values: rust, typescript, javascript"));
    assert!(body.contains("# [typescript]\n"));
}

/// #17342: `--agents` alone adds agent instructions without creating a
/// missing ripr.toml (which would pin every built-in default). `--mcp` or
/// `--ci` beside it keep their documented config creation, and an existing
/// config is still reported as left unchanged, with or without `--force`.
#[test]
fn agents_only_plan_does_not_create_a_missing_config() -> Result<(), String> {
    let root = temp_root("agents-only-no-config")?;
    let agents = || InitOptions {
        agents: vec![crate::cli::commands_options::InitAgent::Claude],
        ..options(&root)
    };
    let plan = init_plan(&agents())?;
    assert!(
        plan.iter()
            .all(|target| !target.path.ends_with(CONFIG_FILE_NAME)),
        "agents-only plan must not create ripr.toml"
    );
    assert_eq!(plan.len(), 1);
    assert!(plan[0].path.ends_with("CLAUDE.md"));
    assert_eq!(plan[0].action, InitAction::Create);

    let with_mcp = init_plan(&InitOptions {
        mcp: true,
        ..agents()
    })?;
    assert_eq!(with_mcp[0].path, root.join(CONFIG_FILE_NAME));
    assert_eq!(with_mcp[0].action, InitAction::Create);

    write(
        &root.join(CONFIG_FILE_NAME),
        "[languages]\nenabled = [\"rust\"]\n",
    )?;
    for force in [false, true] {
        let kept = init_plan(&InitOptions { force, ..agents() })?;
        assert_eq!(kept[0].path, root.join(CONFIG_FILE_NAME));
        assert_eq!(kept[0].action, InitAction::LeaveUnchanged, "force={force}");
    }
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// Python and TypeScript markers in a build with only `lang-typescript`:
/// the warning must describe the list actually generated.
#[cfg(all(not(feature = "lang-python"), feature = "lang-typescript"))]
#[test]
fn warning_describes_the_generated_list_when_only_typescript_is_available() -> Result<(), String> {
    let root = temp_root("python-ts-no-python")?;
    write(&root.join("pyproject.toml"), "[project]\nname = \"demo\"\n")?;
    write(&root.join("tsconfig.json"), "{}\n")?;
    assert!(generated_init_config_for_root(&root).contains("\nenabled = [\"typescript\"]\n"));
    let plan = vec![InitTarget {
        path: root.join(CONFIG_FILE_NAME),
        action: InitAction::Create,
        body: String::new(),
    }];
    let warning = detected_preview_language_warning(&root, &plan)
        .ok_or_else(|| "must warn about missing Python".to_string())?;
    assert!(
        warning.contains("`languages.enabled = [\"typescript\"]`"),
        "{warning}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// Python markers in a build without `lang-python` keep the Rust-only pin
/// on purpose; the warning names the missing feature, and only when the
/// generated config is actually written.
#[cfg(not(feature = "lang-python"))]
#[test]
fn detected_preview_language_warning_names_a_missing_python_feature() -> Result<(), String> {
    let root = temp_root("python-no-feature")?;
    write(&root.join("pyproject.toml"), "[project]\nname = \"demo\"\n")?;
    let kept = vec![InitTarget {
        path: root.join(CONFIG_FILE_NAME),
        action: InitAction::LeaveUnchanged,
        body: "[analysis]\n".to_string(),
    }];
    assert_eq!(detected_preview_language_warning(&root, &kept), None);
    let created = vec![InitTarget {
        path: root.join(CONFIG_FILE_NAME),
        action: InitAction::Create,
        body: String::new(),
    }];
    let warning = detected_preview_language_warning(&root, &created)
        .ok_or_else(|| "a Python-marked root without the feature must warn".to_string())?;
    assert!(warning.contains("looks like a Python project"), "{warning}");
    assert!(warning.contains("`lang-python` Cargo feature"), "{warning}");
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}
/// be pinned at unit level: the unit-test temp root sits inside the
/// checkout's work tree under test, so only the smoke test's
/// outside-the-checkout fixture with its git-pinned precondition can
/// carry it.)
#[test]
fn non_git_root_warning_stays_quiet_inside_a_work_tree() -> Result<(), String> {
    let root = temp_root("git-quiet")?;
    // The shared git runner, not a raw `Command`: the process policy
    // counts spawns per file, test code included.
    crate::git::run_git(&root, &["init", "-q"]).map_err(|err| format!("git init failed: {err}"))?;
    assert_eq!(non_git_root_warning(&root), None);
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}

/// A brand-new `git init` repository has no commit, so `ripr check` exits
/// 2 there; the closing line must name the commit-first step instead of
/// sending the user straight into that failure. The other two states
/// keep their wording.
#[test]
fn first_commit_check_keeps_the_bound_root_and_names_worktree() {
    // #16959: the PowerShell variant init prints for an unborn HEAD comes
    // from this command, so it must be the first-commit `--worktree` form, not a
    // bare `ripr check` that refuses there.
    assert_eq!(
        init_first_commit_check("ripr check --root '/my repo'"),
        "ripr check --root '/my repo' --base HEAD --worktree"
    );
    assert_eq!(
        init_first_commit_check("ripr check"),
        "ripr check --root . --base HEAD --worktree"
    );
}

#[test]
fn next_step_line_names_commit_first_only_for_a_repository_without_commits() {
    let ready = init_next_step_line(InitNextStep::Ready, "ripr doctor", "ripr check");
    assert!(
        ready.contains("then `ripr check` to analyze your branch"),
        "{ready}"
    );
    assert!(!ready.contains("no commits yet"), "{ready}");

    let unborn = init_next_step_line(
        InitNextStep::NoCommits,
        "ripr doctor --root /r",
        "ripr check --root /r",
    );
    assert!(unborn.contains("run `ripr doctor --root /r`"), "{unborn}");
    assert!(unborn.contains("no commits yet"), "{unborn}");
    // #16959: the same shared route doctor/check/pilot print, bound to the root.
    assert!(
        unborn.contains(
            "analyze the files you have `git add`-ed, as they are now in the working tree, with `ripr check --root /r --base HEAD --worktree`, or commit once first"
        ),
        "{unborn}"
    );
    assert!(!unborn.contains("git init"), "{unborn}");

    let no_git = init_next_step_line(InitNextStep::NoGit, "ripr doctor", "ripr check");
    assert!(no_git.contains("run `git init`"), "{no_git}");
    assert!(!no_git.contains("no commits yet"), "{no_git}");
    // A configured root binds `git init` to it, not the caller's directory.
    let bound = init_next_step_line(
        InitNextStep::NoGit,
        "ripr doctor --root 'my repo'",
        "ripr check --root 'my repo'",
    );
    assert!(bound.contains("run `git -C 'my repo' init`"), "{bound}");

    // #15297: with Git missing, `git init` cannot run either; the
    // advice is to install Git, and a saved patch still works.
    let missing = init_next_step_line(
        InitNextStep::GitMissing,
        "ripr doctor --root repo",
        "ripr check --root repo",
    );
    assert!(missing.contains("install Git"), "{missing}");
    // The saved-patch route is bound to the configured root.
    assert!(
        missing.contains("`ripr check --root repo --diff PATH`"),
        "{missing}"
    );
    assert!(!missing.contains("run `git init` or"), "{missing}");
    assert!(missing.contains("`git -C repo init`"), "{missing}");
}

#[test]
fn bare_root_refusal_names_a_work_tree_not_git_init() {
    // A root Git cannot read (it does not exist) names both routes and
    // claims neither state; the bound and empty-aware wording is pinned in
    // `output::doctor` and in `tests/non_git_root_routes.rs`.
    let refusal = bare_root_refusal(Path::new("repo.git"));
    assert!(refusal.contains("bare Git repository"), "{refusal}");
    assert!(refusal.contains("--git-dir="), "{refusal}");
    assert!(refusal.contains("worktree add"), "{refusal}");
    assert!(refusal.contains("git clone"), "{refusal}");
    // It offers a clone if the repository is empty; it does not say so.
    assert!(
        !refusal.contains("This bare repository has no commits yet"),
        "{refusal}"
    );
    assert!(refusal.contains("nothing was written"), "{refusal}");
    assert!(!refusal.contains("run `git init`"), "{refusal}");
}

/// A repository whose default branch is not `main`/`master` (and has no
/// `origin/HEAD`) makes `ripr check` exit 2, so the closing line must not
/// promise a default-branch comparison; it names the durable fix and the
/// per-run `--base`.
#[test]
fn next_step_line_does_not_promise_a_default_branch_check_that_will_refuse() {
    let line = init_next_step_line(InitNextStep::NoDefaultBase, "ripr doctor", "ripr check");
    assert!(!line.contains("against its default branch"), "{line}");
    assert!(line.contains("git remote set-head origin --auto"), "{line}");
    assert!(line.contains("`ripr check --base <ref>`"), "{line}");
}

#[test]
fn non_git_root_warning_names_only_the_established_outside() {
    use output::doctor::WorkTreeProbe;
    let root = Path::new("some-dir");

    let outside =
        non_git_root_warning_for_probe(root, Some(WorkTreeProbe::Outside)).unwrap_or_default();
    assert!(
        outside.contains("is not inside a Git work tree"),
        "{outside}"
    );

    // A refused repository keeps its repair; it is never told it lies
    // outside a repository.
    let refused = non_git_root_warning_for_probe(
        root,
        Some(WorkTreeProbe::Refused(
            "run `git config --global --add safe.directory /srv/repo`".to_string(),
        )),
    )
    .unwrap_or_default();
    assert!(refused.contains("could not confirm"), "{refused}");
    assert!(refused.contains("safe.directory"), "{refused}");
    assert!(
        !refused.contains("is not inside a Git work tree"),
        "{refused}"
    );

    // A probe that never answered says so instead of claiming a state.
    let silent = non_git_root_warning_for_probe(root, None).unwrap_or_default();
    assert!(silent.contains("could not confirm"), "{silent}");
    assert!(silent.contains("did not answer"), "{silent}");
    assert!(
        !silent.contains("is not inside a Git work tree"),
        "{silent}"
    );

    assert_eq!(
        non_git_root_warning_for_probe(root, Some(WorkTreeProbe::Inside)),
        None
    );
}

fn options(root: &Path) -> InitOptions {
    InitOptions {
        root: root.to_path_buf(),
        dry_run: false,
        force: false,
        ci: None,
        mcp: false,
        agents: Vec::new(),
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|err| format!("write {} failed: {err}", path.display()))
}

fn write_nested(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
    }
    write(path, text)
}

fn mcp_options(root: &Path, force: bool) -> InitOptions {
    InitOptions {
        mcp: true,
        force,
        ..options(root)
    }
}

fn mcp_target(plan: &[InitTarget]) -> Result<&InitTarget, String> {
    plan.iter()
        .find(|target| target.path.ends_with(".mcp.json"))
        .ok_or_else(|| "plan has no .mcp.json target".to_string())
}

fn parsed(body: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(body).map_err(|err| format!("body is not JSON: {err}\n{body}"))
}

const RIPR_ENTRY: &str =
    r#"{"command":"ripr","args":["mcp","--stdio"],"env":{"RIPR_MCP_TOOLS_LIST":"slim"}}"#;

#[test]
fn mcp_plan_creates_project_config_and_keeps_an_existing_ripr_toml() -> Result<(), String> {
    let root = temp_root("mcp-create")?;
    write(&root.join("ripr.toml"), "[analysis]\n")?;
    let plan = init_plan(&mcp_options(&root, false))?;
    let target = mcp_target(&plan)?;
    assert_eq!(target.action, InitAction::Create);
    assert_eq!(
        parsed(&target.body)?,
        serde_json::json!({ "mcpServers": { "ripr": parsed(RIPR_ENTRY)? } })
    );
    assert!(target.body.ends_with("}\n"), "{}", target.body);
    let config = plan
        .iter()
        .find(|target| target.path.ends_with("ripr.toml"))
        .ok_or("plan has no ripr.toml target")?;
    assert_eq!(config.action, InitAction::LeaveUnchanged);
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))
}

#[test]
fn mcp_plan_adds_ripr_beside_other_servers() -> Result<(), String> {
    let root = temp_root("mcp-merge")?;
    write(
        &root.join(".mcp.json"),
        r#"{"mcpServers":{"other":{"command":"x"}},"extra":1}"#,
    )?;
    let plan = init_plan(&mcp_options(&root, false))?;
    let target = mcp_target(&plan)?;
    assert_eq!(target.action, InitAction::Update);
    assert_eq!(
        parsed(&target.body)?,
        serde_json::json!({
            "mcpServers": { "other": { "command": "x" }, "ripr": parsed(RIPR_ENTRY)? },
            "extra": 1
        })
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))
}

#[test]
fn mcp_plan_keeps_a_customized_ripr_entry_unless_forced() -> Result<(), String> {
    let root = temp_root("mcp-existing")?;
    let custom = r#"{"mcpServers":{"ripr":{"command":"/opt/ripr","args":["mcp"]}}}"#;
    write(&root.join(".mcp.json"), custom)?;
    let kept = init_plan(&mcp_options(&root, false))?;
    assert_eq!(mcp_target(&kept)?.action, InitAction::LeaveUnchanged);
    let forced = init_plan(&mcp_options(&root, true))?;
    let target = mcp_target(&forced)?;
    assert_eq!(target.action, InitAction::Update);
    assert_eq!(
        parsed(&target.body)?,
        serde_json::json!({ "mcpServers": { "ripr": parsed(RIPR_ENTRY)? } })
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))
}

#[test]
fn mcp_plan_fails_closed_on_unusable_existing_config() -> Result<(), String> {
    let root = temp_root("mcp-malformed")?;
    for (text, needle) in [
        ("{not json", "not valid JSON"),
        ("[]", "not a JSON object"),
        (r#"{"mcpServers":[]}"#, "`mcpServers` that is not an object"),
    ] {
        write(&root.join(".mcp.json"), text)?;
        let err = init_plan(&mcp_options(&root, true))
            .err()
            .ok_or_else(|| format!("{text} should be refused"))?;
        assert!(err.contains(needle), "{text}: {err}");
        assert_eq!(
            std::fs::read_to_string(root.join(".mcp.json")).map_err(|e| e.to_string())?,
            text,
            "planning must not touch the file"
        );
    }
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))
}

#[test]
fn mcp_apply_merges_on_disk_and_is_idempotent() -> Result<(), String> {
    let root = temp_root("mcp-apply")?;
    let path = root.join(".mcp.json");
    write(&path, r#"{"mcpServers":{"other":{"command":"x"}}}"#)?;
    let plan = init_plan(&mcp_options(&root, false))?;
    apply_init_plan(&plan, &root)?;
    let merged = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
    assert_eq!(
        parsed(&merged)?,
        serde_json::json!({
            "mcpServers": { "other": { "command": "x" }, "ripr": parsed(RIPR_ENTRY)? }
        })
    );
    let again = init_plan(&mcp_options(&root, false))?;
    assert_eq!(mcp_target(&again)?.action, InitAction::LeaveUnchanged);
    apply_init_plan(&again, &root)?;
    assert_eq!(
        std::fs::read_to_string(&path).map_err(|err| err.to_string())?,
        merged,
        "a rerun must not change the file"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))
}

#[cfg(unix)]
#[test]
fn mcp_plan_refuses_a_symlinked_config() -> Result<(), String> {
    let root = temp_root("mcp-symlink")?;
    let real = root.join("shared.json");
    write(&real, "{}")?;
    std::os::unix::fs::symlink(&real, root.join(".mcp.json")).map_err(|e| e.to_string())?;
    let err = init_plan(&mcp_options(&root, true))
        .err()
        .ok_or("a symlinked .mcp.json must be refused")?;
    assert!(err.contains("is a symlink"), "{err}");
    assert_eq!(
        std::fs::read_to_string(&real).map_err(|e| e.to_string())?,
        "{}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("cleanup: {err}"))
}

#[test]
fn plan_creates_the_config_in_a_clean_root() -> Result<(), String> {
    let root = temp_root("clean")?;
    let plan = init_plan(&options(&root))?;

    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].action, InitAction::Create);
    assert_eq!(plan[0].path, root.join(CONFIG_FILE_NAME));
    assert!(plan[0].body.contains("[analysis]"));

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn plan_adds_the_workflow_target_for_ci_github() -> Result<(), String> {
    let root = temp_root("ci")?;
    git_init_fixture(&root)?;
    let mut opts = options(&root);
    opts.ci = Some(InitCi::Github);
    let plan = init_plan(&opts)?;

    assert_eq!(plan.len(), 2);
    assert_eq!(plan[1].action, InitAction::Create);
    assert_eq!(plan[1].path, root.join(".github/workflows/ripr.yml"));
    assert!(plan[1].body.contains("name: RIPR"));

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn plan_adds_gitlab_ci_for_ci_gitlab() -> Result<(), String> {
    let root = temp_root("ci-gitlab")?;
    git_init_fixture(&root)?;
    let mut opts = options(&root);
    opts.ci = Some(InitCi::Gitlab);
    let plan = init_plan(&opts)?;

    assert_eq!(plan.len(), 2);
    assert_eq!(plan[1].action, InitAction::Create);
    assert_eq!(plan[1].path, root.join(".gitlab-ci.yml"));
    assert!(plan[1].body.contains("ripr-advisory:"));
    assert!(plan[1].body.contains("allow_failure: true"));

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn plan_rejects_an_existing_config_without_force() -> Result<(), String> {
    let root = temp_root("exists")?;
    write(&root.join(CONFIG_FILE_NAME), "[analysis]\n")?;

    match init_plan(&options(&root)) {
        Ok(_) => return Err("an existing config without --force must block".to_string()),
        Err(message) => {
            assert!(message.contains("already exists"), "{message}");
            assert!(message.contains("ripr init --force"), "{message}");
            assert!(message.contains("resets customizations"), "{message}");
            assert!(message.contains("--force --dry-run"), "{message}");
            assert!(
                message.contains("ripr init --ci github --force"),
                "{message}"
            );
            assert!(message.contains("keeps the config"), "{message}");
        }
    }

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #9244: a root selected as `<dir>/.` (what the default `.` becomes after
/// it is joined onto the working directory) prints as `<dir>` in the
/// recovery commands and the workflow refresh note.
#[test]
fn init_roots_drop_the_trailing_current_dir_segment() -> Result<(), String> {
    let root = temp_root("dotroot")?;
    let dotted = root.join(".");
    let shown = output::path::human_path(&root);

    assert_eq!(init_command_root(&dotted)?, shown);
    assert_eq!(init_command_root(&root)?, shown);

    write(&root.join(CONFIG_FILE_NAME), "[analysis]\n")?;
    let message = init_plan(&options(&dotted))
        .err()
        .ok_or("an existing config without --force must block")?;
    assert!(
        message.contains(&format!("--root {}`", shell_quote_for_test(&shown))),
        "{message}"
    );
    assert!(!message.contains("/.`"), "{message}");

    let guidance = workflow_refresh_guidance(&dotted, InitCi::Github);
    assert!(
        guidance.contains(&format!("--root {}`", shell_quote_for_test(&shown))),
        "{guidance}"
    );
    assert!(!guidance.contains("/.`"), "{guidance}");

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn ci_next_guidance_matches_the_workflow_pin_state() {
    let released = ci_next_guidance(InitCi::Github, "workflow", "0.0.0", false);
    assert!(
        released.contains("commit the generated files, then open or update a pull request"),
        "{released}"
    );
    assert!(!released.contains("hold off committing"), "{released}");

    let development_version = "0.11.0";
    let development = ci_next_guidance(InitCi::Github, "workflow", development_version, true);
    assert!(
        development.contains(&format!(
            "hold off committing the generated files until ripr {development_version} is published and the workflow is refreshed"
        )),
        "{development}"
    );
    assert!(
        !development.contains("commit the generated files, then open or update a pull request"),
        "{development}"
    );

    let gitlab = ci_next_guidance(InitCi::Gitlab, "pipeline", development_version, true);
    assert!(gitlab.contains("commit the generated files"), "{gitlab}");
}

#[test]
fn current_dir_suffix_is_kept_where_stripping_changes_the_target() {
    assert_eq!(without_current_dir_suffix("/work/demo/."), "/work/demo");
    assert_eq!(without_current_dir_suffix("/work/demo"), "/work/demo");
    assert_eq!(without_current_dir_suffix("/work/.hidden"), "/work/.hidden");
    // `/.` is the filesystem root itself and a drive root ends in `:/.`;
    // the stripped spellings ("" and a drive-relative `X:`) would name
    // something else.
    assert_eq!(without_current_dir_suffix("/."), "/.");
    let drive_root = format!("{}:/.", 'D');
    assert_eq!(without_current_dir_suffix(&drive_root), drive_root);
}

fn shell_quote_for_test(path: &str) -> String {
    crate::agent::loop_commands::shell_arg(path)
}

#[test]
fn plan_overwrites_an_existing_config_with_force() -> Result<(), String> {
    let root = temp_root("force")?;
    write(&root.join(CONFIG_FILE_NAME), "[analysis]\n")?;
    let mut opts = options(&root);
    opts.force = true;

    let plan = init_plan(&opts)?;
    assert_eq!(plan[0].action, InitAction::Overwrite);

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// An existing config only blocks when there is nothing else to do; with
/// `--ci` the run still has a workflow to write.
#[test]
fn plan_leaves_an_existing_config_alone_when_ci_still_has_work() -> Result<(), String> {
    let root = temp_root("leave")?;
    git_init_fixture(&root)?;
    write(&root.join(CONFIG_FILE_NAME), "[analysis]\n")?;
    let mut opts = options(&root);
    opts.ci = Some(InitCi::Github);

    let plan = init_plan(&opts)?;
    assert_eq!(plan[0].action, InitAction::LeaveUnchanged);
    assert_eq!(plan[1].action, InitAction::Create);

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Upgrade path: refreshing an existing workflow with `--force` replaces
/// the workflow and keeps the repository's own `ripr.toml`.
#[test]
fn plan_ci_force_refreshes_the_workflow_and_keeps_the_config() -> Result<(), String> {
    let root = temp_root("ci-force")?;
    git_init_fixture(&root)?;
    write(
        &root.join(CONFIG_FILE_NAME),
        "[lsp]\nseam_diagnostics = false\n",
    )?;
    let workflow = root.join(".github/workflows/ripr.yml");
    if let Some(parent) = workflow.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
    }
    write(&workflow, "run: cargo install ripr --locked\n")?;
    let mut opts = options(&root);
    opts.ci = Some(InitCi::Github);
    opts.force = true;

    let plan = init_plan(&opts)?;
    assert_eq!(plan[0].action, InitAction::LeaveUnchanged);
    assert_eq!(plan[1].action, InitAction::Overwrite);
    apply_init_plan(&plan, &opts.root)?;
    let config = std::fs::read_to_string(root.join(CONFIG_FILE_NAME))
        .map_err(|err| format!("read config failed: {err}"))?;
    assert_eq!(config, "[lsp]\nseam_diagnostics = false\n");
    let written =
        std::fs::read_to_string(&workflow).map_err(|err| format!("read workflow failed: {err}"))?;
    assert!(written.contains("ripr-check@v"), "{written}");

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn plan_rejects_an_existing_workflow_without_force() -> Result<(), String> {
    let root = temp_root("wf-exists")?;
    git_init_fixture(&root)?;
    let workflow = root.join(".github/workflows/ripr.yml");
    if let Some(parent) = workflow.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
    }
    write(&workflow, "name: existing\n")?;
    let mut opts = options(&root);
    opts.ci = Some(InitCi::Github);

    match init_plan(&opts) {
        Ok(_) => return Err("an existing workflow without --force must block".to_string()),
        Err(message) => {
            assert!(message.contains("already exists"), "{message}");
            assert!(
                message.contains("ripr init --ci github --force"),
                "{message}"
            );
            assert!(
                !message.contains("resets customizations"),
                "config-overwrite wording must not leak into the workflow hint: {message}"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn plan_rejects_a_root_that_is_not_a_directory() -> Result<(), String> {
    let root = temp_root("bad-root")?;
    let file_root = root.join("a-file");
    write(&file_root, "not a directory\n")?;

    match init_plan(&options(&file_root)) {
        Ok(_) => return Err("a non-directory root must block".to_string()),
        Err(message) => assert!(message.contains("is not a directory"), "{message}"),
    }

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #2576 review: the plan must reject a parent `create_dir_all` cannot
/// make, and must name the entry that actually blocks it.
#[test]
fn plan_rejects_a_workflow_parent_that_is_a_file() -> Result<(), String> {
    let root = temp_root("parent-file")?;
    git_init_fixture(&root)?;
    write(&root.join(".github"), "not a directory\n")?;
    let mut opts = options(&root);
    opts.ci = Some(InitCi::Github);

    match init_plan(&opts) {
        Ok(_) => return Err("an uncreatable parent must block".to_string()),
        Err(message) => {
            assert!(
                message.contains("exists and is not a directory; move or remove it, then rerun"),
                "{message}"
            );
            assert!(
                message.contains(&root.join(".github").display().to_string()),
                "message should name the blocking entry: {message}"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn creatable_parent_accepts_directories_that_do_not_exist_yet() -> Result<(), String> {
    let root = temp_root("deep")?;
    ensure_creatable_parent(&root.join("a/b/c/file.yml"))?;

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn occupied_reports_absent_and_present_paths() -> Result<(), String> {
    let root = temp_root("occupied")?;
    assert!(!path_is_occupied(&root.join("missing"))?);

    let file = root.join("present");
    write(&file, "x")?;
    assert!(path_is_occupied(&file)?);

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// `Path::exists()` follows symlinks and reports `false` here, but
/// `create_new` still refuses the path, so planning must call it occupied.
#[cfg(unix)]
#[test]
fn occupied_reports_a_dangling_symlink_as_present() -> Result<(), String> {
    let root = temp_root("dangling")?;
    let link = root.join("link");
    std::os::unix::fs::symlink(root.join("nowhere"), &link)
        .map_err(|err| format!("symlink failed: {err}"))?;

    assert!(!link.exists(), "precondition: exists() misses this case");
    assert!(path_is_occupied(&link)?);

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn action_labels_are_padded_to_a_common_width() {
    let width = InitAction::Create.label().len();
    assert_eq!(InitAction::Overwrite.label().len(), width);
    assert_eq!(InitAction::LeaveUnchanged.label().len(), width);
    assert!(InitAction::Create.label().starts_with("create"));
    assert!(InitAction::Overwrite.label().starts_with("overwrite"));
    assert!(
        InitAction::LeaveUnchanged
            .label()
            .starts_with("leave existing")
    );
}
