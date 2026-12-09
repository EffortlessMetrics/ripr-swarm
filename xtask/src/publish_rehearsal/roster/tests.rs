use super::*;
use serde_json::json;

#[test]
fn real_cargo_roster_keeps_all_publishable_members_and_exact_manifests() -> Result<(), String> {
    let fixture = test_fixture::Fixture::new()?;
    let roster = capture(&fixture.source, &fixture.stage)?;
    assert_eq!(
        roster
            .packages
            .iter()
            .map(|package| package.name.as_str())
            .collect::<Vec<_>>(),
        ["protocol-wire", "release-demo"]
    );
    assert_eq!(roster.packages[1].requires, ["protocol-wire"]);
    assert_eq!(roster.packages[0].version, "0.7.3");
    let source_manifest = fixture.source.join("internal/dev/Cargo.toml");
    let original = std::fs::read(&source_manifest).map_err(|error| error.to_string())?;
    std::fs::write(
        &source_manifest,
        b"[package]\nname='private-dev'\nversion='0.2.0'\n",
    )
    .map_err(|error| error.to_string())?;
    let error = capture(&fixture.source, &fixture.stage)
        .err()
        .unwrap_or_default();
    assert!(error.contains("exact committed bytes"), "{error}");
    std::fs::write(&source_manifest, original).map_err(|error| error.to_string())?;
    assert_eq!(
        capture(&fixture.source, &fixture.stage)?.packages,
        roster.packages
    );
    // Cargo's no-deps projection preserves the declared Git origin without
    // fetching it. The same name/version is not this workspace member.
    let facade = "apps/demo/Cargo.toml";
    let original =
        std::fs::read_to_string(fixture.source.join(facade)).map_err(|error| error.to_string())?;
    let foreign = original.replace(
        "path='../../parts/wire'",
        "git='https://example.invalid/foreign/protocol-wire'",
    );
    assert_ne!(foreign, original);
    // Run the stage's resets as a host with Git for Windows' default
    // `core.autocrlf=true` would (`GIT_CONFIG_GLOBAL`, git 2.32+). Without the stage's
    // own `core.autocrlf=false` that reset rewrites the changed manifest with CRLF, and
    // the roster refuses those bytes instead of the foreign origin (#17052).
    let host = fixture.root.join("autocrlf-host.gitconfig");
    std::fs::write(&host, b"[core]\n\tautocrlf = true\n").map_err(|error| error.to_string())?;
    let host = [(
        "GIT_CONFIG_GLOBAL",
        host.to_str().ok_or("fixture root is not UTF-8")?,
    )];
    commit_manifest(&fixture, facade, foreign.as_bytes(), &host)?;
    let error = capture(&fixture.source, &fixture.stage)
        .err()
        .unwrap_or_default();
    assert!(error.contains("bound to its workspace origin"), "{error}");
    commit_manifest(&fixture, facade, original.as_bytes(), &host)?;
    assert_eq!(
        capture(&fixture.source, &fixture.stage)?.packages,
        roster.packages
    );
    Ok(())
}

fn commit_manifest(
    fixture: &test_fixture::Fixture,
    path: &str,
    bytes: &[u8],
    stage_environment: &[(&str, &str)],
) -> Result<(), String> {
    std::fs::write(fixture.source.join(path), bytes).map_err(|error| error.to_string())?;
    git_bytes(&fixture.source, &["add", "--", path])?;
    git_bytes(
        &fixture.source,
        &[
            "-c",
            "user.name=retained-fixture",
            "-c",
            "user.email=retained-fixture@example.invalid",
            "commit",
            "-q",
            "--no-gpg-sign",
            "-m",
            "change dependency origin",
        ],
    )?;
    let sha = git_text(&fixture.source, &["rev-parse", "--verify", "HEAD"])?;
    git_bytes_with(
        &fixture.stage,
        &["reset", "--hard", &sha],
        stage_environment,
    )?;
    Ok(())
}

