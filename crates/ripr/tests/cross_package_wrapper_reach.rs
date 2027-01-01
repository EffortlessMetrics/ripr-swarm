//! A discriminated test that reaches the owner only through a wrapper in
//! another package has no helper-transfer chain, so the name-token relation
//! alone must not read as an actionable `reachable_unrevealed` gap (#10127).
//! The finding names the transitive-reach limit and keeps its class. A
//! wrapper in the owner's own package that a test calls is a tested caller
//! chain: the proximity-only tests beside the owner are no evidence the change
//! goes unnoticed, so that finding reads `weakly_exposed`, not an actionable
//! gap (#12900). Where the helper-transfer route reads that wrapper, a member's
//! chain reads as the same crate would as a root package, `exposed` included
//! (#20001). An entry whose owner is in another package keeps the limit, also in
//! the root package and also when the test imports it (#20139).

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-cross-package-wrapper-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let target = self.0.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, content).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const WORKSPACE: &str = "[workspace]\nmembers = [\"tally\", \"ledger\"]\nresolver = \"2\"\n";
const TALLY_MANIFEST: &str =
    "[package]\nname = \"tally\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n";
/// The corpus shape of the row: the owner's library root is a custom `[lib]`
/// path, so no source layout marks its package root.
const CUSTOM_LIB_MANIFEST: &str = "[package]\nname = \"tally\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\npath = \"lib/core.rs\"\n";
const LEDGER_MANIFEST: &str = "[package]\nname = \"ledger\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\ntally = { path = \"../tally\" }\n";
/// The root package `app` beside its member `tally`.
const ROOT_WITH_MEMBER: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\ntally = { path = \"tally\" }\n\n[workspace]\nmembers = [\"tally\"]\nresolver = \"2\"\n";
const TALLY_LIB: &str = "pub fn weight(count: u32) -> u32 {\n    3 * count\n}\n";
const DIFF: &str = "diff --git a/tally/src/lib.rs b/tally/src/lib.rs\n--- a/tally/src/lib.rs\n+++ b/tally/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn weight(count: u32) -> u32 {\n-    count + count + count\n+    3 * count\n }\n";

fn findings(files: &[(&str, &str)]) -> Result<Vec<Finding>, String> {
    findings_with(TALLY_MANIFEST, "tally/src/lib.rs", files)
}

fn findings_with(
    tally_manifest: &str,
    owner_path: &str,
    files: &[(&str, &str)],
) -> Result<Vec<Finding>, String> {
    let scratch = Scratch::create()?;
    scratch.write("Cargo.toml", WORKSPACE)?;
    scratch.write("tally/Cargo.toml", tally_manifest)?;
    scratch.write("ledger/Cargo.toml", LEDGER_MANIFEST)?;
    for (path, content) in files {
        scratch.write(path, content)?;
    }
    scratch.write("change.diff", &DIFF.replace("tally/src/lib.rs", owner_path))?;
    changed_line_findings(&scratch)
}

fn changed_line_findings(scratch: &Scratch) -> Result<Vec<Finding>, String> {
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == 2)
        .collect())
}

fn limit(finding: &Finding) -> Option<&'static str> {
    finding.static_limit_kind.map(|kind| kind.as_str())
}

