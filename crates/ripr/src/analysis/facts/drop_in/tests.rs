#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;

const KRATE: &str = "pretty_assertions";
const FILE: &str = "src/lib.rs";

/// Two fixtures that read the same clock value still get distinct roots,
/// whatever the host's clock resolution (#16104).
#[test]
fn temp_workspace_roots_stay_distinct_for_one_timestamp() {
    let first = temp_workspace_root("same-label", 1_000);
    let second = temp_workspace_root("same-label", 1_000);
    assert_ne!(first, second);
}

/// The spec's audited-version table is a view of `AUDITED_PRELUDE_VERSIONS`:
/// the code const is the one authority and this test fails on any drift in
/// crate, lock package or version (RIPR-SPEC-0369).
#[test]
fn spec_audited_version_table_matches_the_code_authority() -> Result<(), String> {
    let spec = include_str!(
        "../../../../../../docs/specs/RIPR-SPEC-0369-verus-macro-region-and-verification-prelude-globs.md"
    );
    let mut from_spec: Vec<(String, String, String)> = Vec::new();
    for line in spec.lines().filter(|line| line.starts_with("| `")) {
        let cells = line.split('|').map(str::trim).collect::<Vec<_>>();
        let (Some(glob), Some(audited)) = (cells.get(1), cells.get(2)) else {
            continue;
        };
        let krate = glob
            .trim_matches('`')
            .split("::")
            .next()
            .unwrap_or_default();
        let (lock_name, version) = audited
            .split_once(' ')
            .ok_or_else(|| format!("table cell without a version: {audited}"))?;
        from_spec.push((
            krate.to_string(),
            lock_name.to_string(),
            version.to_string(),
        ));
    }
    let mut from_code: Vec<(String, String, String)> = AUDITED_PRELUDE_VERSIONS
        .iter()
        .flat_map(|(krate, lock, versions)| {
            versions
                .iter()
                .map(move |v| (krate.to_string(), lock.to_string(), v.to_string()))
        })
        .collect();
    from_spec.sort();
    from_code.sort();
    assert!(!from_code.is_empty(), "the audit table must not be empty");
    assert_eq!(
        from_spec, from_code,
        "spec table and code authority drifted"
    );
    Ok(())
}

/// The spec's audited-wrapper table is a view of `AUDITED_WRAPPER_VERSIONS`
/// (RIPR-SPEC-0369): rows whose first cell names a macro (`tokio::select!`).
#[test]
fn spec_wrapper_version_table_matches_the_code_authority() -> Result<(), String> {
    let spec = include_str!(
        "../../../../../../docs/specs/RIPR-SPEC-0369-verus-macro-region-and-verification-prelude-globs.md"
    );
    let mut from_spec: Vec<(String, String, String)> = Vec::new();
    for line in spec.lines().filter(|line| line.starts_with("| ")) {
        let cells = line.split('|').map(str::trim).collect::<Vec<_>>();
        let (Some(wrapper), Some(audited)) = (cells.get(1), cells.get(2)) else {
            continue;
        };
        let Some(wrapper) = wrapper.strip_suffix('!') else {
            continue;
        };
        let krate = wrapper.split("::").next().unwrap_or_default();
        let (lock_name, versions) = audited
            .split_once(' ')
            .ok_or_else(|| format!("table cell without a version: {audited}"))?;
        from_spec.extend(versions.split(", ").map(|version| {
            (
                krate.to_string(),
                lock_name.to_string(),
                version.to_string(),
            )
        }));
    }
    let mut from_code: Vec<(String, String, String)> = AUDITED_WRAPPER_VERSIONS
        .iter()
        .flat_map(|(krate, lock, versions)| {
            versions
                .iter()
                .map(move |v| (krate.to_string(), lock.to_string(), v.to_string()))
        })
        .collect();
    from_spec.sort();
    from_code.sort();
    assert!(
        !from_code.is_empty(),
        "the wrapper audit table must not be empty"
    );
    assert_eq!(
        from_spec, from_code,
        "spec wrapper table and code authority drifted"
    );
    Ok(())
}

