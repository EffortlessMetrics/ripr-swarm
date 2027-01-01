//! Public-API acceptance for #20462: `#[cfg(feature = "x")]` on the changed
//! function, with `x` in the package's default features, is compiled by a
//! plain `cargo test`. An exact pin on its changed tail gets the credit the
//! ungated function earns.
//!
//! Controls that keep the withheld credit: a feature outside the default
//! set, no feature table, a `cfg_attr`, a gate that also needs an undecided
//! target or `test`, the default-off twin, and an assertion whose input does
//! not separate the two versions.
//!
//! #21894 cross-crate fixtures include a normal app `src/lib.rs` so the
//! discriminator reproduces main's false `exposed` on defaults-off edges;
//! workspace-wide feature unification can mask that case without it.

use ripr::ExposureClass;
use ripr::{CheckInput, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-default-feature-owner-gate-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in files {
            let full = root.join(path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {path} directory failed: {error}"))?;
            }
            std::fs::write(&full, text).map_err(|error| format!("write {path} failed: {error}"))?;
        }
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const APP_LIB: &str = "pub fn app_anchor() {}\n";

const DEFAULT_ON: &str =
    "\n[features]\ndefault = [\"alloc\"]\nalloc = [\"core\"]\ncore = []\nother = []\n";
const DEFAULT_OFF: &str = "\n[features]\ndefault = []\nalloc = []\n";
const PIN: &str = "assert_eq!(f(5), 10);";

/// The class of the one changed tail when `gate` (one line) stands above
/// `f`, `twin` follows it and an integration test runs `assertion`.
fn class_with(
    features: &str,
    gate: &str,
    twin: &str,
    assertion: &str,
) -> Result<ExposureClass, String> {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{features}\n[workspace]\n"
    );
    let findings = TempRepo::create(&[
        ("Cargo.toml", manifest),
        (
            "src/lib.rs",
            format!("{gate}\npub fn f(a: u32) -> u32 {{\n    a * 2\n}}\n{twin}"),
        ),
        (
            "tests/t.rs",
            format!("use app::*;\n\n#[test]\nfn t() {{\n    {assertion}\n}}\n"),
        ),
        (
            "diff.patch",
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n {gate}\n pub fn f(a: u32) -> u32 {{\n-    a + 2\n+    a * 2\n }}\n"
            ),
        ),
    ])?
    .findings()?;
    let mut matching = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 3
    });
    match (matching.next(), matching.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: exactly one return_value finding on line 3 for {gate}, got {other:?} in {findings:?}"
        )),
    }
}

#[test]
fn a_default_feature_gate_keeps_the_ungated_credit() -> Result<(), String> {
    assert_eq!(
        class_with(DEFAULT_ON, "// no gate", "", PIN)?,
        ExposureClass::Exposed,
        "premise: the ungated owner is credited"
    );
    for gate in [
        "#[cfg(feature = \"alloc\")]",
        "#[cfg(feature = \"core\")]",
        "#[cfg(any(feature = \"alloc\", feature = \"other\"))]",
        "#[cfg(all(feature = \"alloc\", feature = \"core\"))]",
    ] {
        assert_eq!(
            class_with(DEFAULT_ON, gate, "", PIN)?,
            ExposureClass::Exposed,
            "{gate}"
        );
    }
    Ok(())
}

#[test]
fn a_gate_the_default_build_does_not_settle_earns_no_credit() -> Result<(), String> {
    for (features, gate) in [
        (DEFAULT_OFF, "#[cfg(feature = \"alloc\")]"),
        ("", "#[cfg(feature = \"alloc\")]"),
        (DEFAULT_ON, "#[cfg(feature = \"other\")]"),
        (DEFAULT_ON, "#[cfg_attr(feature = \"alloc\", cfg(unix))]"),
        (DEFAULT_ON, "#[cfg(all(feature = \"alloc\", unix))]"),
        (DEFAULT_ON, "#[cfg(any(test, feature = \"other\"))]"),
    ] {
        assert_ne!(
            class_with(features, gate, "", PIN)?,
            ExposureClass::Exposed,
            "{features}{gate}"
        );
    }
    Ok(())
}