#[test]
fn a_test_through_a_wrapper_in_another_package_names_the_reach_limit() -> Result<(), String> {
    let found = findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            ("tally/lib/core.rs", TALLY_LIB),
            (
                "ledger/src/lib.rs",
                "pub fn heavy(count: u32) -> u32 {\n    tally::weight(count)\n}\n",
            ),
            (
                "ledger/tests/ledger.rs",
                "#[test]\nfn heavy_triples_the_count() {\n    assert_eq!(ledger::heavy(5), 15);\n}\n",
            ),
        ],
    )?;
    let summary: Vec<_> = found
        .iter()
        .map(|finding| (finding.class.as_str(), limit(finding)))
        .collect();
    if !found.iter().any(|finding| {
        finding.class == ExposureClass::ReachableUnrevealed && limit(finding).is_some()
    }) {
        return Err(format!(
            "expected the transitive-reach limit, got {summary:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_plain_wrapper_in_the_owners_own_package_reads_as_the_root_package_does() -> Result<(), String>
{
    // `heavy(5) == 15` fails when the owner stops tripling, so the member
    // reads `exposed`, as the same crate does as a root package (#20001).
    let member = member_wrapper_findings("assert_eq!(tally::heavy(5), 15);")?;
    let root = root_package_findings("assert_eq!(tally::heavy(5), 15);")?;
    assert_every_class(&root, ExposureClass::Exposed)?;
    assert_every_class(&member, ExposureClass::Exposed)
}

#[test]
fn a_plain_wrapper_behind_a_broad_assertion_is_not_exposed() -> Result<(), String> {
    // Any nonzero multiple passes `> 0`, so the wrapper route earns no
    // confirmation in either layout.
    let member = member_wrapper_findings("assert!(tally::heavy(5) > 0);")?;
    let root = root_package_findings("assert!(tally::heavy(5) > 0);")?;
    assert_every_class(&root, ExposureClass::WeaklyExposed)?;
    assert_every_class(&member, ExposureClass::WeaklyExposed)
}

/// `ledger::heavy` forwards to `tally::weight`, so the pin does catch the
/// change, but the step between the two members carries no result here. The
/// finding keeps the named reach limit; it must not read as a missing
/// assertion (the corpus case `shop-discount-path-dependent-test`). The
/// control, the same entry in the owner's own package, is
/// `a_plain_wrapper_in_the_owners_own_package_reads_as_the_root_package_does`.
#[test]
fn a_member_entry_that_crosses_into_another_member_keeps_the_reach_limit() -> Result<(), String> {
    for (dependent, assertion) in [
        (
            "pub fn heavy(count: u32) -> u32 {\n    tally::weight(count)\n}\n",
            "assert_eq!(ledger::heavy(5), 15);",
        ),
        (
            "use tally::weight;\n\npub fn heavy(count: u32) -> u32 {\n    weight(count)\n}\n",
            "assert_eq!(ledger::heavy(5), 15);",
        ),
    ] {
        let found = findings(&[
            ("tally/src/lib.rs", TALLY_LIB),
            ("ledger/src/lib.rs", dependent),
            ("ledger/tests/ledger.rs", &wrapper_test(assertion)),
        ])?;
        let summary: Vec<_> = found
            .iter()
            .map(|finding| (finding.class.as_str(), limit(finding)))
            .collect();
        if found.is_empty()
            || found.iter().any(|finding| {
                limit(finding) != Some("rust_integration_public_api_path_unresolved")
                    || finding.class == ExposureClass::Exposed
            })
        {
            return Err(format!(
                "expected the reach limit for `{dependent}`, got {summary:?}"
            ));
        }
    }
    Ok(())
}

/// Every spelling of a call of the entry `heavy` of the package `name`.
fn entry_tests(name: &str) -> [String; 3] {
    let named = "#[test]\nfn heavy_triples_the_count() {\n    assert_eq!(heavy(5), 15);\n}\n";
    [
        wrapper_test(&format!("assert_eq!({name}::heavy(5), 15);")),
        format!("use {name}::heavy;\n\n{named}"),
        format!("use {name}::*;\n\n{named}"),
    ]
}

fn assert_every_limit(label: &str, found: &[Finding]) -> Result<(), String> {
    let summary: Vec<_> = found
        .iter()
        .map(|finding| (finding.class.as_str(), limit(finding)))
        .collect();
    if found.is_empty()
        || found.iter().any(|finding| {
            limit(finding) != Some("rust_integration_public_api_path_unresolved")
                || finding.class == ExposureClass::Exposed
        })
    {
        return Err(format!(
            "expected the reach limit for `{label}`, got {summary:?}"
        ));
    }
    Ok(())
}

/// #20139: each test fails on the old source, so it catches the change.
/// Nothing reads the result across the step between the packages, so the
/// finding names that limit instead of a missing assertion. That holds for an
/// entry in the root package as for one in a member.
#[test]
fn an_entry_that_crosses_into_another_package_keeps_the_reach_limit() -> Result<(), String> {
    let forward = "pub fn heavy(count: u32) -> u32 {\n    tally::weight(count)\n}\n";
    for test in entry_tests("app") {
        for manifest in [TALLY_MANIFEST, CUSTOM_LIB_MANIFEST] {
            let owner = if manifest == CUSTOM_LIB_MANIFEST {
                "tally/lib/core.rs"
            } else {
                "tally/src/lib.rs"
            };
            let scratch = Scratch::create()?;
            scratch.write("Cargo.toml", ROOT_WITH_MEMBER)?;
            scratch.write("src/lib.rs", forward)?;
            scratch.write("tests/app.rs", &test)?;
            scratch.write("tally/Cargo.toml", manifest)?;
            scratch.write(owner, TALLY_LIB)?;
            scratch.write("change.diff", &DIFF.replace("tally/src/lib.rs", owner))?;
            let label = format!("{owner}: {test}");
            assert_every_limit(&label, &changed_line_findings(&scratch)?)?;
        }
    }
    for test in entry_tests("ledger") {
        let found = findings(&[
            ("tally/src/lib.rs", TALLY_LIB),
            ("ledger/src/lib.rs", forward),
            ("ledger/tests/ledger.rs", &test),
        ])?;
        assert_every_limit(&test, &found)?;
    }
    Ok(())
}

/// RIPR-SPEC-0407 reads a changed comparison across the step: a test that
/// hands the entry the boundary input and pins the result is credited in every
/// spelling, from the root package and from a member, also when the entry
/// imports the owner and calls it bare. An input off the boundary is not, and
/// an entry that calls its own function of the same name keeps the limit.
#[test]
fn a_boundary_input_through_another_package_is_credited_in_every_spelling() -> Result<(), String> {
    let owner = "pub fn cut(price: u32) -> u32 {\n    if price >= 100 {\n        price - 10\n    } else {\n        price\n    }\n}\n";
    let spelled = "pub fn pay(price: u32) -> u32 {\n    tally::cut(price)\n}\n";
    let imported = "use tally::cut;\n\npub fn pay(price: u32) -> u32 {\n    cut(price)\n}\n";
    let own = "fn cut(price: u32) -> u32 {\n    price\n}\n\npub fn pay(price: u32) -> u32 {\n    cut(price)\n}\n";
    let diff = "diff --git a/tally/src/lib.rs b/tally/src/lib.rs\n--- a/tally/src/lib.rs\n+++ b/tally/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if price > 100 {\n+    if price >= 100 {\n";
    for (manifest, name, package) in [
        (ROOT_WITH_MEMBER, "app", ""),
        (WORKSPACE, "ledger", "ledger/"),
    ] {
        for (forward, input, result, class) in [
            (spelled, 100, 90, Some(ExposureClass::Exposed)),
            (spelled, 50, 50, Some(ExposureClass::WeaklyExposed)),
            (imported, 100, 90, Some(ExposureClass::Exposed)),
            (imported, 50, 50, Some(ExposureClass::WeaklyExposed)),
            (own, 100, 100, None),
        ] {
            for test in [
                wrapper_test(&format!("assert_eq!({name}::pay({input}), {result});")),
                format!("use {name}::pay;\n\n")
                    + &wrapper_test(&format!("assert_eq!(pay({input}), {result});")),
            ] {
                let scratch = Scratch::create()?;
                scratch.write("Cargo.toml", manifest)?;
                if !package.is_empty() {
                    scratch.write("ledger/Cargo.toml", LEDGER_MANIFEST)?;
                }
                scratch.write(&format!("{package}src/lib.rs"), forward)?;
                scratch.write(&format!("{package}tests/t.rs"), &test)?;
                scratch.write("tally/Cargo.toml", TALLY_MANIFEST)?;
                scratch.write("tally/src/lib.rs", owner)?;
                scratch.write("change.diff", diff)?;
                let found = changed_line_findings(&scratch)?;
                let label = format!("{name}: {forward}{test}");
                match &class {
                    Some(class) => assert_every_class(&found, class.clone())
                        .map_err(|error| format!("{label}{error}"))?,
                    None => assert_every_limit(&label, &found)?,
                }
            }
        }
    }
    Ok(())
}

/// A condition that compares nothing has no boundary input to read across the
/// step, so it keeps the named limit in every spelling as well.
#[test]
fn a_plain_flag_through_another_package_keeps_the_reach_limit() -> Result<(), String> {
    let owner = "pub fn shut(open: bool) -> bool {\n    if open { false } else { true }\n}\n";
    let forward = "pub fn closed(open: bool) -> bool {\n    tally::shut(open)\n}\n";
    let diff = "diff --git a/tally/src/lib.rs b/tally/src/lib.rs\n--- a/tally/src/lib.rs\n+++ b/tally/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if open { true } else { false }\n+    if open { false } else { true }\n";
    for (manifest, name, package) in [
        (ROOT_WITH_MEMBER, "app", ""),
        (WORKSPACE, "ledger", "ledger/"),
    ] {
        for test in [
            wrapper_test(&format!("assert_eq!({name}::closed(true), false);")),
            format!("use {name}::closed;\n\n") + &wrapper_test("assert_eq!(closed(true), false);"),
        ] {
            let scratch = Scratch::create()?;
            scratch.write("Cargo.toml", manifest)?;
            if !package.is_empty() {
                scratch.write("ledger/Cargo.toml", LEDGER_MANIFEST)?;
            }
            scratch.write(&format!("{package}src/lib.rs"), forward)?;
            scratch.write(&format!("{package}tests/t.rs"), &test)?;
            scratch.write("tally/Cargo.toml", TALLY_MANIFEST)?;
            scratch.write("tally/src/lib.rs", owner)?;
            scratch.write("change.diff", diff)?;
            assert_every_limit(
                &format!("{name}: {test}"),
                &changed_line_findings(&scratch)?,
            )?;
        }
    }
    Ok(())
}

/// Which edits of a condition move a boundary the step carries. An edit beside
/// the comparison moves none, so it keeps the limit. A negated comparison, a
/// changed comparison the owner returns, and an unchanged condition whose arms
/// swap are decided by the boundary input and stay credited. Every test here
/// fails on the old source.
#[test]
fn only_an_edit_that_moves_a_comparison_is_read_across_the_step() -> Result<(), String> {
    let flagged = "price: u32, flag: bool";
    let cases = [
        // (parameters, result, old line, new line, wrapper call, limit kept)
        (
            flagged,
            "u32",
            "if !flag && price >= 100 {",
            "if flag && price >= 100 {",
            "(100, true), 1",
            true,
        ),
        (
            flagged,
            "u32",
            "if flag && price >= 100 {",
            "if flag || price >= 100 {",
            "(100, false), 1",
            true,
        ),
        (
            flagged,
            "u32",
            "if price >= 100 {",
            "if price >= 100 && flag {",
            "(100, false), 2",
            true,
        ),
        (
            flagged,
            "u32",
            "if !flag && price > 100 {",
            "if flag && price >= 100 {",
            "(100, true), 1",
            false,
        ),
        (
            "price: u32",
            "u32",
            "if !(price >= 100) {",
            "if price >= 100 {",
            "(100), 1",
            false,
        ),
        (
            "price: u32",
            "bool",
            "price > 100",
            "price >= 100",
            "(100), true",
            false,
        ),
        (
            "price: u32",
            "u32",
            "if price >= 100 { 1 } else { 2 }",
            "if price >= 100 { 2 } else { 1 }",
            "(100), 2",
            false,
        ),
    ];
    for (parameters, result, old, new, call, limited) in cases {
        let arms = if new.ends_with('{') {
            "\n        1\n    } else {\n        2\n    }"
        } else {
            ""
        };
        let owner = format!("pub fn cut({parameters}) -> {result} {{\n    {new}{arms}\n}}\n");
        let arguments = if parameters == flagged {
            "price, flag"
        } else {
            "price"
        };
        let forward =
            format!("pub fn pay({parameters}) -> {result} {{\n    tally::cut({arguments})\n}}\n");
        let diff = format!(
            "diff --git a/tally/src/lib.rs b/tally/src/lib.rs\n--- a/tally/src/lib.rs\n+++ b/tally/src/lib.rs\n@@ -2,1 +2,1 @@\n-    {old}\n+    {new}\n"
        );
        for (manifest, name, package) in [
            (ROOT_WITH_MEMBER, "app", ""),
            (WORKSPACE, "ledger", "ledger/"),
        ] {
            for test in [
                wrapper_test(&format!("assert_eq!({name}::pay{call});")),
                format!("use {name}::pay;\n\n") + &wrapper_test(&format!("assert_eq!(pay{call});")),
            ] {
                let scratch = Scratch::create()?;
                scratch.write("Cargo.toml", manifest)?;
                if !package.is_empty() {
                    scratch.write("ledger/Cargo.toml", LEDGER_MANIFEST)?;
                }
                scratch.write(&format!("{package}src/lib.rs"), &forward)?;
                scratch.write(&format!("{package}tests/t.rs"), &test)?;
                scratch.write("tally/Cargo.toml", TALLY_MANIFEST)?;
                scratch.write("tally/src/lib.rs", &owner)?;
                scratch.write("change.diff", &diff)?;
                let found = changed_line_findings(&scratch)?;
                let label = format!("{name}: {old} -> {new}: {test}");
                if limited {
                    assert_every_limit(&label, &found)?;
                } else {
                    assert_every_class(&found, ExposureClass::Exposed)
                        .map_err(|error| format!("{label}{error}"))?;
                }
            }
        }
    }
    Ok(())
}

/// The control: the same tests read `exposed` when the entry and the owner
/// are items of one package, in the root package and in a member.
#[test]
fn an_entry_in_the_owners_own_package_reads_exposed_in_every_spelling() -> Result<(), String> {
    for test in entry_tests("tally") {
        let member = findings(&[
            ("tally/src/lib.rs", TALLY_WRAPPER_LIB),
            ("tally/tests/tally.rs", &test),
            ("ledger/src/lib.rs", "pub fn unrelated() {}\n"),
        ])?;
        assert_every_class(&member, ExposureClass::Exposed)?;
        let scratch = Scratch::create()?;
        scratch.write("Cargo.toml", TALLY_MANIFEST)?;
        scratch.write("src/lib.rs", TALLY_WRAPPER_LIB)?;
        scratch.write("tests/tally.rs", &test)?;
        scratch.write(
            "change.diff",
            &DIFF.replace("tally/src/lib.rs", "src/lib.rs"),
        )?;
        assert_every_class(&changed_line_findings(&scratch)?, ExposureClass::Exposed)?;
    }
    Ok(())
}

const TALLY_WRAPPER_LIB: &str = "pub fn weight(count: u32) -> u32 {\n    3 * count\n}\npub fn heavy(count: u32) -> u32 {\n    weight(count)\n}\n";

fn wrapper_test(assertion: &str) -> String {
    format!("#[test]\nfn heavy_triples_the_count() {{\n    {assertion}\n}}\n")
}

/// The wrapper crate as the workspace member `tally`.
fn member_wrapper_findings(assertion: &str) -> Result<Vec<Finding>, String> {
    findings(&[
        ("tally/src/lib.rs", TALLY_WRAPPER_LIB),
        ("tally/tests/tally.rs", &wrapper_test(assertion)),
        ("ledger/src/lib.rs", "pub fn unrelated() {}\n"),
    ])
}

/// The same crate as the only package, at the analysis root.
fn root_package_findings(assertion: &str) -> Result<Vec<Finding>, String> {
    let scratch = Scratch::create()?;
    scratch.write("Cargo.toml", TALLY_MANIFEST)?;
    scratch.write("src/lib.rs", TALLY_WRAPPER_LIB)?;
    scratch.write("tests/tally.rs", &wrapper_test(assertion))?;
    scratch.write(
        "change.diff",
        &DIFF.replace("tally/src/lib.rs", "src/lib.rs"),
    )?;
    changed_line_findings(&scratch)
}

fn assert_every_class(found: &[Finding], class: ExposureClass) -> Result<(), String> {
    let summary: Vec<_> = found
        .iter()
        .map(|finding| (finding.class.as_str(), limit(finding)))
        .collect();
    if found.is_empty() || found.iter().any(|finding| finding.class != class) {
        return Err(format!("expected {}, got {summary:?}", class.as_str()));
    }
    Ok(())
}

/// Asserts a same-package tested caller chain: the finding reads
/// `weakly_exposed`, not the actionable `reachable_unrevealed` gap and not
/// `exposed`, for a chain the helper-transfer route does not read (#12900). The test does reach the owner through its package's
/// own wrapper, so the integration-test limit it names stays.
fn assert_tested_caller_chain(found: &[Finding]) -> Result<(), String> {
    let summary: Vec<_> = found
        .iter()
        .map(|finding| (finding.class.as_str(), limit(finding)))
        .collect();
    if found.is_empty()
        || found
            .iter()
            .any(|finding| finding.class != ExposureClass::WeaklyExposed)
    {
        return Err(format!(
            "expected weakly_exposed behind a tested caller, got {summary:?}"
        ));
    }
    Ok(())
}

/// Asserts the owner's `reachable_unrevealed` gap is kept: no static limit
/// and the class unchanged.
fn assert_gap_kept(found: &[Finding]) -> Result<(), String> {
    let summary: Vec<_> = found
        .iter()
        .map(|finding| (finding.class.as_str(), limit(finding)))
        .collect();
    if found.iter().any(|finding| limit(finding).is_some())
        || !found
            .iter()
            .any(|finding| finding.class == ExposureClass::ReachableUnrevealed)
    {
        return Err(format!("expected the kept gap, got {summary:?}"));
    }
    Ok(())
}

#[test]
fn a_custom_lib_owner_with_a_same_package_wrapper_reads_weakly_exposed() -> Result<(), String> {
    // The owner file has no source-layout marker, so a path-shape package
    // comparison would read the package's own `tests/` file as foreign.
    assert_tested_caller_chain(&findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            (
                "tally/lib/core.rs",
                "pub fn weight(count: u32) -> u32 {\n    3 * count\n}\npub fn heavy(count: u32) -> u32 {\n    weight(count)\n}\n",
            ),
            (
                "tally/tests/tally.rs",
                "#[test]\nfn heavy_triples_the_count() {\n    assert_eq!(tally::heavy(5), 15);\n}\n",
            ),
            ("ledger/src/lib.rs", "pub fn unrelated() {}\n"),
        ],
    )?)
}

#[test]
fn a_dependent_that_defines_its_own_function_of_the_owners_name_keeps_the_gap() -> Result<(), String>
{
    // `ledger::heavy` calls ledger's own `weight`, never `tally::weight`.
    assert_gap_kept(&findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            ("tally/lib/core.rs", TALLY_LIB),
            (
                "ledger/src/lib.rs",
                "pub fn weight(count: u32) -> u32 {\n    3 * count\n}\npub fn heavy(count: u32) -> u32 {\n    weight(count)\n}\n",
            ),
            (
                "ledger/tests/ledger.rs",
                "#[test]\nfn heavy_triples_the_count() {\n    assert_eq!(ledger::heavy(5), 15);\n}\n",
            ),
        ],
    )?)
}