/// #14116: `tokio` is trusted as a pass-through root only at an audited
/// locked version, on top of the plain-registry manifest proof.
#[test]
fn tokio_is_verified_only_at_an_audited_locked_version() -> Result<(), String> {
    let lock = |version: &str| {
        format!(
            "version = 3\n\n[[package]]\nname = \"tokio\"\nversion = \"{version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
        )
    };
    let manifest = manifest("[dependencies]\ntokio = { version = \"1\", features = [\"macros\"] }");
    for (label, version, expected) in [
        ("tokio-audited", "1.54.1", true),
        ("tokio-first", "1.0.0", true),
        ("tokio-older", "1.38.0", true),
        ("tokio-last", "1.55.1", true),
        ("tokio-before", "0.2.25", false),
        ("tokio-newer", "1.55.2", false),
    ] {
        let root = temp_workspace(
            label,
            &[("Cargo.toml", &manifest), ("Cargo.lock", &lock(version))],
        )?;
        let verdict = DropInManifests::new(&root).verified(Path::new(FILE), "tokio");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(verdict, expected, "{label}");
    }
    Ok(())
}

/// #16334: the audited locked release must also satisfy every manifest
/// requirement for the crate, direct or inherited through
/// `workspace = true`; a stale lock does not verify.
#[test]
fn an_audited_lock_must_satisfy_the_manifest_requirement() -> Result<(), String> {
    let lock = "version = 3\n\n[[package]]\nname = \"tokio\"\nversion = \"1.54.1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
    let workspace = |requirement: &str| {
        format!(
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[workspace]\n[workspace.dependencies]\ntokio = \"{requirement}\"\n\n[dependencies]\ntokio = {{ workspace = true, features = [\"macros\"] }}\n"
        )
    };
    for (label, manifest, expected) in [
        (
            "req-exact",
            manifest("[dependencies]\ntokio = \"=1.54.1\""),
            true,
        ),
        (
            "req-range",
            manifest("[dependencies]\ntokio = \">=1.50, <1.55\""),
            true,
        ),
        (
            "req-no-version",
            manifest("[dependencies]\ntokio = { features = [\"macros\"] }"),
            true,
        ),
        (
            "req-stale-exact",
            manifest("[dependencies]\ntokio = \"=1.54.0\""),
            false,
        ),
        (
            "req-stale-floor",
            manifest("[dependencies]\ntokio = { version = \"1.55\" }"),
            false,
        ),
        (
            "req-unparsable",
            manifest("[dependencies]\ntokio = \"latest\""),
            false,
        ),
        // #17169: valid TOML, invalid Cargo requirement.
        (
            "req-empty-pre",
            manifest("[dependencies]\ntokio = \"=1.54.1-\""),
            false,
        ),
        (
            "req-empty-build",
            manifest("[dependencies]\ntokio = \"=1.54.1+\""),
            false,
        ),
        (
            "req-non-string",
            manifest("[dependencies]\ntokio = { version = 1 }"),
            false,
        ),
        // Every declaration counts: a dev-dependency that excludes the lock
        // is as stale as a normal one.
        (
            "req-second-table",
            manifest("[dependencies]\ntokio = \"1\"\n\n[dev-dependencies]\ntokio = \"=1.54.0\""),
            false,
        ),
        ("req-workspace", workspace("1.54"), true),
        ("req-workspace-stale", workspace("=1.54.0"), false),
    ] {
        let root = temp_workspace(label, &[("Cargo.toml", &manifest), ("Cargo.lock", lock)])?;
        let verdict = DropInManifests::new(&root).verified(Path::new(FILE), "tokio");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(verdict, expected, "{label}");
    }
    Ok(())
}

fn verified(label: &str, files: &[(&str, &str)], file: &str) -> Result<bool, String> {
    let root = temp_workspace(label, files)?;
    let verdict = DropInManifests::new(&root).verified(Path::new(file), KRATE);
    // Relative and root-joined spellings of one file agree.
    let joined = DropInManifests::new(&root).verified(&root.join(file), KRATE);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(verdict, joined, "{label}");
    Ok(verdict)
}

#[test]
fn a_nested_workspace_is_judged_by_its_own_lockfile() -> Result<(), String> {
    let lock = |version: &str| {
        format!(
            "version = 3\n\n[[package]]\nname = \"vstd\"\nversion = \"{version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
        )
    };
    let dependent = "[package]\nname = \"inner\"\nversion = \"0.1.0\"\n\n[workspace]\n\n[dependencies]\nvstd = \"=0.0.0-2026-10-25-0158\"\n";
    let audited = lock("0.0.0-2026-10-25-0158");
    let unaudited = lock("9.9.9");
    for (label, outer, inner, expected) in [
        // The inner lock decides: audited inner beats unaudited outer, and the reverse.
        ("inner-audited", &unaudited, &audited, true),
        ("inner-unaudited", &audited, &unaudited, false),
    ] {
        let root = temp_workspace(
            label,
            &[
                ("Cargo.lock", outer),
                ("inner/Cargo.toml", dependent),
                ("inner/Cargo.lock", inner),
            ],
        )?;
        let verdict = DropInManifests::new(&root).verified(Path::new("inner/src/lib.rs"), "vstd");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(verdict, expected, "{label}");
    }
    Ok(())
}

