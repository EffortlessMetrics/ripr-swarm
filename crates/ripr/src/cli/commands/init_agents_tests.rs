#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_root(name: &str) -> Result<PathBuf, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-init-agents-{name}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    Ok(root)
}

fn plan(agent: InitAgent, path: &Path, force: bool) -> Result<InitTarget, String> {
    plan_agent_target(agent, path.to_path_buf(), force, AgentLanguages::RUST)
}

/// Plan, then apply the way `apply_init_plan` writes an update.
fn apply(target: &InitTarget) -> Result<(), String> {
    if target.action == InitAction::LeaveUnchanged {
        return Ok(());
    }
    if let Some(parent) = target.path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    std::fs::write(&target.path, &target.body).map_err(|err| err.to_string())
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|err| err.to_string())
}

#[test]
fn block_fits_the_budget_and_names_the_stop_rules() {
    assert!(
        AGENT_BLOCK.lines().count() <= 40,
        "block grew past 40 lines"
    );
    for needle in [
        "DONE",
        "STOP and report",
        "verify is refused with no gap row: only `limits=` remain",
        "`verify=refused` with gap rows (`gaps=` or `unconfirmed_gaps=` above 0): return to WRITE with this report as your FIND",
        // #17745: listed unconfirmed rows are gaps, the existing suite runs
        // once, and `unanalyzed=` never means force-adding ignored files.
        "`unconfirmed_gaps=` rows are gaps too (advisory)",
        "`unanalyzed=`: `git add -N` a file only if your change needs it",
        "Never force-add ignored generated files.",
        "the change may be unintended",
        "exits 2 or 3",
        "ripr repair",
    ] {
        assert!(AGENT_BLOCK.contains(needle), "block lost {needle:?}");
    }
    assert!(
        !AGENT_BLOCK.contains("with `gaps=0`") && !AGENT_BLOCK.contains("Analyzer limit"),
        "a STOP rule keyed on gaps=0 or human-only wording came back (#17745)"
    );
}

/// #20247: the block asks for the value the change is meant to produce and
/// says to stop when the code returns something else. "What the changed code
/// does now" had an agent copy a wrong boundary into a passing test, and the
/// only guard was another test failing, which is unlikely on the lines ripr
/// reports: no test appears to check them.
#[test]
fn block_asks_for_the_intended_value_and_stops_on_a_mismatch() {
    for needle in [
        "pinning what the change is meant to do",
        "not copied from a run",
        "does not intend, or another test fails, STOP and report it",
        "STOP and report it",
        "do not pin it",
    ] {
        assert!(AGENT_BLOCK.contains(needle), "block lost {needle:?}");
    }
    assert!(
        !AGENT_BLOCK.contains("does now"),
        "the block asks for whatever the changed code returns again"
    );
    for languages in [
        AgentLanguages {
            rust: false,
            python: true,
            ..AgentLanguages::RUST
        },
        AgentLanguages {
            rust: false,
            typescript: true,
            ..AgentLanguages::RUST
        },
    ] {
        let block = languages.block();
        for needle in [
            "Pin what the change is meant to do",
            "not copied from a run",
            "returns a value the change does not intend",
            "STOP and report it, do not pin it",
        ] {
            assert!(block.contains(needle), "preview block lost {needle:?}");
        }
        assert!(!block.contains("does now"), "{block}");
    }
}

