use super::*;
const INPUT: &str = r#"package p_test
import "testing"
func TestPrice(t *testing.T) {
 t.Run("outer case",func(child *testing.T) {
    child.Run("x.[a]+",func(*testing.T){})
 })
}
func TestComputed(t *testing.T){
 t.Run("scope",func(child *testing.T){child.Run(name(),func(*testing.T){})})
}
func TestAbsent(t *testing.T){
 t.Run("parent",func(child *testing.T){if false {child.Run(name()+"-absent",func(*testing.T){})}})
}
func name() string{return "runtime"}
"#;

fn files() -> BTreeMap<String, Vec<u8>> {
    [
        ("go.work", "go 1.26\nuse ./app\n"),
        ("go.mod", "module example.org/outer\ngo 1.26\n"),
        ("outer.go", "package outer\n"),
        (
            "app/go.mod",
            "module example.org/app\ngo 1.26\ntoolchain go1.27.5\n",
        ),
        ("app/lib/p.go", "package p\n"),
        ("app/lib/p_test.go", INPUT),
        ("app/lib/inactive_windows.go", "package other\n"),
    ]
    .into_iter()
    .map(|(p, s)| (p.to_owned(), s.as_bytes().to_vec()))
    .collect()
}
fn target(os: &str) -> GoBuildContext {
    GoBuildContext {
        goos: os.into(),
        goarch: "amd64".into(),
        tags: ["feature".to_owned()].into_iter().collect(),
    }
}
fn offset(needle: &str) -> usize {
    INPUT.find(needle).unwrap_or(usize::MAX)
}
fn request(context: &GoBuildContext, focus: GoTestFocus) -> GoCommandRequest<'_> {
    GoCommandRequest {
        file: "app/lib/p_test.go",
        observed: INPUT.as_bytes(),
        workspace: Workspace::RootFile,
        context,
        focus,
    }
}