fn fixture_metadata() -> serde_json::Value {
    json!({
        "version": 1, "workspace_root": "/stage", "resolve": null,
        "workspace_members": ["support-id", "facade-id", "private-id"],
        "packages": [
            {"id":"facade-id", "name":"facade", "version":"1.0.0", "manifest_path":"/stage/app/Cargo.toml", "source":null, "publish":null,
             "dependencies":[{"name":"support", "req":"=1.0.0", "source":null, "path":"/stage/support", "kind":null, "optional":false, "target":null, "registry":null}]},
            {"id":"private-id", "name":"private", "version":"1.0.0", "manifest_path":"/stage/private/Cargo.toml", "source":null, "publish":[], "dependencies":[]},
            {"id":"support-id", "name":"support", "version":"1.0.0", "manifest_path":"/stage/support/Cargo.toml", "source":null, "publish":null, "dependencies":[]}
        ]
    })
}

fn project_fixture(value: serde_json::Value) -> Result<PackageRoster, String> {
    project(
        serde_json::from_value(value).map_err(|error| error.to_string())?,
        Path::new("/stage"),
        "1".repeat(40),
        "2".repeat(40),
        |path| Ok(path.as_bytes().to_vec()),
    )
}

#[test]
fn roster_refuses_omitted_origins_cycles_and_unsupported_first_party_edges() -> Result<(), String> {
    let valid = fixture_metadata();
    assert_eq!(
        project_fixture(valid.clone())?
            .packages
            .iter()
            .map(|node| node.name.as_str())
            .collect::<Vec<_>>(),
        ["support", "facade"]
    );
    for (path, replacement, expected) in [
        (
            "/workspace_members",
            json!(["facade-id", "private-id"]),
            "missing, duplicated or non-workspace",
        ),
        (
            "/packages/0/dependencies/0/name",
            json!("omitted-support"),
            "outside the complete workspace roster",
        ),
        (
            "/packages/0/dependencies/0/path",
            json!("/foreign/support"),
            "bound to its workspace origin",
        ),
        (
            "/packages/0/dependencies/0/path",
            json!(null),
            "bound to its workspace origin",
        ),
        (
            "/packages/0/dependencies/0/req",
            json!("^1.0.0"),
            "first-party edge must be exact",
        ),
        (
            "/packages/0/dependencies/0/optional",
            json!(true),
            "unconditional",
        ),
        (
            "/packages/0/dependencies/0/target",
            json!("cfg(windows)"),
            "unconditional",
        ),
        (
            "/packages/0/dependencies/0/kind",
            json!("build"),
            "first-party edge",
        ),
        ("/packages/2/publish", json!([]), "publishable"),
        (
            "/packages/2/manifest_path",
            json!("/outside/Cargo.toml"),
            "outside its admitted root",
        ),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(path).ok_or("control pointer missing")? = replacement;
        let error = project_fixture(changed).err().unwrap_or_default();
        assert!(error.contains(expected), "{path}: {error}");
    }
    for source in [
        "git+https://example.invalid/foreign/support",
        "registry+https://github.com/rust-lang/crates.io-index",
        "sparse+https://example.invalid/index",
    ] {
        let mut foreign = valid.clone();
        foreign["packages"][0]["dependencies"][0]["path"] = json!(null);
        foreign["packages"][0]["dependencies"][0]["source"] = json!(source);
        let error = project_fixture(foreign).err().unwrap_or_default();
        assert!(
            error.contains("bound to its workspace origin"),
            "{source}: {error}"
        );
    }
    let mut cyclic = valid.clone();
    cyclic["packages"][2]["dependencies"] = json!([{"name":"facade", "req":"=1.0.0", "source":null, "path":"/stage/app", "kind":null, "optional":false, "target":null, "registry":null}]);
    assert!(
        project_fixture(cyclic)
            .err()
            .unwrap_or_default()
            .contains("cycle")
    );
    assert_eq!(project_fixture(valid)?.packages.len(), 2);
    Ok(())
}