#[test]
fn a_dependent_calling_a_wrapper_defined_in_the_owners_package_reads_weakly_exposed()
-> Result<(), String> {
    // `tally::heavy` and the changed `tally::weight` share a package; the
    // test merely sits in a dependent, so no cross-package wrapper exists.
    assert_tested_caller_chain(&findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            (
                "tally/lib/core.rs",
                "pub fn weight(count: u32) -> u32 {\n    3 * count\n}\npub fn heavy(count: u32) -> u32 {\n    weight(count)\n}\n",
            ),
            ("ledger/src/lib.rs", "pub fn unrelated() {}\n"),
            (
                "ledger/tests/ledger.rs",
                "#[test]\nfn heavy_triples_the_count() {\n    assert_eq!(tally::heavy(5), 15);\n}\n",
            ),
        ],
    )?)
}

#[test]
fn an_unused_namesake_wrapper_in_the_dependent_does_not_hide_an_owner_package_wrapper()
-> Result<(), String> {
    // The test calls `tally::heavy`; ledger's own `heavy` is never used.
    assert_tested_caller_chain(&findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            (
                "tally/lib/core.rs",
                "pub fn weight(count: u32) -> u32 {\n    3 * count\n}\npub fn heavy(count: u32) -> u32 {\n    weight(count)\n}\n",
            ),
            (
                "ledger/src/lib.rs",
                "pub fn heavy(count: u32) -> u32 {\n    3 * count\n}\n",
            ),
            (
                "ledger/tests/ledger.rs",
                "#[test]\nfn heavy_triples_the_count() {\n    assert_eq!(tally::heavy(5), 15);\n}\n",
            ),
        ],
    )?)
}