#[test]
fn block_uses_one_complete_post_edit_report() {
    let find = AGENT_BLOCK.split("1. FIND").nth(1).unwrap_or("");
    let verify = AGENT_BLOCK.split("4. VERIFY").nth(1).unwrap_or("");
    let done = verify.split("5. DONE").nth(1).unwrap_or("");
    let done = done.split("STOP and report").next().unwrap_or("");
    assert!(find.contains("ripr check --quiet --format agent"));
    assert!(find.contains("Add `--format agent`"));
    assert!(
        find.contains("only if no `--format` is present; for `--from` plus `--suppression-policy`")
    );
    assert!(find.contains("keep it as printed"));
    assert_eq!(
        verify.matches("ripr check --quiet --format agent").count(),
        1
    );
    assert!(
        !AGENT_BLOCK.contains("json-compact"),
        "ordinary verification must not require the full JSON document"
    );
    assert!(!done.contains("ripr check"));
    for condition in [
        "same report",
        "last line `verify=complete|...`",
        "`verify=complete_with_limits|...` (only analyzer limits remain; report its `limits=`)",
        "`verify=refused`",
        "a missing `verify=` line",
        "cut-off report",
        "`done=` or an empty gap list alone is never enough",
        "if inputs change, repeat VERIFY",
    ] {
        assert!(done.contains(condition), "block lost {condition:?}");
    }
}

#[test]
fn quickstart_page_carries_the_identical_block() -> Result<(), String> {
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/AGENT_QUICKSTART.md");
    let text = read(&page)?;
    assert!(
        text.contains(AGENT_BLOCK),
        "docs/AGENT_QUICKSTART.md must contain the exact block `ripr init --agents` writes"
    );
    Ok(())
}

#[test]
fn create_writes_a_marked_section_and_cursor_gets_frontmatter() -> Result<(), String> {
    let root = temp_root("create")?;
    let claude = plan(InitAgent::Claude, &root.join("CLAUDE.md"), false)?;
    assert_eq!(claude.action, InitAction::Create);
    assert!(claude.body.starts_with(BEGIN_PREFIX));
    assert!(claude.body.ends_with(&format!("{END_LINE}\n")));
    let cursor = plan(InitAgent::Cursor, &root.join(CURSOR_RULE_FILE), false)?;
    assert!(cursor.body.starts_with("---\n"));
    assert!(cursor.body.contains(BEGIN_PREFIX));
    Ok(())
}

#[test]
fn append_keeps_the_users_content_and_a_rerun_is_idempotent() -> Result<(), String> {
    let root = temp_root("idem")?;
    let path = root.join("AGENTS.md");
    let mine = "# My project\n\nUse tabs.";
    std::fs::write(&path, mine).map_err(|err| err.to_string())?;
    let first = plan(InitAgent::Codex, &path, false)?;
    assert_eq!(first.action, InitAction::Update);
    assert!(first.body.starts_with("# My project\n\nUse tabs.\n\n"));
    apply(&first)?;
    let after_first = read(&path)?;
    let second = plan(InitAgent::Codex, &path, false)?;
    assert_eq!(second.action, InitAction::LeaveUnchanged);
    apply(&second)?;
    assert_eq!(
        read(&path)?,
        after_first,
        "a rerun must not change the file"
    );
    let forced = plan(InitAgent::Codex, &path, true)?;
    assert_eq!(forced.action, InitAction::LeaveUnchanged);
    assert_eq!(forced.body, after_first);
    assert_eq!(after_first.matches(BEGIN_PREFIX).count(), 1);
    Ok(())
}

#[test]
fn an_edited_section_is_kept_unless_forced_and_force_keeps_the_rest() -> Result<(), String> {
    let root = temp_root("force")?;
    let path = root.join("CLAUDE.md");
    let text = format!("before\n{BEGIN_LINE}\nstale edited text\n{END_LINE}\nafter\n");
    std::fs::write(&path, &text).map_err(|err| err.to_string())?;
    let kept = plan(InitAgent::Claude, &path, false)?;
    assert_eq!(kept.action, InitAction::LeaveUnchanged);
    assert_eq!(
        kept.body, text,
        "no-force must not rewrite an edited section"
    );
    let forced = plan(InitAgent::Claude, &path, true)?;
    assert_eq!(forced.action, InitAction::Update);
    assert_eq!(
        forced.body,
        format!("before\n{}after\n", marked_section(AgentLanguages::RUST)),
        "force must replace exactly the marked section and nothing else"
    );
    Ok(())
}

