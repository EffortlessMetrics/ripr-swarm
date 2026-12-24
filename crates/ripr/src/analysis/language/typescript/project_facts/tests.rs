#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::super::tests::{ts_unique_tempdir, ts_write_file};
use super::*;

fn project(root: &Path, files: &[&str]) -> Result<Vec<ProjectFactsV1>, String> {
    let paths = files.iter().map(PathBuf::from).collect::<Vec<_>>();
    project_typescript_facts(root, &paths)
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    ts_write_file(&root.join(path), text)
}

const VITEST: &str =
    r#"{"name":"same","devDependencies":{"vitest":"*"},"type":"module","exports":"./src.ts"}"#;

#[test]
fn projects_concrete_languages_and_only_their_own_runner_candidates() -> Result<(), String> {
    let root = ts_unique_tempdir("node-languages")?;
    write(&root, "package.json", VITEST)?;
    write(&root, "package-lock.json", "{}")?;
    write(&root, "test/lib.test.cjs", "")?;
    let mut files = ["src.ts", "test/lib.test.cjs", "src.ts", "entry.mts"];
    let facts = project(&root, &files)?;
    files.reverse();
    assert_eq!(facts, project(&root, &files)?);
    let [js, ts] = facts.as_slice() else {
        return Err(format!("{facts:?}"));
    };
    assert_eq!((&*js.language, &*ts.language), ("javascript", "typescript"));
    assert_eq!(ts.source_units.len(), 2);
    assert_eq!(ts.source_units[0].role, Role::Production);
    assert!(ts.test_environments.is_empty());
    assert_eq!(js.source_units[0].role, Role::Test);
    let [env] = js.test_environments.as_slice() else {
        return Err(format!("{js:?}"));
    };
    assert_eq!(
        (&*env.runner, &*env.framework, &*env.required_cwd),
        ("npm", "vitest", ".")
    );
    assert!(
        env.limitations
            .iter()
            .any(|s| s.starts_with("candidate_only"))
    );
    assert!(env.config_input_keys.contains("package.json:type:module"));
    assert!(env.config_input_keys.contains("package.json:exports"));
    assert_ne!(js.semantic_digest, ts.semantic_digest);
    Ok(())
}