#[test]
fn workspace_external_test_uses_exact_native_components_and_cache_bypass() -> Result<(), String> {
    let context = target("linux");
    let temp = std::env::temp_dir().join("checkout Ω with spaces");
    let root = temp.as_path();
    let focus = GoTestFocus::Subtest {
        test: offset("func TestPrice"),
        call: offset("child.Run(\"x"),
    };
    let result = from_snapshot(
        root,
        &files(),
        request(&context, focus),
        CommandPlatform::Linux,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(result.command.program, "go");
    assert_eq!(
        result.command.args,
        [
            "test",
            "-json",
            "-count=1",
            "-tags=feature",
            "./lib",
            "-run",
            r"^TestPrice\z/^outer_case\z/^x\.\[a\]\+\z"
        ]
    );
    assert_eq!(result.command.cwd, "app");
    assert!(result.requires_parent_execution);
    assert_eq!(result.command.execution_mode, CommandExecutionMode::Direct);
    assert_eq!(result.retrieval, GoTestRetrieval::Exact);
    assert_eq!(result.components, ["TestPrice", "outer_case", "x.[a]+"]);
    assert!(
        result
            .command
            .env_set
            .iter()
            .any(|v| v.name == "GOWORK" && Path::new(&v.value) == root.join("go.work"))
    );
    assert!(
        result
            .command
            .env_set
            .iter()
            .any(|v| v.name == "GOFLAGS" && v.value.is_empty())
    );
    assert_eq!(result.module_go_version.as_deref(), Some("1.26"));
    assert_eq!(result.suggested_toolchain.as_deref(), Some("go1.27.5"));
    assert_eq!(result.workspace_go_version.as_deref(), Some("1.26"));
    assert!(result.command.validate().is_ok());
    let moved = from_snapshot(
        &std::env::temp_dir().join("relocated"),
        &files(),
        request(&context, focus),
        CommandPlatform::Linux,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(result.command.command_id, moved.command.command_id);
    Ok(())
}
#[test]
fn computed_child_keeps_nearest_parent_route_and_distinct_source_request() -> Result<(), String> {
    let context = target("linux");
    let temp = std::env::temp_dir();
    let root = temp.as_path();
    let test = offset("func TestComputed");
    let call = offset("child.Run(name");
    let files = files();
    let route = |focus| {
        from_snapshot(
            root,
            &files,
            request(&context, focus),
            CommandPlatform::Linux,
        )
        .map_err(|e| format!("{e:?}"))
    };
    let child = route(GoTestFocus::Subtest { test, call })?;
    let parent = route(GoTestFocus::Subtest {
        test,
        call: offset("t.Run(\"scope"),
    })?;
    assert_eq!(child.retrieval, GoTestRetrieval::Parent("computed_name"));
    assert_eq!(child.components, ["TestComputed", "scope"]);
    assert_eq!(parent.retrieval, GoTestRetrieval::Exact);
    assert_eq!(child.command.args, parent.command.args);
    assert_ne!(child.command.command_id, parent.command.command_id);
    assert!(!child.command.display.contains("runtime"));
    assert!(matches!(child.requested,GoTestFocus::Subtest{call:actual,..} if actual==call));
    let package = route(GoTestFocus::Package)?;
    assert_eq!(package.retrieval, GoTestRetrieval::Package);
    assert!(package.components.is_empty());
    assert!(
        package
            .command
            .args
            .iter()
            .all(|s| s != "-run" && s != "./...")
    );
    Ok(())
}

#[test]
fn refuses_stale_occurrences_unsupported_packages_and_foreign_targets() -> Result<(), String> {
    let temp = std::env::temp_dir();
    let root = temp.as_path();
    let mut files = files();
    let context = target("linux");
    let mut stale = request(&context, GoTestFocus::Package);
    stale.observed = b"older";
    assert!(matches!(
        from_snapshot(root, &files, stale, CommandPlatform::Linux),
        Err(GoCommandLimit::StaleSource)
    ));
    assert!(matches!(
        from_snapshot(
            root,
            &files,
            request(&context, GoTestFocus::Test(0)),
            CommandPlatform::Linux
        ),
        Err(GoCommandLimit::UnknownSubject)
    ));
    files.insert("go.work".into(), b"go 1.26\nuse .\n".to_vec());
    assert!(matches!(
        from_snapshot(
            root,
            &files,
            request(&context, GoTestFocus::Package),
            CommandPlatform::Linux
        ),
        Err(GoCommandLimit::Selection(SelectionError::Workspace))
    ));
    let mut standalone = request(&context, GoTestFocus::Package);
    standalone.workspace = Workspace::Off;
    let result = from_snapshot(root, &files, standalone, CommandPlatform::Linux)
        .map_err(|e| format!("{e:?}"))?;
    assert!(
        result
            .command
            .env_set
            .iter()
            .any(|v| v.name == "GOWORK" && v.value == "off")
    );
    assert!(native_platform(&target("plan9")).is_none());
    assert!(native_platform(&target("windows")).is_none());
    Ok(())
}

#[test]
fn duplicate_test_names_fall_back_to_one_literal_package() -> Result<(), String> {
    let mut files = files();
    files.insert(
        "app/lib/internal_test.go".into(),
        b"package p\nimport \"testing\"\nfunc TestPrice(*testing.T){}\n".to_vec(),
    );
    let context = target("linux");
    let result = from_snapshot(
        &std::env::temp_dir(),
        &files,
        request(&context, GoTestFocus::Test(offset("func TestPrice"))),
        CommandPlatform::Linux,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(result.retrieval, GoTestRetrieval::PackageFallback);
    assert!(!result.command.args.iter().any(|s| s == "-run"));
    Ok(())
}

#[cfg(not(unix))]
#[test]
fn public_command_requires_a_bounded_worktree_reader() {
    let context = target("windows");
    for focus in [
        GoTestFocus::Package,
        GoTestFocus::Test(offset("func TestPrice")),
    ] {
        assert!(matches!(
            focused_test_command(Path::new("."), request(&context, focus)),
            Err(GoCommandLimit::UnsupportedPlatform)
        ));
    }
}

#[cfg(unix)]
#[test]
fn worktree_entry_returns_an_inspectable_command_for_observed_bytes()
-> Result<(), Box<dyn std::error::Error>> {
    let repo = tempfile::tempdir()?;
    let root = repo.path().join("Ω and spaces");
    std::fs::create_dir_all(root.join("app/lib"))?;
    for (p, bytes) in files() {
        std::fs::write(root.join(p), bytes)?;
    }
    let mut context = target(if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    });
    context.goarch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "amd64"
    }
    .into();
    if native_platform(&context).is_none() {
        return Ok(());
    }
    let r = focused_test_command(
        &root,
        request(&context, GoTestFocus::Test(offset("func TestPrice"))),
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(r.command.cwd, "app");
    assert_eq!(
        r.command.args.last().map(String::as_str),
        Some(r"^TestPrice\z")
    );
    Ok(())
}

#[test]
fn display_round_trips_for_both_platforms_without_reparsing_for_execution() -> Result<(), String> {
    let files = files();
    let context = target("linux");
    let focus = GoTestFocus::Subtest {
        test: offset("func TestPrice"),
        call: offset("child.Run(\"x"),
    };
    for (platform, windows) in [
        (CommandPlatform::Linux, false),
        (CommandPlatform::Windows, true),
    ] {
        let result = from_snapshot(
            &std::env::temp_dir().join("C drive Ω"),
            &files,
            request(&context, focus),
            platform,
        )
        .map_err(|e| format!("{e:?}"))?;
        let mut expected = vec![result.command.program.clone()];
        expected.extend(result.command.args);
        assert_eq!(
            crate::agent::command_specs::shell_words_for(&result.command.display, windows),
            Some(expected)
        );
    }
    Ok(())
}

#[test]
fn nonportable_package_directory_cannot_fall_back_to_a_repository_wide_command() {
    let mut files = files();
    files.insert("app/Ω and spaces/p.go".into(), b"package p\n".to_vec());
    files.insert(
        "app/Ω and spaces/p_test.go".into(),
        INPUT.as_bytes().to_vec(),
    );
    let context = target("linux");
    let mut wanted = request(&context, GoTestFocus::Package);
    wanted.file = "app/Ω and spaces/p_test.go";
    assert!(matches!(
        from_snapshot(
            &std::env::temp_dir(),
            &files,
            wanted,
            CommandPlatform::Linux
        ),
        Err(GoCommandLimit::UnknownSubject)
    ));
}

#[test]
fn standalone_module_root_can_hold_spaces_and_unicode() -> Result<(), String> {
    let files = files()
        .into_iter()
        .map(|(path, bytes)| (path.replace("app/", "nested Ω/"), bytes))
        .collect();
    let context = target("linux");
    let mut req = request(&context, GoTestFocus::Test(offset("func TestPrice")));
    req.file = "nested Ω/lib/p_test.go";
    req.workspace = Workspace::Off;
    let plan = from_snapshot(&std::env::temp_dir(), &files, req, CommandPlatform::Linux)
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(plan.command.cwd, "nested Ω");
    assert!(plan.command.args.iter().any(|arg| arg == "./lib"));
    assert_eq!(plan.workspace_go_version, None);
    Ok(())
}

#[test]
fn inactive_computed_child_has_no_exact_event_identity_even_when_its_parent_can_pass()
-> Result<(), String> {
    let context = target("linux");
    let call = offset("child.Run(name()+");
    let focus = GoTestFocus::Subtest {
        test: offset("func TestAbsent"),
        call,
    };
    let plan = from_snapshot(
        &std::env::temp_dir(),
        &files(),
        request(&context, focus),
        CommandPlatform::Linux,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(plan.retrieval, GoTestRetrieval::Parent("computed_name"));
    assert_eq!(plan.components, ["TestAbsent", "parent"]);
    assert!(plan.requires_parent_execution);
    assert!(
        matches!(plan.requested,GoTestFocus::Subtest{call:source_call,..} if source_call==call)
    );
    assert!(!plan.command.display.contains("absent"));
    Ok(())
}