#[test]
fn marker_text_in_prose_is_not_a_section() -> Result<(), String> {
    let root = temp_root("prose")?;
    let path = root.join("CLAUDE.md");
    let text = format!("Docs: write `{BEGIN_PREFIX}` to start a section.\nmore\n");
    std::fs::write(&path, &text).map_err(|err| err.to_string())?;
    let planned = plan(InitAgent::Claude, &path, true)?;
    assert_eq!(planned.action, InitAction::Update);
    assert!(planned.body.starts_with(&text), "user prose must be kept");
    assert!(
        planned
            .body
            .ends_with(&marked_section(AgentLanguages::RUST))
    );
    Ok(())
}

const PYTHON: AgentLanguages = AgentLanguages {
    rust: false,
    python: true,
    typescript: false,
    python_not_enabled: false,
    detection_partial: false,
    typescript_not_enabled: false,
};
const TYPESCRIPT: AgentLanguages = AgentLanguages {
    rust: false,
    python: false,
    typescript: true,
    python_not_enabled: false,
    detection_partial: false,
    typescript_not_enabled: false,
};
const ALL_ENABLED: [LanguageId; 3] = [LanguageId::Rust, LanguageId::Python, LanguageId::TypeScript];
const RUST_AND_PYTHON: [LanguageId; 2] = [LanguageId::Rust, LanguageId::Python];

fn write_nested_mixed_repo(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join("crates/core/src")).map_err(|err| err.to_string())?;
    std::fs::create_dir_all(root.join("python")).map_err(|err| err.to_string())?;
    std::fs::write(
        root.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|err| err.to_string())?;
    std::fs::write(
        root.join("crates/core/src/lib.rs"),
        "pub fn answer() -> i32 { 42 }\n",
    )
    .map_err(|err| err.to_string())?;
    std::fs::write(
        root.join("python/pyproject.toml"),
        "[project]\nname = \"py\"\n",
    )
    .map_err(|err| err.to_string())?;
    Ok(())
}

fn assert_mixed_rust_and_python(languages: AgentLanguages) {
    assert!(
        languages.rust && languages.python,
        "expected mixed: {languages:?}"
    );
    let block = languages.block();
    assert!(block.starts_with(AGENT_BLOCK), "{block}");
    assert!(block.contains("pytest -k"), "{block}");
    let front = languages.cursor_frontmatter();
    assert!(front.contains("Rust/Python behavior"), "{front}");
    assert!(front.contains("\"**/*.rs\", \"**/*.py\""), "{front}");
}

fn assert_compact_verification(block: &str) {
    let (before_verify, verify) = block.split_once("4. VERIFY").unwrap_or(("", ""));
    let (verify, done) = verify.split_once("5. DONE").unwrap_or(("", ""));
    let done = done.split("STOP and report").next().unwrap_or("");
    assert!(before_verify.contains("ripr check --quiet --format agent"));
    assert_eq!(
        verify.matches("ripr check --quiet --format agent").count(),
        1,
        "VERIFY must request one compact post-edit check:\n{block}"
    );
    assert!(
        !done.contains("ripr check"),
        "DONE must reuse VERIFY:\n{block}"
    );
    for condition in [
        "same report",
        "require exit 0",
        "last line `verify=complete|...`",
        "`verify=complete_with_limits|...` (only analyzer limits remain; report its `limits=`)",
        "`verify=refused`",
        "a missing `verify=` line",
        "cut-off report",
        "`done=` or an empty gap list alone is never enough",
        "if inputs change, repeat VERIFY",
        "does not establish runtime bug detection",
    ] {
        assert!(
            done.contains(condition),
            "block lost {condition:?}:\n{block}"
        );
    }
    for obsolete in ["--format json", "summary.findings", "summary.exposed"] {
        assert!(
            !block.contains(obsolete),
            "ordinary completion must not require JSON drilldown ({obsolete}):\n{block}"
        );
    }
}