/// The stop reason names which witness route produced the limit, so each
/// route's admission is pinned separately (#10288).
fn stop_reasons(found: &[Finding]) -> Vec<String> {
    found
        .iter()
        .filter(|finding| finding.class == ExposureClass::ReachableUnrevealed)
        .flat_map(|finding| {
            finding
                .stop_reasons
                .iter()
                .map(|reason| format!("{reason:?}"))
        })
        .collect()
}

fn assert_route_limited(found: &[Finding], route: &str) -> Result<(), String> {
    if !stop_reasons(found).iter().any(|reason| reason == route) {
        return Err(format!(
            "expected {route}, got {:?} limits {:?}",
            stop_reasons(found),
            found.iter().map(limit).collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// `ledger::heavy` reaches the owner only through a `macro_rules!` macro, so
/// the macro-blocked route (not the lexical transitive one) is the witness.
const MACRO_WRAPPER: &str = "macro_rules! tripled {\n    ($n:expr) => {\n        tally::weight($n)\n    };\n}\npub fn heavy(count: u32) -> u32 {\n    tripled!(count)\n}\n";
const MACRO_TEST: &str =
    "#[test]\nfn heavy_triples_the_count() {\n    assert_eq!(ledger::heavy(5), 15);\n}\n";

#[test]
fn a_macro_wrapper_in_another_package_names_the_macro_reach_limit() -> Result<(), String> {
    let found = findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            ("tally/lib/core.rs", TALLY_LIB),
            ("ledger/src/lib.rs", MACRO_WRAPPER),
            ("ledger/tests/ledger.rs", MACRO_TEST),
        ],
    )?;
    assert_route_limited(&found, "MacroReachUnresolved")
}

#[test]
fn a_macro_wrapper_in_a_dependent_that_never_calls_the_owner_keeps_the_gap() -> Result<(), String> {
    // The macro mentions a `weight` that resolves to ledger's own function.
    assert_gap_kept(&findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            ("tally/lib/core.rs", TALLY_LIB),
            (
                "ledger/src/lib.rs",
                "pub fn weight(count: u32) -> u32 {\n    3 * count\n}\nmacro_rules! tripled {\n    ($n:expr) => {\n        weight($n)\n    };\n}\npub fn heavy(count: u32) -> u32 {\n    tripled!(count)\n}\n",
            ),
            ("ledger/tests/ledger.rs", MACRO_TEST),
        ],
    )?)
}