fn manifest(dependencies: &str) -> String {
    format!("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n{dependencies}\n")
}

#[test]
fn a_plain_registry_requirement_is_verified() -> Result<(), String> {
    for dependencies in [
        "[dev-dependencies]\npretty_assertions = \"1\"",
        "[dev-dependencies]\npretty_assertions = { version = \"1\", default-features = false }",
        "[dependencies]\npretty_assertions = { version = \"1\", optional = true }",
        "[target.'cfg(unix)'.dev-dependencies]\npretty_assertions = \"1\"",
    ] {
        assert!(
            verified("plain", &[("Cargo.toml", &manifest(dependencies))], FILE)?,
            "{dependencies}"
        );
    }
    Ok(())
}

#[test]
fn a_crate_name_cargo_may_bind_elsewhere_is_unverified() -> Result<(), String> {
    for dependencies in [
        // Not declared at all, or declared under another source.
        "[dev-dependencies]\nsimilar = \"2\"",
        "[dev-dependencies]\npretty_assertions = { package = \"fake-assertions\", version = \"1\" }",
        "[dev-dependencies]\npretty-assertions = { package = \"fake-assertions\", version = \"1\" }",
        "[dev-dependencies]\npretty_assertions = { path = \"../fake\" }",
        "[dev-dependencies]\npretty_assertions = { git = \"https://example.invalid/fake\" }",
        "[dev-dependencies]\npretty_assertions = { version = \"1\", registry = \"internal\" }",
        "[dev-dependencies]\npretty_assertions = \"1\"\n[target.'cfg(unix)'.dev-dependencies]\npretty_assertions = { path = \"../fake\" }",
        "[dev-dependencies]\npretty_assertions = \"1\"\n[patch.crates-io]\npretty_assertions = { path = \"../fake\" }",
        "[dev-dependencies]\npretty_assertions = \"1\"\n[replace]\n\"pretty_assertions:1.4.0\" = { path = \"../fake\" }",
        "[dev-dependencies]\npretty_assertions = { workspace = true }",
        // Cargo matches a patch on its `package`, whatever the key.
        "[dev-dependencies]\npretty_assertions = \"1\"\n[patch.crates-io]\nanything = { path = \"fake\", package = \"pretty_assertions\" }",
        // Package-ID-spec `[replace]` keys.
        "[dev-dependencies]\npretty_assertions = \"1\"\n[replace]\n\"pretty_assertions@1.4.1\" = { path = \"fake\" }",
        "[dev-dependencies]\npretty_assertions = \"1\"\n[replace]\n\"https://github.com/rust-lang/crates.io-index#pretty_assertions@1.4.1\" = { path = \"fake\" }",
    ] {
        assert!(
            !verified("aliased", &[("Cargo.toml", &manifest(dependencies))], FILE)?,
            "{dependencies}"
        );
    }
    assert!(!verified("unparsed", &[("Cargo.toml", "[package")], FILE)?);
    assert!(!verified("no-manifest", &[], FILE)?);
    Ok(())
}