#[test]
fn preview_blocks_verify_from_the_same_compact_report() {
    for languages in [
        PYTHON,
        TYPESCRIPT,
        AgentLanguages {
            python: true,
            ..TYPESCRIPT
        },
    ] {
        let block = languages.block();
        assert_compact_verification(&block);
        assert!(block.contains(languages.verify_command()), "{block}");
        assert!(
            block.contains("preview, so results are advisory"),
            "{block}"
        );
        assert!(
            block.contains("same root, `--base` and `--worktree` on the saved source"),
            "{block}"
        );
        assert!(
            block.contains("new files need `git add -N PATH`"),
            "{block}"
        );
    }
}

#[test]
fn mixed_language_blocks_do_not_reintroduce_json_completion_fields() {
    for languages in [
        AgentLanguages::RUST,
        AgentLanguages {
            python: true,
            ..AgentLanguages::RUST
        },
        AgentLanguages {
            typescript: true,
            ..AgentLanguages::RUST
        },
        AgentLanguages {
            python: true,
            typescript: true,
            ..AgentLanguages::RUST
        },
    ] {
        let block = languages.block();
        assert!(block.starts_with(AGENT_BLOCK), "{block}");
        assert_compact_verification(&block);
        if languages.python || languages.typescript {
            assert!(block.contains(languages.verify_command()), "{block}");
            assert!(block.contains("results are advisory"), "{block}");
        }
    }
}

#[test]
fn rust_root_keeps_the_rust_text_and_globs() {
    assert_eq!(AgentLanguages::RUST.block(), AGENT_BLOCK);
    let front = AgentLanguages::RUST.cursor_frontmatter();
    assert!(front.contains("changing Rust behavior"), "{front}");
    assert!(front.contains("globs: [\"**/*.rs\"]"), "{front}");
}

#[test]
fn python_block_names_pytest_and_does_not_promise_guided_repair() {
    let block = PYTHON.block();
    for needle in [
        "(Python, preview)",
        "pytest -k",
        "unittest",
        "assert result == expected",
    ] {
        assert!(block.contains(needle), "python block lost {needle:?}");
    }
    for banned in [
        "cargo",
        "assert_eq!",
        "/target/",
        "Optional guided repair",
        "(Rust",
    ] {
        assert!(!block.contains(banned), "python block mentions {banned:?}");
    }
    assert!(block.contains("`ripr repair` and `--seam-id` are Rust only"));
    assert!(block.contains("run that exact command"));
    assert!(
        !block.contains("gaps=0` with no"),
        "weak DONE rule came back"
    );
    assert!(
        !block.contains("with `gaps=0`") && !block.contains("Analyzer limit"),
        "a STOP rule keyed on gaps=0 or human-only wording came back (#17745)"
    );
    for needle in [
        "last line `verify=complete|...`",
        "`verify=complete_with_limits|...` (only analyzer limits remain; report its `limits=`)",
        "`verify=refused`",
        "a missing `verify=` line",
        "empty scope, no changed behavior, partial analysis",
        "verify is refused with no gap row: only `limits=` remain",
        "`verify=refused` with gap rows (`gaps=` or `unconfirmed_gaps=` above 0): return to WRITE with this report as your FIND",
        // #17745: listed unconfirmed rows are gaps, the existing suite runs
        // once, and `unanalyzed=` never means force-adding ignored files.
        "`unconfirmed_gaps=` rows are gaps too (advisory)",
        "`unanalyzed=`: `git add -N` a file only if your change needs it",
        "Never force-add ignored generated files.",
        "the change may be unintended",
        "after one more exact-assert test, or after your third `ripr check`",
        // #20723: agents ran 3 to 5 checks; tests first and a stated run budget cut that to 2.
        "2 `ripr check` runs in total is normal, 3 is the limit",
        "DETAIL  Optional, most gaps do not need it.",
        "exits 2 or 3",
        "same root, `--base` and `--worktree` on the saved source",
    ] {
        assert!(block.contains(needle), "python block lost {needle:?}");
        assert!(
            TYPESCRIPT.block().contains(needle),
            "typescript block lost {needle:?}"
        );
    }
    let front = PYTHON.cursor_frontmatter();
    assert!(front.contains("changing Python behavior"), "{front}");
    assert!(front.contains("globs: [\"**/*.py\"]"), "{front}");
}