#[test]
fn the_twin_a_default_build_leaves_out_earns_no_credit() -> Result<(), String> {
    let twin = "#[cfg(feature = \"alloc\")]\npub fn f(a: u32) -> u32 {\n    a + 5\n}\n";
    assert_ne!(
        class_with(DEFAULT_ON, "#[cfg(not(feature = \"alloc\"))]", twin, PIN)?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// #21894: a default-enabled function in a dependency is not credited through
/// a consumer that lists `default-features = false`.
fn cross_crate_class_with_provider(
    app_dependencies: &str,
    provider_lib: &str,
    assertion: &str,
) -> Result<ExposureClass, String> {
    cross_crate_class_with_provider_config(app_dependencies, provider_lib, assertion, None)
}

fn cross_crate_class_with_provider_config(
    app_dependencies: &str,
    provider_lib: &str,
    assertion: &str,
    cargo_config: Option<&str>,
) -> Result<ExposureClass, String> {
    let mut files = vec![
        (
            "Cargo.toml",
            format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\n{app_dependencies}\n[workspace]\nmembers = [\"wscore\"]\n"
            ),
        ),
        ("src/lib.rs", APP_LIB.to_string()),
        (
            "wscore/Cargo.toml",
            "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n"
                .to_string(),
        ),
        ("wscore/src/lib.rs", provider_lib.to_string()),
        (
            "tests/t.rs",
            format!(
            "{use_line}#[test]\nfn t() {{\n    {assertion}\n}}\n",
            use_line = if app_dependencies.contains("disc =") {
                "use disc::f;\n\n"
            } else {
                "use wscore::f;\n\n"
            }
        ),
        ),
        (
            "diff.patch",
            "diff --git a/wscore/src/lib.rs b/wscore/src/lib.rs\n--- a/wscore/src/lib.rs\n+++ b/wscore/src/lib.rs\n@@ -1,4 +1,4 @@\n #[cfg(feature = \"on\")]\n pub fn f(a: u32) -> u32 {\n-    a + 2\n+    a * 2\n }\n"
                .to_string(),
        ),
    ];
    if let Some(config) = cargo_config {
        files.push((".cargo/config.toml", config.to_string()));
    }
    let findings = TempRepo::create(&files)?.findings()?;
    let mut matching = findings.iter().filter(|finding| {
        finding.probe.location.file.ends_with("wscore/src/lib.rs")
            && finding.probe.family == ProbeFamily::ReturnValue
    });
    match (matching.next(), matching.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: one return_value finding on wscore/src/lib.rs, got {other:?}"
        )),
    }
}

const PROVIDER_WITH_TWIN: &str = "#[cfg(feature = \"on\")]
pub fn f(a: u32) -> u32 {
    a * 2
}
#[cfg(not(feature = \"on\"))]
mod alt {
    pub fn g(a: u32) -> u32 { a + 5 }
}
#[cfg(not(feature = \"on\"))]
pub use alt::g as f;
";

const PROVIDER_GATE_ONLY: &str = "#[cfg(feature = \"on\")]
pub fn f(a: u32) -> u32 {
    a * 2
}
";

const PROVIDER_GATE_NEVER_COMPILED: &str = "#[cfg(feature = \"on\")]
#[cfg(any())]
pub fn f(a: u32) -> u32 {
    a * 2
}
";

fn cross_crate_class(app_dependencies: &str, assertion: &str) -> Result<ExposureClass, String> {
    cross_crate_class_with_provider(app_dependencies, PROVIDER_GATE_ONLY, assertion)
}