#[test]
fn a_macro_wrapper_in_the_owners_own_package_keeps_the_gap() -> Result<(), String> {
    assert_gap_kept(&findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            (
                "tally/lib/core.rs",
                &format!("pub fn weight(count: u32) -> u32 {{\n    3 * count\n}}\n{MACRO_WRAPPER}")
                    .replace("tally::weight", "weight"),
            ),
            (
                "tally/tests/tally.rs",
                &MACRO_TEST.replace("ledger::", "tally::"),
            ),
            ("ledger/src/lib.rs", "pub fn unrelated() {}\n"),
        ],
    )?)
}

/// Six wrappers deep, past `MAX_TRANSITIVE_DEPTH`, so the deep-transitive
/// route supplies the witness.
fn deep_chain(final_call: &str) -> String {
    let mut source = String::new();
    for hop in 1..6 {
        source.push_str(&format!(
            "pub fn hop{hop}(count: u32) -> u32 {{\n    hop{}(count)\n}}\n",
            hop + 1
        ));
    }
    source.push_str(&format!(
        "pub fn hop6(count: u32) -> u32 {{\n    {final_call}(count)\n}}\n"
    ));
    source
}

const DEEP_TEST: &str =
    "#[test]\nfn hop_triples_the_count() {\n    assert_eq!(ledger::hop1(5), 15);\n}\n";