#[test]
fn a_member_reads_its_own_manifest_and_the_workspace_above_it() -> Result<(), String> {
    let member = "crates/a/src/lib.rs";
    let plain_member = manifest("[dev-dependencies]\npretty_assertions = { workspace = true }");
    let workspace = |dependency: &str| {
        format!("[workspace]\nmembers = [\"crates/a\"]\n\n[workspace.dependencies]\n{dependency}\n")
    };
    assert!(verified(
        "inherited",
        &[
            ("Cargo.toml", &workspace("pretty_assertions = \"1\"")),
            ("crates/a/Cargo.toml", &plain_member),
        ],
        member,
    )?);
    assert!(!verified(
        "inherited-alias",
        &[
            (
                "Cargo.toml",
                &workspace("pretty_assertions = { package = \"fake\", version = \"1\" }"),
            ),
            ("crates/a/Cargo.toml", &plain_member),
        ],
        member,
    )?);
    // The root declares it plainly, but the member's own manifest decides.
    assert!(!verified(
        "member-alias",
        &[
            (
                "Cargo.toml",
                &manifest("[dev-dependencies]\npretty_assertions = \"1\"")
            ),
            (
                "crates/a/Cargo.toml",
                &manifest("[dev-dependencies]\npretty_assertions = { path = \"../fake\" }"),
            ),
        ],
        member,
    )?);
    // A root patch applies to every member.
    assert!(!verified(
        "root-patch",
        &[
            (
                "Cargo.toml",
                &format!(
                    "{}\n[patch.crates-io]\npretty-assertions = {{ path = \"fake\" }}\n",
                    workspace("pretty_assertions = \"1\"")
                ),
            ),
            ("crates/a/Cargo.toml", &plain_member),
        ],
        member,
    )?);
    // `package.workspace` names a workspace off the ancestor chain.
    assert!(!verified(
        "foreign-workspace",
        &[
            ("Cargo.toml", &workspace("pretty_assertions = \"1\"")),
            (
                "crates/a/Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nworkspace = \"../../ws2\"\n\n[dev-dependencies]\npretty_assertions = { workspace = true }\n",
            ),
        ],
        member,
    )?);
    // A `paths` override substitutes a same-named package unnamed.
    assert!(!verified(
        "config-paths",
        &[
            (
                "Cargo.toml",
                &manifest("[dev-dependencies]\npretty_assertions = \"1\"")
            ),
            (".cargo/config.toml", "paths = [\"vendorx\"]\n"),
        ],
        FILE,
    )?);
    // An unrelated config setting leaves the verdict alone.
    assert!(verified(
        "config-unrelated",
        &[
            (
                "Cargo.toml",
                &manifest("[dev-dependencies]\npretty_assertions = \"1\"")
            ),
            (".cargo/config.toml", "[build]\njobs = 2\n"),
        ],
        FILE,
    )?);
    assert!(!verified(
        "config-patch",
        &[
            (
                "Cargo.toml",
                &manifest("[dev-dependencies]\npretty_assertions = \"1\"")
            ),
            (
                ".cargo/config.toml",
                "[patch.crates-io]\npretty_assertions = { path = \"fake\" }\n",
            ),
        ],
        FILE,
    )?);
    Ok(())
}

#[test]
fn a_file_outside_the_root_is_unverified() -> Result<(), String> {
    let root = temp_workspace(
        "outside",
        &[(
            "Cargo.toml",
            &manifest("[dev-dependencies]\npretty_assertions = \"1\""),
        )],
    )?;
    let outside = std::env::temp_dir().join("elsewhere/src/lib.rs");
    let verdict = DropInManifests::new(&root).verified(&outside, KRATE);
    let unrooted = DropInManifests::default().verified(Path::new(FILE), KRATE);
    let _ = std::fs::remove_dir_all(&root);
    assert!(!verdict);
    assert!(!unrooted);
    Ok(())
}