#[test]
fn a_consumer_that_turns_default_features_off_withholds_cross_crate_credit() -> Result<(), String> {
    let class = cross_crate_class_with_provider(
        "wscore = { path = \"wscore\", default-features = false }",
        PROVIDER_WITH_TWIN,
        "assert_eq!(wscore::f(5), 10);",
    )?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "defaults-off edge with a normal app library: main wrongly read exposed here"
    );
    Ok(())
}

#[test]
fn a_test_inside_the_provider_keeps_default_feature_credit() -> Result<(), String> {
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", default-features = false }\n[workspace]\nmembers = [\"wscore\"]\n"
                .to_string(),
        ),
        ("src/lib.rs", APP_LIB.to_string()),
        (
            "wscore/Cargo.toml",
            "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n"
                .to_string(),
        ),
        (
            "wscore/src/lib.rs",
            "#[cfg(feature = \"on\")]\npub fn f(a: u32) -> u32 {\n    a * 2\n}\n"
                .to_string(),
        ),
        (
            "wscore/tests/t.rs",
            "use wscore::f;\n\n#[test]\nfn pins() {\n    assert_eq!(f(5), 10);\n}\n"
                .to_string(),
        ),
        (
            "diff.patch",
            "diff --git a/wscore/src/lib.rs b/wscore/src/lib.rs\n--- a/wscore/src/lib.rs\n+++ b/wscore/src/lib.rs\n@@ -1,4 +1,4 @@\n #[cfg(feature = \"on\")]\n pub fn f(a: u32) -> u32 {\n-    a + 2\n+    a * 2\n }\n"
                .to_string(),
        ),
    ])?
    .findings()?;
    let finding = findings
        .iter()
        .find(|finding| finding.probe.location.file.ends_with("wscore/src/lib.rs"))
        .ok_or_else(|| format!("missing wscore finding: {findings:?}"))?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "wscore's own integration test uses its default features"
    );
    Ok(())
}

#[test]
fn a_consumer_that_keeps_or_enables_the_feature_keeps_cross_crate_credit() -> Result<(), String> {
    for (dependencies, assertion) in [
        ("wscore = { path = \"wscore\" }", "assert_eq!(f(5), 10);"),
        (
            "wscore = { path = \"wscore\", default-features = false, features = [\"on\"] }",
            "assert_eq!(f(5), 10);",
        ),
        (
            "disc = { path = \"wscore\", package = \"wscore\" }",
            "assert_eq!(f(5), 10);",
        ),
        ("wscore = { workspace = true }", "assert_eq!(f(5), 10);"),
        (
            "wscore = { workspace = true, features = [\"on\"] }",
            "assert_eq!(f(5), 10);",
        ),
    ] {
        let app_dependencies = if dependencies.contains("workspace = true") {
            let workspace_wscore = if dependencies.contains("features") {
                "wscore = { path = \"wscore\", default-features = false }\n"
            } else {
                "wscore = { path = \"wscore\" }\n"
            };
            format!("{dependencies}\n[workspace.dependencies]\n{workspace_wscore}")
        } else {
            dependencies.to_string()
        };
        assert_eq!(
            cross_crate_class(&app_dependencies, assertion)?,
            ExposureClass::Exposed,
            "{dependencies}"
        );
    }
    Ok(())
}