#[test]
fn typescript_block_names_jest_and_vitest_and_globs_cover_ts_and_js() {
    let block = TYPESCRIPT.block();
    for needle in [
        "TypeScript/JavaScript, preview",
        "npx jest",
        "npx vitest",
        "toBe",
    ] {
        assert!(block.contains(needle), "typescript block lost {needle:?}");
    }
    for banned in [
        "cargo",
        "assert_eq!",
        "/target/",
        "Optional guided repair",
        "pytest",
    ] {
        assert!(
            !block.contains(banned),
            "typescript block mentions {banned:?}"
        );
    }
    let front = TYPESCRIPT.cursor_frontmatter();
    for glob in ["**/*.ts", "**/*.tsx", "**/*.js", "**/*.jsx"] {
        assert!(front.contains(glob), "{front}");
    }
    assert!(!front.contains("**/*.rs"), "{front}");
}

#[test]
fn mixed_rust_and_python_keeps_the_rust_block_and_adds_the_preview_note() {
    let mixed = AgentLanguages {
        python: true,
        ..AgentLanguages::RUST
    };
    let block = mixed.block();
    assert!(block.starts_with(AGENT_BLOCK));
    assert!(block.contains("`ripr repair` and `ripr agent stub` are Rust only"));
    assert!(block.contains("pytest -k"));
    assert!(block.contains("advisory"));
    assert_compact_verification(&block);
    let front = mixed.cursor_frontmatter();
    assert!(front.contains("Rust/Python behavior"), "{front}");
    assert!(front.contains("\"**/*.rs\", \"**/*.py\""), "{front}");
}

#[test]
fn detect_reads_the_root_markers() -> Result<(), String> {
    let root = temp_root("detect")?;
    assert_eq!(
        AgentLanguages::detect(&root, &ALL_ENABLED),
        AgentLanguages::RUST
    );
    std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"x\"\n")
        .map_err(|err| err.to_string())?;
    assert_eq!(AgentLanguages::detect(&root, &ALL_ENABLED), PYTHON);
    std::fs::write(root.join("package.json"), "{}").map_err(|err| err.to_string())?;
    assert_eq!(
        AgentLanguages::detect(&root, &ALL_ENABLED),
        AgentLanguages {
            python: true,
            ..TYPESCRIPT
        }
    );
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n")
        .map_err(|err| err.to_string())?;
    assert!(AgentLanguages::detect(&root, &ALL_ENABLED).rust);
    let planned = plan_agent_target(
        InitAgent::Cursor,
        root.join(CURSOR_RULE_FILE),
        false,
        AgentLanguages::detect(&root, &ALL_ENABLED),
    )?;
    assert!(planned.body.contains("**/*.py"), "{}", planned.body);
    Ok(())
}

/// #21849: nested `crates/*/Cargo.toml` plus a Python package must keep the Rust
/// agent loop when `ripr check` analyzes both, without a root manifest or `ripr.toml`.
#[test]
fn detect_keeps_rust_for_nested_crate_with_python() -> Result<(), String> {
    let root = temp_root("nested-mixed")?;
    write_nested_mixed_repo(&root)?;
    assert_mixed_rust_and_python(AgentLanguages::detect(&root, &RUST_AND_PYTHON));
    Ok(())
}

/// #21849: an explicit `ripr.toml` that enables Rust and Python must not fall
/// back to Python-only notes when shallow markers miss the nested crate.
#[test]
fn detect_keeps_rust_for_configured_mixed_nested_repo() -> Result<(), String> {
    let root = temp_root("configured-mixed")?;
    write_nested_mixed_repo(&root)?;
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\", \"python\"]\n",
    )
    .map_err(|err| err.to_string())?;
    assert_mixed_rust_and_python(AgentLanguages::detect(&root, &RUST_AND_PYTHON));
    Ok(())
}