#[test]
fn a_deep_wrapper_chain_in_another_package_names_the_reach_limit() -> Result<(), String> {
    let found = findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            ("tally/lib/core.rs", TALLY_LIB),
            ("ledger/src/lib.rs", &deep_chain("tally::weight")),
            ("ledger/tests/ledger.rs", DEEP_TEST),
        ],
    )?;
    assert_route_limited(&found, "TransitiveReachUnresolved")
}

#[test]
fn a_deep_wrapper_chain_in_the_owners_own_package_reads_weakly_exposed() -> Result<(), String> {
    assert_tested_caller_chain(&findings_with(
        CUSTOM_LIB_MANIFEST,
        "tally/lib/core.rs",
        &[
            (
                "tally/lib/core.rs",
                &format!(
                    "pub fn weight(count: u32) -> u32 {{\n    3 * count\n}}\n{}",
                    deep_chain("weight")
                ),
            ),
            (
                "tally/tests/tally.rs",
                &DEEP_TEST.replace("ledger::", "tally::"),
            ),
            ("ledger/src/lib.rs", "pub fn unrelated() {}\n"),
        ],
    )?)
}

/// #14970: the eligible dependent wrapper in `ledger` enters two hops from
/// the owner (`heavy -> bridge -> weight`). An unrelated package `zeta` has a
/// nearer one-hop namesake chain (`near -> weight`, its own `weight`) that
/// the cross-package rule refuses. Ranking by depth must not let the refused
/// nearer witness hide the eligible one, so the limit stays.
#[test]
fn a_nearer_unrelated_namesake_does_not_hide_the_dependent_wrapper() -> Result<(), String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"tally\", \"ledger\", \"zeta\"]\nresolver = \"2\"\n",
    )?;
    scratch.write("tally/Cargo.toml", CUSTOM_LIB_MANIFEST)?;
    scratch.write("tally/lib/core.rs", TALLY_LIB)?;
    scratch.write("ledger/Cargo.toml", LEDGER_MANIFEST)?;
    scratch.write(
        "ledger/src/lib.rs",
        "pub fn heavy(count: u32) -> u32 {\n    bridge(count)\n}\nfn bridge(count: u32) -> u32 {\n    tally::weight(count)\n}\n",
    )?;
    scratch.write(
        "ledger/tests/ledger.rs",
        "#[test]\nfn heavy_triples_the_count() {\n    assert_eq!(ledger::heavy(5), 15);\n}\n",
    )?;
    scratch.write(
        "zeta/Cargo.toml",
        "[package]\nname = \"zeta\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )?;
    scratch.write(
        "zeta/src/lib.rs",
        "pub fn weight(count: u32) -> u32 {\n    count\n}\npub fn near(count: u32) -> u32 {\n    weight(count)\n}\n",
    )?;
    scratch.write(
        "zeta/tests/zeta.rs",
        "#[test]\nfn near_keeps_the_count() {\n    assert_eq!(zeta::near(5), 5);\n}\n",
    )?;
    scratch.write(
        "change.diff",
        &DIFF.replace("tally/src/lib.rs", "tally/lib/core.rs"),
    )?;
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let found: Vec<Finding> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == 2)
        .collect();
    let summary: Vec<_> = found
        .iter()
        .map(|finding| {
            (
                finding.class.as_str(),
                limit(finding),
                finding
                    .evidence
                    .iter()
                    .find(|line| line.contains("may lead here"))
                    .cloned(),
            )
        })
        .collect();
    let named = found.iter().any(|finding| {
        finding.class == ExposureClass::ReachableUnrevealed
            && limit(finding).is_some()
            && finding
                .evidence
                .iter()
                .any(|line| line.contains("heavy_triples_the_count"))
    });
    if !named {
        return Err(format!(
            "expected the limit named through the ledger wrapper, got {summary:?}"
        ));
    }
    Ok(())
}