#[test]
fn an_inactive_cfg_any_gate_withholds_credit_despite_a_declared_feature_gate() -> Result<(), String>
{
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nwscore = { path = \"wscore\", default-features = false, features = [\"on\"] }\n[workspace]\nmembers = [\"wscore\"]\n"
                .to_string(),
        ),
        ("src/lib.rs", APP_LIB.to_string()),
        (
            "wscore/Cargo.toml",
            "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[features]\ndefault = [\"on\"]\non = []\n"
                .to_string(),
        ),
        (
            "wscore/src/lib.rs",
            PROVIDER_GATE_NEVER_COMPILED.to_string(),
        ),
        (
            "tests/t.rs",
            "use wscore::f;\n\n#[test]\nfn t() {\n    assert_eq!(f(5), 10);\n}\n".to_string(),
        ),
        (
            "diff.patch",
            "diff --git a/wscore/src/lib.rs b/wscore/src/lib.rs\n--- a/wscore/src/lib.rs\n+++ b/wscore/src/lib.rs\n@@ -1,5 +1,5 @@\n #[cfg(feature = \"on\")]\n #[cfg(any())]\n pub fn f(a: u32) -> u32 {\n-    a + 2\n+    a * 2\n }\n"
                .to_string(),
        ),
    ])?
    .findings()?;
    let wrongly_exposed = findings.iter().any(|finding| {
        finding.probe.location.file.ends_with("wscore/src/lib.rs")
            && finding.class == ExposureClass::Exposed
    });
    assert!(
        !wrongly_exposed,
        "an active dependency edge must not credit a body behind inactive `#[cfg(any())]`: {findings:?}"
    );
    Ok(())
}

#[test]
fn target_specific_dependency_tables_active_vs_inactive() -> Result<(), String> {
    let (active_target, inactive_target) = if cfg!(unix) {
        (
            "[target.'cfg(unix)'.dependencies]\n",
            "[target.'cfg(windows)'.dependencies]\n",
        )
    } else if cfg!(windows) {
        (
            "[target.'cfg(windows)'.dependencies]\n",
            "[target.'cfg(unix)'.dependencies]\n",
        )
    } else {
        return Ok(());
    };
    let base = format!(
        "wscore = {{ path = \"wscore\", default-features = false }}\n{active_target}wscore = {{ path = \"wscore\", features = [\"on\"] }}\n",
    );
    assert_eq!(
        cross_crate_class_with_provider(&base, PROVIDER_GATE_ONLY, "assert_eq!(f(5), 10);")?,
        ExposureClass::Exposed,
        "active target dependency must enable the provider `on` feature"
    );
    let base = format!(
        "wscore = {{ path = \"wscore\", default-features = false }}\n{inactive_target}wscore = {{ path = \"wscore\", features = [\"on\"] }}\n",
    );
    assert_eq!(
        cross_crate_class_with_provider(
            &base,
            PROVIDER_WITH_TWIN,
            "assert_eq!(wscore::f(5), 10);"
        )?,
        ExposureClass::WeaklyExposed,
        "inactive target dependency must not enable provider default features"
    );
    Ok(())
}

#[test]
fn bare_linux_target_cfg_follows_cargo_not_host_os_alias() -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        return Ok(());
    }
    let bogus = "wscore = { path = \"wscore\", default-features = false }\n[target.'cfg(linux)'.dependencies]\nwscore = { path = \"wscore\", features = [\"on\"] }\n";
    assert_eq!(
        cross_crate_class_with_provider(
            bogus,
            PROVIDER_WITH_TWIN,
            "assert_eq!(wscore::f(5), 10);"
        )?,
        ExposureClass::WeaklyExposed,
        "bare `linux` is not a settled rustc cfg option"
    );
    let negated = "wscore = { path = \"wscore\", default-features = false }\n[target.'cfg(not(linux))'.dependencies]\nwscore = { path = \"wscore\", features = [\"on\"] }\n";
    assert_eq!(
        cross_crate_class_with_provider(
            negated,
            PROVIDER_WITH_TWIN,
            "assert_eq!(wscore::f(5), 10);"
        )?,
        ExposureClass::WeaklyExposed,
        "`not(linux)` must not activate without a settled `linux` atom"
    );
    let control = "wscore = { path = \"wscore\", default-features = false }\n[target.'cfg(target_os = \"linux\")'.dependencies]\nwscore = { path = \"wscore\", features = [\"on\"] }\n";
    assert_eq!(
        cross_crate_class_with_provider(control, PROVIDER_GATE_ONLY, "assert_eq!(f(5), 10);")?,
        ExposureClass::Exposed,
        "target_os = \"linux\" is the real Cargo predicate"
    );
    for key in [
        "cfg(any(linux, target_os = \"linux\"))",
        "cfg(any(target_os = \"linux\", linux))",
    ] {
        let deps = format!(
            "wscore = {{ path = \"wscore\", default-features = false }}\n[target.'{key}'.dependencies]\nwscore = {{ path = \"wscore\", features = [\"on\"] }}\n",
        );
        assert_eq!(
            cross_crate_class_with_provider(&deps, PROVIDER_GATE_ONLY, "assert_eq!(f(5), 10);")?,
            ExposureClass::Exposed,
            "`any` must not depend on operand order: {key}"
        );
    }
    Ok(())
}