#[test]
fn detect_python_only_repo_stays_python_only() -> Result<(), String> {
    let root = temp_root("python-only")?;
    std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"solo\"\n")
        .map_err(|err| err.to_string())?;
    let languages = AgentLanguages::detect(&root, &RUST_AND_PYTHON);
    assert_eq!(languages, PYTHON);
    assert!(languages.block().contains("(Python, preview)"));
    assert!(!languages.block().starts_with(AGENT_BLOCK));
    Ok(())
}

#[test]
fn detect_python_only_ignores_generated_rust_under_build() -> Result<(), String> {
    let root = temp_root("python-build-rs")?;
    std::fs::create_dir_all(root.join("build")).map_err(|err| err.to_string())?;
    std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"solo\"\n")
        .map_err(|err| err.to_string())?;
    std::fs::write(root.join("build/bindings.rs"), "fn main() {}\n")
        .map_err(|err| err.to_string())?;
    let languages = AgentLanguages::detect(&root, &RUST_AND_PYTHON);
    assert_eq!(languages, PYTHON, "build/*.rs must not restore Rust notes");
    Ok(())
}

#[test]
fn detect_rust_only_nested_crate_stays_rust() -> Result<(), String> {
    let root = temp_root("rust-nested")?;
    std::fs::create_dir_all(root.join("crates/core")).map_err(|err| err.to_string())?;
    std::fs::write(
        root.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core\"\n",
    )
    .map_err(|err| err.to_string())?;
    let languages = AgentLanguages::detect(&root, &[LanguageId::Rust]);
    assert_eq!(languages, AgentLanguages::RUST);
    assert_eq!(languages.block(), AGENT_BLOCK);
    Ok(())
}

#[test]
fn detected_but_not_enabled_languages_are_not_promised() {
    let found = [LanguageId::Python, LanguageId::JavaScript];
    // `enabled = ["rust"]` in a Python + JavaScript repo: no preview block.
    let rust_only = AgentLanguages::from_languages(&found, &[LanguageId::Rust]);
    assert_eq!(
        rust_only,
        AgentLanguages {
            python_not_enabled: true,
            detection_partial: false,
            typescript_not_enabled: true,
            ..AgentLanguages::RUST
        }
    );
    let block = rust_only.block();
    assert!(block.starts_with(AGENT_BLOCK), "{block}");
    for banned in [
        "pytest",
        "npx jest",
        "(Python, preview)",
        "Python/TypeScript files here are a preview",
    ] {
        assert!(
            !block.contains(banned),
            "disabled language promised: {banned:?}"
        );
    }
    assert!(
        block.contains("Python and TypeScript/JavaScript files here are NOT analyzed"),
        "{block}"
    );
    assert!(block.contains("lacks `python` and `typescript`"), "{block}");
    assert!(block.contains("Run `ripr doctor` for the fix"), "{block}");
    let front = rust_only.cursor_frontmatter();
    assert!(front.contains("globs: [\"**/*.rs\"]"), "{front}");

    // Python enabled, JavaScript not: Python preview plus a TS note only.
    let python_only =
        AgentLanguages::from_languages(&found, &[LanguageId::Rust, LanguageId::Python]);
    assert_eq!(
        python_only,
        AgentLanguages {
            detection_partial: false,
            typescript_not_enabled: true,
            ..PYTHON
        }
    );
    let block = python_only.block();
    assert!(block.contains("(Python, preview)"), "{block}");
    assert!(!block.contains("npx jest"), "{block}");
    assert!(
        block.contains("TypeScript/JavaScript files here are NOT analyzed"),
        "{block}"
    );
    assert!(!block.contains("Python and TypeScript"), "{block}");

    // Everything enabled: no note.
    let all = AgentLanguages::from_languages(&found, &ALL_ENABLED);
    assert!(!all.block().contains("NOT analyzed"));
    assert!(all.python && all.typescript && !all.rust);
}