#[test]
fn standard_roots_require_closed_manifest_and_fresh_index() -> Result<(), String> {
    for (extra, admitted) in [
        ("", true),
        (
            "[dependencies]\nstd={package='alternate',path='alias'}",
            false,
        ),
        ("[target.'cfg(unix)'.dependencies]\ncore='1'", false),
        ("[workspace.dependencies]\nstd='1'", false),
        ("dependencies='opaque'", false),
        ("[lib]\nname=17", false),
        ("target='opaque'", false),
        ("workspace='opaque'", false),
    ] {
        let text = if !extra.is_empty() && !extra.starts_with('[') {
            format!("{extra}\n{}", manifest(""))
        } else {
            manifest(extra)
        };
        let root = temp_workspace("standard-root", &[("Cargo.toml", &text)])?;
        let subject = if extra.contains("core=") {
            "core"
        } else {
            "std"
        };
        assert_eq!(
            DropInManifests::new(&root).unbound_standard_root(Path::new(FILE), subject),
            admitted,
            "{extra}"
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    }
    let root = temp_workspace("standard-currentness", &[("Cargo.toml", &manifest(""))])?;
    let first = DropInManifests::new(&root);
    assert!(first.unbound_standard_root(Path::new(FILE), "std"));
    std::fs::write(root.join("Cargo.toml"), manifest("[dependencies]\nstd='1'"))
        .map_err(|error| error.to_string())?;
    assert!(
        first.unbound_standard_root(Path::new(FILE), "std"),
        "same index snapshot cache"
    );
    assert!(
        !DropInManifests::new(&root).unbound_standard_root(Path::new(FILE), "std"),
        "new index declaration invalidation"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

/// #5040: only a `package =` rename of the harness name to another package is
/// evidence against it; every ordinary declaration of the real crate is not.
#[test]
fn harness_rebinding_reads_renames_and_keeps_ordinary_declarations() -> Result<(), String> {
    let package = "[package]\nname = \"owner\"\nversion = \"0.1.0\"\n";
    let other = || Some(HarnessRebinding::OtherPackage("fake".into()));
    for (label, krate, body, expected) in [
        ("string", "tokio", "[dependencies]\ntokio = \"1\"\n", None),
        (
            "table",
            "tokio",
            "[dependencies]\ntokio = { version = \"1\", features = [\"rt\"] }\n",
            None,
        ),
        (
            "same package spelled out",
            "async_std",
            "[dev-dependencies]\nasync_std = { package = \"async-std\", version = \"1\" }\n",
            None,
        ),
        (
            "dev-dependencies",
            "tokio",
            "[dev-dependencies]\ntokio = \"1\"\n",
            None,
        ),
        (
            "target dev-dependencies",
            "tokio",
            "[target.'cfg(unix)'.dev-dependencies]\ntokio = \"1\"\n",
            None,
        ),
        (
            "workspace inherited",
            "tokio",
            "[dependencies]\ntokio.workspace = true\n\n[workspace.dependencies]\ntokio = \"1\"\n",
            None,
        ),
        (
            "inherited without a workspace in reach",
            "tokio",
            "[dependencies]\ntokio.workspace = true\n",
            None,
        ),
        (
            "path source keeps the package name",
            "tokio",
            "[dependencies]\ntokio = { path = \"../tokio\" }\n",
            None,
        ),
        ("undeclared", "tokio", "", None),
        (
            "build dependencies never reach a test",
            "tokio",
            "[build-dependencies]\ntokio = { package = \"fake\", version = \"1\" }\n",
            None,
        ),
        (
            "another name renamed to the harness",
            "tokio",
            "[dependencies]\nrt = { package = \"tokio\", version = \"1\" }\n",
            None,
        ),
        (
            "renamed",
            "tokio",
            "[dependencies]\ntokio = { package = \"fake\", version = \"1\" }\n",
            other(),
        ),
        (
            "renamed actix",
            "actix_rt",
            "[dev-dependencies]\nactix-rt = { package = \"fake\", version = \"1\" }\n",
            other(),
        ),
        (
            "renamed for one target",
            "tokio",
            "[target.'cfg(windows)'.dev-dependencies]\ntokio = { package = \"fake\", version = \"1\" }\n",
            other(),
        ),
        (
            "renamed in the workspace",
            "tokio",
            "[dependencies]\ntokio.workspace = true\n\n[workspace.dependencies]\ntokio = { package = \"fake\", version = \"1\" }\n",
            other(),
        ),
        (
            "unreadable manifest",
            "tokio",
            "[dependencies\n",
            Some(HarnessRebinding::UnreadManifest),
        ),
    ] {
        let manifest = format!("{package}{body}");
        let root = temp_workspace("harness-rebinding", &[("Cargo.toml", &manifest)])?;
        let verdict = DropInManifests::new(&root).harness_rebinding(Path::new(FILE), krate);
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        assert_eq!(verdict, expected, "{label}");
    }
    Ok(())
}

/// #5040: one analysis reads a directory's manifest chain once per harness
/// name; a new index reads it again.
#[test]
fn harness_rebinding_is_kept_per_directory_for_one_analysis() -> Result<(), String> {
    let manifest = "[package]\nname = \"owner\"\nversion = \"0.1.0\"\n\
                    [dependencies]\ntokio = { package = \"fake\", version = \"1\" }\n";
    let root = temp_workspace("harness-rebinding-kept", &[("Cargo.toml", manifest)])?;
    let authority = DropInManifests::new(&root);
    let first = authority.harness_rebinding(Path::new(FILE), "tokio");
    std::fs::remove_file(root.join("Cargo.toml")).map_err(|error| error.to_string())?;
    let kept = authority.harness_rebinding(Path::new(FILE), "tokio");
    let fresh = DropInManifests::new(&root).harness_rebinding(Path::new(FILE), "tokio");
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(first, Some(HarnessRebinding::OtherPackage("fake".into())));
    assert_eq!(
        kept, first,
        "the same analysis does not read the manifest again"
    );
    assert_eq!(
        fresh, None,
        "a new index reads the manifests as they are now"
    );
    Ok(())
}