const WASM_BUILD_CONFIG: &str = "[build]\ntarget = \"wasm32-unknown-unknown\"\n";

#[test]
fn explicit_build_target_withholds_target_cfg_dependency_credit() -> Result<(), String> {
    if !cfg!(unix) {
        return Ok(());
    }
    let deps = concat!(
        "wscore = { path = \"wscore\", default-features = false }\n",
        "[target.'cfg(unix)'.dependencies]\n",
        "wscore = { path = \"wscore\", features = [\"on\"] }\n",
    );
    assert_eq!(
        cross_crate_class_with_provider_config(
            deps,
            PROVIDER_WITH_TWIN,
            "assert_eq!(wscore::f(5), 10);",
            Some(WASM_BUILD_CONFIG),
        )?,
        ExposureClass::WeaklyExposed,
        "host cfg must not activate target tables when build.target is set"
    );
    Ok(())
}

#[test]
fn target_cfg_test_predicate_does_not_activate_dependency_table() -> Result<(), String> {
    let deps = concat!(
        "wscore = { path = \"wscore\", default-features = false }\n",
        "[target.'cfg(test)'.dependencies]\n",
        "wscore = { path = \"wscore\", features = [\"on\"] }\n",
    );
    assert_eq!(
        cross_crate_class_with_provider(deps, PROVIDER_WITH_TWIN, "assert_eq!(wscore::f(5), 10);")?,
        ExposureClass::WeaklyExposed,
        "rustc cfg for target tables does not include `test`"
    );
    Ok(())
}

#[test]
fn target_cfg_feature_predicate_does_not_activate_dependency_table() -> Result<(), String> {
    let deps = concat!(
        "wscore = { path = \"wscore\", default-features = false }\n",
        "[target.'cfg(feature = \"on\")'.dependencies]\n",
        "wscore = { path = \"wscore\", features = [\"on\"] }\n",
    );
    assert_eq!(
        cross_crate_class_with_provider(deps, PROVIDER_WITH_TWIN, "assert_eq!(wscore::f(5), 10);")?,
        ExposureClass::WeaklyExposed,
        "feature predicates are invalid in target dependency table keys"
    );
    Ok(())
}

#[test]
fn an_optional_dependency_activated_by_dep_wscore_keeps_cross_crate_credit() -> Result<(), String> {
    let dependencies = concat!(
        "wscore = { path = \"wscore\", optional = true, default-features = false, features = [\"on\"] }\n",
        "[features]\n",
        "default = [\"use_wscore\"]\n",
        "use_wscore = [\"dep:wscore\"]\n",
    );
    assert_eq!(
        cross_crate_class_with_provider(dependencies, PROVIDER_GATE_ONLY, "assert_eq!(f(5), 10);")?,
        ExposureClass::Exposed,
        "dep:wscore turns the optional edge on for a plain cargo test"
    );
    Ok(())
}

#[test]
fn an_input_both_versions_agree_on_earns_no_credit() -> Result<(), String> {
    assert_ne!(
        class_with(
            DEFAULT_ON,
            "#[cfg(feature = \"alloc\")]",
            "",
            "assert_eq!(f(2), 4);"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