#[test]
fn force_refreshes_generated_cursor_frontmatter_but_not_user_frontmatter() -> Result<(), String> {
    let root = temp_root("cursor-front")?;
    let path = root.join(CURSOR_RULE_FILE);
    let mixed = AgentLanguages {
        python: true,
        ..AgentLanguages::RUST
    };
    apply(&plan(InitAgent::Cursor, &path, false)?)?;
    let rust_text = read(&path)?;
    assert!(rust_text.starts_with(&AgentLanguages::RUST.cursor_frontmatter()));
    // The user adds notes after the section.
    let with_notes = format!("{rust_text}\nMy own rule.\n");
    std::fs::write(&path, &with_notes).map_err(|err| err.to_string())?;

    // Python appears; without --force nothing changes.
    let kept = plan_agent_target(InitAgent::Cursor, path.clone(), false, mixed)?;
    assert_eq!(kept.action, InitAction::LeaveUnchanged);
    assert_eq!(kept.body, with_notes);

    let forced = plan_agent_target(InitAgent::Cursor, path.clone(), true, mixed)?;
    assert_eq!(forced.action, InitAction::Update);
    assert_eq!(
        forced.body,
        format!(
            "{}{}\nMy own rule.\n",
            mixed.cursor_frontmatter(),
            marked_section(mixed)
        ),
        "force must refresh ripr's front matter and section and keep the user's notes"
    );
    assert!(
        forced.body.contains("\"**/*.rs\", \"**/*.py\""),
        "{}",
        forced.body
    );
    apply(&forced)?;
    let again = plan_agent_target(InitAgent::Cursor, path.clone(), true, mixed)?;
    assert_eq!(
        again.action,
        InitAction::LeaveUnchanged,
        "refresh is idempotent"
    );

    // User-authored front matter is never rewritten, even with --force.
    let custom = format!(
        "---\ndescription: my team rule\nglobs: [\"src/**/*.rs\"]\n---\n{}",
        marked_section(AgentLanguages::RUST)
    );
    std::fs::write(&path, &custom).map_err(|err| err.to_string())?;
    let forced = plan_agent_target(InitAgent::Cursor, path.clone(), true, mixed)?;
    assert_eq!(forced.action, InitAction::Update);
    assert_eq!(
        forced.body,
        format!(
            "---\ndescription: my team rule\nglobs: [\"src/**/*.rs\"]\n---\n{}",
            marked_section(mixed)
        )
    );
    // A ripr-shaped front matter in a non-Cursor file is user text.
    let claude = root.join("CLAUDE.md");
    let text = format!(
        "{}{}",
        AgentLanguages::RUST.cursor_frontmatter(),
        marked_section(AgentLanguages::RUST)
    );
    std::fs::write(&claude, &text).map_err(|err| err.to_string())?;
    let forced = plan_agent_target(InitAgent::Claude, claude, true, mixed)?;
    assert!(
        forced
            .body
            .starts_with(&AgentLanguages::RUST.cursor_frontmatter())
    );
    Ok(())
}

#[test]
fn repeated_nested_reversed_and_orphan_markers_fail_closed() -> Result<(), String> {
    let root = temp_root("layouts")?;
    let path = root.join("CLAUDE.md");
    let layouts = [
        format!("{BEGIN_LINE}\na\n{END_LINE}\nmine\n{BEGIN_LINE}\nb\n{END_LINE}\n"),
        format!("{BEGIN_LINE}\na\n{BEGIN_LINE}\nb\n{END_LINE}\nmine\n"),
        format!("{BEGIN_LINE}\na\n{END_LINE}\nmine\n{END_LINE}\n"),
        format!("mine\n{END_LINE}\n{BEGIN_LINE}\na\n"),
        format!("mine\n{END_LINE}\nmore\n"),
    ];
    for text in &layouts {
        std::fs::write(&path, text).map_err(|err| err.to_string())?;
        for force in [false, true] {
            let err = plan(InitAgent::Claude, &path, force)
                .err()
                .ok_or("an ambiguous marker layout must be refused")?;
            assert!(err.contains("nothing was written"), "{err}");
        }
        assert_eq!(read(&path)?, *text, "the file must be untouched");
    }
    Ok(())
}