#[test]
fn manager_inputs_keep_package_workspace_and_config_roots_distinct() -> Result<(), String> {
    for (manager, lock) in [
        ("npm", "package-lock.json"),
        ("pnpm", "pnpm-lock.yaml"),
        ("yarn", "yarn.lock"),
        ("bun", "bun.lock"),
        ("bun", "bun.lockb"),
    ] {
        let root = ts_unique_tempdir("node-workspace")?;
        write(
            &root,
            "workspace/package.json",
            &format!(r#"{{"workspaces":["packages/*"],"packageManager":"{manager}@1"}}"#),
        )?;
        write(&root, "workspace/packages/a/package.json", VITEST)?;
        write(&root, "workspace/packages/a/tests/tsconfig.json", "{}")?;
        let lock_path = format!("workspace/{lock}");
        write(&root, &lock_path, "")?;
        if lock == "bun.lockb" {
            std::fs::write(root.join(&lock_path), [0xff, 0]).map_err(|e| e.to_string())?;
        }
        let facts = project(&root, &["workspace/packages/a/tests/a.spec.ts"])?;
        let record = &facts[0];
        assert_eq!(record.repository_root_cwd, ".");
        let env = &record.test_environments[0];
        assert_eq!(env.package_root, "workspace/packages/a");
        assert_eq!(env.required_cwd, env.package_root);
        assert!(env.config_input_keys.contains("workspace_root:workspace"));
        assert!(
            env.config_input_keys
                .contains(&format!("workspace/package.json:packageManager:{manager}"))
        );
        assert!(
            env.config_input_keys
                .iter()
                .any(|s| s.starts_with(&lock_path))
        );
        assert!(
            env.config_input_keys
                .iter()
                .any(|s| s.starts_with("workspace/packages/a/tests/tsconfig.json:"))
        );
        // Discovery only names a runner for lockfiles at the repository or package root.
        assert_eq!(env.runner, "unknown");
        // The same lock at the package root is a supported runner hint.
        std::fs::rename(
            root.join(&lock_path),
            root.join("workspace/packages/a").join(lock),
        )
        .map_err(|e| e.to_string())?;
        let updated = project(&root, &["workspace/packages/a/tests/a.spec.ts"])?;
        let moved = &updated[0].test_environments[0];
        assert_eq!(moved.runner, manager);
        assert_eq!(moved.required_cwd, env.required_cwd);
        assert_ne!(moved.config_input_keys, env.config_input_keys);
    }
    Ok(())
}

#[test]
fn package_context_changes_do_not_invalidate_same_named_siblings() -> Result<(), String> {
    let root = ts_unique_tempdir("same-name")?;
    for dir in ["a", "b"] {
        write(&root, &format!("{dir}/package.json"), VITEST)?;
        write(&root, &format!("{dir}/yarn.lock"), "one")?;
    }
    let paths = ["a/value.test.js", "b/value.test.js"];
    let mut before = project(&root, &paths)?;
    assert_eq!(before[0].package_ids, ["a", "b"]);
    assert_eq!(before[0].test_environments[0].runner, "yarn");
    for (path, content) in [
        ("a/yarn.lock", "two"),
        ("a/jsconfig.json", "{}"),
        (
            "a/package.json",
            r#"{"name":"same","scripts":{"test":"node --test"}}"#,
        ),
    ] {
        write(&root, path, content)?;
        let after = project(&root, &paths)?;
        assert_ne!(before[0].semantic_digest, after[0].semantic_digest);
        assert_ne!(before[0].source_units[0], after[0].source_units[0]);
        assert_eq!(before[0].source_units[1], after[0].source_units[1]);
        let sibling = |record: &ProjectFactsV1| {
            record
                .test_environments
                .iter()
                .find(|row| row.package_root == "b")
                .cloned()
        };
        assert_eq!(sibling(&before[0]), sibling(&after[0]));
        before = after;
    }
    assert!(
        before[0]
            .test_environments
            .iter()
            .any(|row| row.framework == "node_test" && row.package_root == "a")
    );
    Ok(())
}

#[test]
fn excluded_and_support_files_do_not_supply_test_environments() -> Result<(), String> {
    let root = ts_unique_tempdir("node-roles")?;
    write(&root, "package.json", VITEST)?;
    let expected = [
        ("dist/x.test.ts", Role::Generated),
        ("src/value.generated.ts", Role::Generated),
        ("tests/fixtures/a.test.ts", Role::Fixture),
        ("tests/helpers/setup.ts", Role::TestHelper),
        ("vendor/a.test.ts", Role::Vendor),
        ("vitest.config.ts", Role::Config),
    ];
    for (path, _) in expected {
        write(&root, path, "")?;
    }
    let facts = project(&root, &expected.map(|(path, _)| path))?;
    assert!(facts[0].test_environments.is_empty());
    for (path, role) in expected {
        assert!(
            facts[0]
                .source_units
                .iter()
                .any(|unit| unit.path == path && unit.role == role),
            "{path}"
        );
    }
    Ok(())
}

#[test]
fn missing_and_ambiguous_inputs_cannot_select_a_runner() -> Result<(), String> {
    let root = ts_unique_tempdir("node-uncertain")?;
    let paths = ["test.js"];
    let missing = project(&root, &paths)?;
    assert!(missing[0].package_ids.is_empty());
    assert!(missing[0].test_environments.is_empty());
    assert!(
        missing[0].source_units[0]
            .limitations
            .iter()
            .any(|s| s.ends_with("root_unresolved"))
    );
    write(
        &root,
        "package.json",
        r#"{"dependencies":{"jest":"*","vitest":"*"}}"#,
    )?;
    let ambiguous = project(&root, &paths)?;
    assert!(ambiguous[0].test_environments.is_empty());
    assert!(
        ambiguous[0].source_units[0]
            .limitations
            .iter()
            .any(|s| s.ends_with("runner_ambiguous"))
    );
    write(&root, "package.json", VITEST)?;
    write(&root, "yarn.lock", "")?;
    write(&root, "pnpm-lock.yaml", "")?;
    let managers = project(&root, &paths)?;
    let env = &managers[0].test_environments[0];
    assert_eq!(env.runner, "unknown");
    assert!(
        env.limitations
            .iter()
            .any(|s| s == "package_manager_ambiguous")
    );
    // The refusal names the path in its component spelling, which uses the
    // host separator (`..\\escape.js` on Windows).
    assert_eq!(
        project(&root, &["../escape.js"]),
        Err(format!(
            "invalid project path {:?}. Supply a repository-relative file",
            Path::new("..").join("escape.js")
        ))
    );
    Ok(())
}

#[test]
fn opaque_manifest_and_dependency_only_profile_stay_bounded() -> Result<(), String> {
    let root = ts_unique_tempdir("node-invalid")?;
    write(&root, "package.json", VITEST)?;
    write(&root, "child/package.json", "{")?;
    let facts = project(&root, &["child/user.test.mjs"])?;
    assert!(facts[0].test_environments.is_empty());
    assert_eq!(facts[0].source_units[0].package_id, "child");
    assert!(
        facts[0].source_units[0]
            .limitations
            .iter()
            .any(|s| s.starts_with("invalid_manifest:"))
    );
    write(&root, "child/package.json", VITEST)?;
    let facts = project(&root, &["child/user.test.mjs"])?;
    let env = &facts[0].test_environments[0];
    assert_eq!(env.runner, "unknown");
    assert!(
        env.limitations
            .iter()
            .any(|s| s == "test_script_rejects_file_arg")
    );
    assert!(
        env.limitations
            .iter()
            .any(|s| s.starts_with("candidate_only"))
    );
    Ok(())
}

#[test]
fn languages_share_repository_identity_without_sharing_package_scope() -> Result<(), String> {
    let root = ts_unique_tempdir("node-mixed")?;
    write(&root, "a/package.json", VITEST)?;
    write(&root, "b/package.json", VITEST)?;
    let facts = project(&root, &["a/entry.cts", "b/entry.cjs"])?;
    let [js, ts] = facts.as_slice() else {
        return Err(format!("{facts:?}"));
    };
    assert_eq!(ts.package_ids, ["a"]);
    assert_eq!(js.package_ids, ["b"]);
    assert_eq!(ts.repository_identity, js.repository_identity);
    assert_ne!(ts.config_input_keys, js.config_input_keys);
    Ok(())
}

#[test]
fn a_later_test_can_withhold_the_package_runner() -> Result<(), String> {
    let root = ts_unique_tempdir("node-later-conflict")?;
    write(&root, "package.json", VITEST)?;
    write(&root, "package-lock.json", "{}")?;
    write(&root, "z/yarn.lock", "")?;
    let facts = project(&root, &["a.test.ts", "z/b.test.ts"])?;
    let [env] = facts[0].test_environments.as_slice() else {
        return Err(format!("{facts:?}"));
    };
    assert!(
        env.limitations
            .iter()
            .any(|s| s == "package_manager_ambiguous")
    );
    assert_eq!(env.runner, "unknown");
    Ok(())
}

#[test]
fn repeated_source_spellings_keep_one_identity_in_either_order() -> Result<(), String> {
    let root = ts_unique_tempdir("node-canonical")?;
    write(&root, "dir/a.ts", "")?;
    let canonical = project(&root, &["dir/a.ts"])?;
    assert_eq!(canonical, project(&root, &["dir/./a.ts", "dir/a.ts"])?);
    assert_eq!(canonical, project(&root, &["dir//a.ts", "dir/a.ts"])?);
    Ok(())
}

#[cfg(unix)]
#[test]
fn cannot_discover_a_package_through_a_link() -> Result<(), String> {
    let root = ts_unique_tempdir("node-links")?;
    let outside = ts_unique_tempdir("node-links-target")?;
    write(&outside, "package.json", VITEST)?;
    std::os::unix::fs::symlink(&outside, root.join("alias")).map_err(|e| e.to_string())?;
    assert_eq!(
        project(&root, &["alias/example.test.ts"]),
        Err("cannot inspect project directory for \"alias/example.test.ts\". Supply a real directory".into())
    );
    std::os::unix::fs::symlink(outside.join("package.json"), root.join("package.json"))
        .map_err(|e| e.to_string())?;
    assert_eq!(
        project(&root, &["example.test.ts"]),
        Err("invalid project input package.json. Supply a regular file".into())
    );
    Ok(())
}