#[test]
fn unterminated_marker_fails_closed_without_writing() -> Result<(), String> {
    let root = temp_root("unterminated")?;
    let path = root.join("CLAUDE.md");
    let text = format!("keep me\n{BEGIN_LINE}\nmy notes with no end marker\n");
    std::fs::write(&path, &text).map_err(|err| err.to_string())?;
    for force in [false, true] {
        let err = plan(InitAgent::Claude, &path, force)
            .err()
            .ok_or("an unterminated marker must be refused")?;
        assert!(err.contains("without its end marker"), "{err}");
    }
    assert_eq!(read(&path)?, text);
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_and_non_file_targets_are_refused() -> Result<(), String> {
    let root = temp_root("symlink")?;
    let real = root.join("real.md");
    std::fs::write(&real, "mine\n").map_err(|err| err.to_string())?;
    let link = root.join("CLAUDE.md");
    std::os::unix::fs::symlink(&real, &link).map_err(|err| err.to_string())?;
    let err = plan(InitAgent::Claude, &link, true)
        .err()
        .ok_or("a symlinked instruction file must be refused")?;
    assert!(err.contains("is a symlink"), "{err}");
    let dir = root.join("AGENTS.md");
    std::fs::create_dir(&dir).map_err(|err| err.to_string())?;
    let err = plan(InitAgent::Codex, &dir, true)
        .err()
        .ok_or("a directory must be refused")?;
    assert!(err.contains("not a regular file"), "{err}");
    assert_eq!(read(&real)?, "mine\n");
    Ok(())
}

#[test]
fn non_utf8_content_is_refused_not_clobbered() -> Result<(), String> {
    let root = temp_root("binary")?;
    let path = root.join("CLAUDE.md");
    std::fs::write(&path, [0xff, 0xfe, 0x00]).map_err(|err| err.to_string())?;
    let err = plan(InitAgent::Claude, &path, true)
        .err()
        .ok_or("unreadable text must be refused")?;
    assert!(err.contains("cannot read existing"), "{err}");
    Ok(())
}

#[test]
fn parse_accepts_each_target_all_and_dedups() -> Result<(), String> {
    let mut agents = Vec::new();
    parse_agents("cursor", &mut agents)?;
    parse_agents("all", &mut agents)?;
    assert_eq!(
        agents,
        vec![InitAgent::Cursor, InitAgent::Claude, InitAgent::Codex]
    );
    let err = parse_agents("copilot", &mut agents)
        .err()
        .ok_or("unknown target must be refused")?;
    assert!(err.contains("copilot") && err.contains("cursor"), "{err}");
    Ok(())
}

/// #20570: on ten well-tested projects the existing tests already failed on
/// every seeded edit, yet the block had the agent write a test before it ran
/// them. Every variant runs the suite before the loop starts.
#[test]
fn every_block_runs_the_existing_tests_before_the_loop() {
    for block in [
        AGENT_BLOCK.to_string(),
        AgentLanguages {
            rust: false,
            python: true,
            ..AgentLanguages::RUST
        }
        .block(),
        AgentLanguages {
            rust: false,
            typescript: true,
            ..AgentLanguages::RUST
        }
        .block(),
    ] {
        let before_loop = block.split("Loop (max").next().unwrap_or("");
        assert!(
            before_loop.contains("on the change first: a test that fails already notices it"),
            "{block}"
        );
    }
    // A mixed project keeps the Rust block, whose step runs only `cargo test`;
    // the preview note names its own tests.
    for mixed in [
        AgentLanguages {
            python: true,
            ..AgentLanguages::RUST
        },
        AgentLanguages {
            typescript: true,
            ..AgentLanguages::RUST
        },
    ] {
        let block = mixed.block();
        let note = block
            .split("Python/TypeScript files here are a preview")
            .nth(1)
            .unwrap_or("");
        assert!(
            note.contains(
                "run the Python/TypeScript tests on the change too: a test that fails already"
            ),
            "{block}"
        );
    }
}
