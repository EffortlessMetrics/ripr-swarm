//! Gate on the file lists Cargo would ship for the published crates.
//!
//! `cargo package -p ripr --list` / `-p ripr-contract --list` must not carry
//! test-only sources: the `src/testing/**` support tree, out-of-line unit-test
//! modules (`tests.rs`, `tests/**`, `*_tests.rs`, `*_tests/**`), corpus-test
//! modules (`corpus_tests`) or Kani proof modules (`kani_proofs`, `*_kani.rs`,
//! `kani_smoke.rs`). Those files inflate
//! the crates.io upload, can push it over the size limit, and ship test
//! scaffolding to downstream consumers. Fail-closed: a package list that
//! cannot be obtained or is empty is a violation, never a silent pass.
//!
//! A bare name heuristic false-positives on production modules whose names
//! merely end in `_tests.rs` (they extract or index *other* code's tests).
//! Those are exempted only through the exact-path, per-package
//! [`PRODUCTION_ALLOWLIST`] below, each entry carrying its reason; the list
//! mirrors the re-inclusions after `!src/**/*_tests.rs` in
//! `crates/ripr/Cargo.toml`. Any other `*_tests.rs` — including a new
//! production module not yet allowlisted — is still flagged, so the gate
//! stays fail-closed and adding an entry is a deliberate, reviewed act.
//! The same exact-prefix care applies to directory modules: children of a
//! `*_tests/` directory are test-only even when their own basenames are clean
//! (a `#[cfg(test)] mod bool_oracle_tests;` ships its
//! `bool_oracle_tests/*.rs` children past a basename-only rule), except
//! children of a verified directory-owning production module's own directory
//! (`related_tests/**`, `owners_tests/**`, `doctest_tests/**` under their allowlisted
//! `*_tests.rs` files), which are production submodules. The waiver applies
//! only when the triggering `*_tests` directory component is exactly that
//! owned directory: a nested `*_tests/` or `tests/` descendant inside it is
//! still flagged, and file-only allowlisted modules own no directory
//! waiver. Basename rules still fire inside those production directories.
//! `tests/**` is likewise scoped to the crate root and `src/**`: the
//! `examples/*/tests/**` trees are shipped deliberately (see the `ripr`
//! manifest) as the analyzable sample workspace, not as this crate's tests.
//!
//! The gate also estimates the size of the `ripr` crate the publish stage
//! would package and fails above a budget below the crates.io upload limit
//! (`package_content/upload_size.rs`, #20334).

mod upload_size;

use crate::{FixKind, PolicyReportSpec, finish_policy_report};

const PACKAGES: &[&str] = &["ripr", "ripr-contract"];

/// Production sources exempt from the `*_tests.rs` rule, as
/// `(package, path, reason)`. Exact paths only — no globs — and scoped to
/// the package that actually declares the module without `#[cfg(test)]`.
/// Keep in sync with the re-included paths in `crates/ripr/Cargo.toml`;
/// `production_allowlist_mirrors_manifest_reinclusions` pins that sync.
const PRODUCTION_ALLOWLIST: &[(&str, &str, &str)] = &[
    (
        "ripr",
        "src/analysis/classify/related_tests.rs",
        "unconditional `mod related_tests;` in classify/mod.rs, re-exported for production classification (RelatedTestCandidateIndex)",
    ),
    (
        "ripr",
        "src/analysis/executable_tests.rs",
        "unconditional `mod executable_tests;` in analysis/mod.rs; its executable-test name/body readers are called by the production focused-run edit coverage path in app/focused_run (#16311)",
    ),
    (
        "ripr",
        "src/analysis/facts/macro_generated_tests.rs",
        "unconditional module in facts/mod.rs; register_macro_generated_tests is called on the production fact path",
    ),
    (
        "ripr",
        "src/analysis/facts/parameterized_tests.rs",
        "unconditional module in facts/mod.rs; promote_explicit_test_case_functions is called on the production fact path",
    ),
    (
        "ripr",
        "src/analysis/language/python/doctest_tests.rs",
        "unconditional module in language/python.rs; extracts Python doctest facts for production analysis",
    ),
    (
        "ripr",
        "src/analysis/language/python/owners_tests.rs",
        "unconditional module in language/python.rs; name means Python owners+tests extraction (extract_owners/extract_tests), used by production source-facts code",
    ),
    (
        "ripr",
        "src/analysis/language/python/related_tests.rs",
        "unconditional module in language/python.rs; production related-test lookup for Python analysis",
    ),
    (
        "ripr",
        "src/analysis/language/rust/program_tests.rs",
        "unconditional `mod program_tests;` in language/rust/mod.rs; names the program-run limit",
    ),
    (
        "ripr",
        "src/analysis/language/rust/trait_value_tests.rs",
        "unconditional `mod trait_value_tests;` in language/rust/mod.rs; names the trait-run limit",
    ),
    (
        "ripr",
        "src/analysis/language/typescript/related_tests.rs",
        "unconditional pub(crate) module in typescript/mod.rs; production related-test lookup for TypeScript analysis",
    ),
    (
        "ripr",
        "src/analysis/test_grip_evidence/related_tests.rs",
        "unconditional module in test_grip_evidence.rs; find_related_tests_with_context is production test-grip evidence",
    ),
];

/// Verified directory-owning entries from [`PRODUCTION_ALLOWLIST`], as
/// `(package, directory)`. Only these modules own a same-stem directory on
/// disk whose clean-named children are production submodules; the other
/// allowlisted modules are file-only and derive no directory waiver.
const PRODUCTION_DIRECTORY_ALLOWLIST: &[(&str, &str)] = &[
    ("ripr", "src/analysis/classify/related_tests"),
    ("ripr", "src/analysis/language/python/doctest_tests"),
    ("ripr", "src/analysis/language/python/owners_tests"),
    ("ripr", "src/analysis/language/python/related_tests"),
    ("ripr", "src/analysis/language/typescript/related_tests"),
    ("ripr", "src/analysis/test_grip_evidence/related_tests"),
];

pub(crate) fn check_package_content() -> Result<(), String> {
    let mut violations = Vec::new();
    // The package list names files relative to the crate directory; read
    // them from this checkout, not the process working directory.
    let crates_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|root| root.join("crates"));
    for package in PACKAGES {
        let package_list = crate::run_output(
            "cargo",
            &["package", "-p", package, "--list", "--allow-dirty"],
        );
        if let (Ok(list), Some(crates_dir)) = (&package_list, &crates_dir) {
            let members = listed_members(&crates_dir.join(package), list);
            violations.extend(package_module_violations(package, &members));
            if *package == upload_size::SIZED_PACKAGE {
                violations.extend(upload_size::upload_size_violations(&members));
            }
        }
        collect_package_violations(package, package_list, &mut violations);
    }
    if crates_dir.is_none() {
        violations.push(
            "the workspace root cannot be resolved from the xtask manifest, so packaged module declarations were not checked".to_string(),
        );
    }
    finish_policy_report(report_spec(), &violations)
}

/// Fold one package listing into `violations`. A failed listing is itself a
/// violation, never an early exit: the report must still be written for this
/// run and findings from the other package must not be lost.
fn collect_package_violations(
    package: &str,
    package_list: Result<String, String>,
    violations: &mut Vec<String>,
) {
    match package_list {
        Ok(list) => violations.extend(package_content_violations(package, &list)),
        Err(err) => violations.push(format!(
            "`cargo package -p {package} --list` failed; packaged content cannot be judged without the list cargo would ship: {err}"
        )),
    }
}

/// Reads each listed package member from the working tree under `root`.
/// Members cargo generates (`Cargo.toml.orig`, `.cargo_vcs_info.json`) are
/// not on disk and are skipped; the module graph only reads `.rs` sources.
fn listed_members(
    root: &std::path::Path,
    package_list: &str,
) -> std::collections::BTreeMap<String, Vec<u8>> {
    package_list
        .lines()
        .map(normalize_slashes)
        .filter(|path| !path.is_empty())
        .filter_map(|path| {
            std::fs::read(root.join(&path))
                .ok()
                .map(|bytes| (path, bytes))
        })
        .collect()
}

/// The rehearsal's module graph catches both missing production files and
/// shipped test-only modules with otherwise ordinary names.
pub(crate) fn package_module_violations(
    package: &str,
    members: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Vec<String> {
    match crate::source_package_contents::listed_module_findings(members) {
        Ok(findings) => findings
            .missing_production
            .into_iter()
            .map(|path| {
                format!(
                    "{package}: `{path}` is declared by a production module but the package leaves it out, so the published crate cannot compile; re-include it in crates/{package}/Cargo.toml (and PRODUCTION_ALLOWLIST if it is named `*_tests.rs`)"
                )
            })
            .chain(
                findings
                    .listed_test_only
                    .into_iter()
                    .filter(|path| forbidden_listed_path(package, path).is_none())
                    .map(|path| format!(
                        "{package}: the package includes `{path}`, a module compiled only in test or Kani builds; exclude it in crates/{package}/Cargo.toml"
                    )),
            )
            .collect(),
        Err(err) => vec![format!(
            "{package}: the packaged module graph cannot be read: {err}"
        )],
    }
}

fn report_spec() -> PolicyReportSpec<'static> {
    PolicyReportSpec {
        report_file: "package-content.md",
        check: "check-package-content",
        why_it_matters: "the `.crate` Cargo ships must contain only production sources. Test-only modules (`src/testing/**`, `tests.rs`, `tests/**`, `*_tests.rs`, `*_tests/**`, `corpus_tests`, `kani_proofs`, `*_kani.rs`) inflate the upload toward the crates.io size limit and ship test scaffolding downstream. Production modules named `*_tests.rs` (and their submodule directories) are exempt only via the exact-path allowlist in package_content.rs.",
        fix_kind: FixKind::AuthorDecisionRequired,
        recommended_fixes: &[
            "Exclude test-only paths from the crate `include` list in its Cargo.toml (negated patterns after the production includes), or move the test-only code behind the publish stage.",
            "If a flagged `*_tests.rs` file is production code (declared without #[cfg(test)] and called from production code), add its exact path with a reason to PRODUCTION_ALLOWLIST in xtask/src/policy/package_content.rs and re-include it explicitly in the crate Cargo.toml after the exclusion, as the existing production `*_tests.rs` modules do; otherwise exclude it from the package.",
            "Keep `src/testing/**` helpers out of the packaged `src/**` glob.",
            "If the estimated published crate is over the upload budget, reduce what `crates/ripr` packages (the publish stage in xtask/src/publish_stage.rs already blanks comments and strips inline tests), then confirm the exact size with `cargo xtask publish-dry-run`.",
        ],
        rerun_command: "cargo xtask check-package-content",
        exception_template: None,
    }
}

/// Pure classifier over one `cargo package --list` output, so synthetic list
/// fixtures can pin the contract without invoking Cargo.
pub(crate) fn package_content_violations(package: &str, package_list: &str) -> Vec<String> {
    let listed: Vec<String> = package_list
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(normalize_slashes)
        .collect();
    if listed.is_empty() {
        return vec![format!(
            "`cargo package -p {package} --list` produced no files; packaged content cannot be judged from an empty list"
        )];
    }
    listed
        .iter()
        .filter_map(|path| {
            let rule = forbidden_listed_path(package, path)?;
            Some(format!(
                "`cargo package -p {package} --list` includes forbidden test-only path `{path}` ({rule}); test-only sources must not ship in the published crate"
            ))
        })
        .collect()
}

fn forbidden_listed_path(package: &str, path: &str) -> Option<&'static str> {
    if is_allowlisted_production(package, path) {
        return None;
    }
    let rule = forbidden_rule(path)?;
    // Only a verified directory owner waives the matching directory rule.
    if rule == TESTS_DIR_RULE && is_under_allowlisted_production_dir(package, path) {
        return None;
    }
    Some(rule)
}

const TESTS_DIR_RULE: &str = "*_tests/** directory";

fn is_allowlisted_production(package: &str, path: &str) -> bool {
    PRODUCTION_ALLOWLIST
        .iter()
        .any(|(pkg, allowed, _reason)| *pkg == package && *allowed == path)
}

/// True when `path` lies inside a verified directory-owning production
/// module's directory and the triggering test-directory component is
/// exactly that directory. Exact directory-plus-slash prefix,
/// package-scoped: a sibling such as `related_tests_extra_tests/` does not
/// match, a descendant `*_tests/` or `tests/` directory inside the owned
/// directory is a new triggering component and is not waived, and
/// file-only allowlisted modules own no directory waiver.
fn is_under_allowlisted_production_dir(package: &str, path: &str) -> bool {
    PRODUCTION_DIRECTORY_ALLOWLIST.iter().any(|(pkg, dir)| {
        if *pkg != package {
            return false;
        }
        let Some(rest) = path.strip_prefix(&format!("{dir}/")) else {
            return false;
        };
        let components: Vec<&str> = rest.split('/').filter(|c| !c.is_empty()).collect();
        let parents = &components[..components.len().saturating_sub(1)];
        !parents
            .iter()
            .any(|c| *c == "tests" || c.ends_with("_tests"))
    })
}

fn normalize_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

fn forbidden_rule(path: &str) -> Option<&'static str> {
    let components: Vec<&str> = path.split('/').filter(|c| !c.is_empty()).collect();
    let basename = components.last().copied().unwrap_or("");
    if components.first().copied() == Some("src") && components.get(1).copied() == Some("testing") {
        return Some("src/testing/**");
    }
    if components.iter().any(|c| c.contains("corpus_tests")) {
        return Some("corpus_tests path");
    }
    if components
        .iter()
        .any(|c| *c == "kani_proofs" || *c == "kani_proofs.rs")
    {
        return Some("kani_proofs path");
    }
    // Kani harnesses renamed through `#[path]` (`#[cfg(kani)] mod kani_proofs`
    // backed by `causal_delta_kani.rs`) and the crate-root smoke harness keep
    // proof-only code under names the `kani_proofs` component never matches.
    // Production Kani reporting code (`kani_report.rs`, `kani_import.rs`)
    // matches neither shape and stays shippable.
    if basename.ends_with("_kani.rs") || basename == "kani_smoke.rs" {
        return Some("Kani proof file");
    }
    if basename == "tests.rs" {
        return Some("tests.rs module");
    }
    if basename.ends_with("_tests.rs") {
        return Some("*_tests.rs module");
    }
    // Directory modules: children of a `*_tests/` directory are test-only
    // even with clean basenames (`#[cfg(test)] mod bool_oracle_tests;` ->
    // `bool_oracle_tests/parametrized_names.rs`). After the basename rules
    // so `*_tests.rs`/`tests.rs` children keep their specific rule, and so
    // the production-directory waiver in `package_content_violations` only
    // ever waives this directory rule.
    if components[..components.len().saturating_sub(1)]
        .iter()
        .any(|c| c.ends_with("_tests"))
    {
        return Some(TESTS_DIR_RULE);
    }
    // Only this crate's own test trees: a crate-root `tests/**` or a
    // `src/**/tests/**`. `examples/*/tests/**` is the deliberately shipped
    // sample workspace, not this crate's tests.
    let parents = &components[..components.len().saturating_sub(1)];
    if components.first().copied() == Some("tests")
        || (components.first().copied() == Some("src") && parents.contains(&"tests"))
    {
        return Some("tests/** path");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAN_LIST: &str = "\
Cargo.toml
Cargo.toml.orig
README.md
build.rs
src/lib.rs
src/main.rs
src/analysis/mod.rs
src/analysis/facts/doctests.rs
src/domain/mod.rs
examples/sample/src/lib.rs
LICENSE-MIT
";

    /// Every allowlisted production `*_tests.rs` path, as `cargo package`
    /// would list it for `ripr`. These are the negative control: production
    /// code with a test-shaped name must not be flagged.
    const PRODUCTION_LIST: &str = "\
src/analysis/classify/related_tests.rs
src/analysis/executable_tests.rs
src/analysis/facts/macro_generated_tests.rs
src/analysis/facts/parameterized_tests.rs
src/analysis/language/python/doctest_tests.rs
src/analysis/language/python/owners_tests.rs
src/analysis/language/python/related_tests.rs
src/analysis/language/typescript/related_tests.rs
src/analysis/test_grip_evidence/related_tests.rs
examples/sample/tests/pricing.rs
";

    const VIOLATING_LIST: &str = "\
Cargo.toml
src/lib.rs
src/testing/mod.rs
src/testing/fixture_git.rs
src/domain/tests.rs
src/domain/identity/tests.rs
src/analysis/widget_tests.rs
src/domain/refusal_remedy_corpus_tests.rs
src/analysis/classify/decision/kani_proofs.rs
src\\testing\\cwd_lock.rs
tests/integration.rs
";

    fn members(files: &[(&str, &str)]) -> std::collections::BTreeMap<String, Vec<u8>> {
        files
            .iter()
            .map(|(path, text)| ((*path).to_string(), text.as_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn a_production_module_left_out_of_the_package_is_a_violation() {
        let listed = members(&[
            ("src/lib.rs", "mod kept;\nmod executable_tests;\n"),
            ("src/kept.rs", "pub fn f() {}\n"),
        ]);
        let violations = package_module_violations("ripr", &listed);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(
            violations[0].contains("`src/executable_tests.rs`"),
            "{violations:?}"
        );
    }

    #[test]
    fn a_test_only_module_left_out_of_the_package_is_not_a_violation() {
        let listed = members(&[
            ("src/lib.rs", "mod kept;\n#[cfg(test)]\nmod widget_tests;\n"),
            ("src/kept.rs", "pub fn f() {}\n"),
        ]);
        assert_eq!(
            package_module_violations("ripr", &listed),
            Vec::<String>::new()
        );
    }

    #[test]
    fn ordinary_names_do_not_hide_shipped_test_only_modules() {
        let listed = members(&[
            ("src/lib.rs", "mod reveal;\n"),
            (
                "src/reveal.rs",
                "#[cfg(any(test, kani))] mod cap_contract;\nmod normal;\n#[cfg(test)] mod fixture_tests;\n",
            ),
            ("src/reveal/cap_contract.rs", "fn proof() {}\n"),
            ("src/reveal/normal.rs", "pub fn product() {}\n"),
            ("src/reveal/fixture_tests.rs", "fn test_case() {}\n"),
            ("examples/sample/tests/pricing.rs", "fn example() {}\n"),
        ]);
        let violations = package_module_violations("ripr", &listed);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(
            violations[0].contains("`src/reveal/cap_contract.rs`"),
            "{violations:?}"
        );

        // A listed path with a separate production owner is not test-only.
        let mut production_owned = listed;
        production_owned.insert(
            "src/reveal.rs".to_string(),
            b"#[cfg(not(any(test, kani)))] mod cap_contract;\n#[cfg(any(test, kani))] mod cap_contract;\nmod normal;\n".to_vec(),
        );
        assert!(package_module_violations("ripr", &production_owned).is_empty());
    }

    #[test]
    fn inner_cfg_does_not_hide_files_required_by_production() {
        // The outer mod is unconditional: rustc needs the file in order to
        // see its inner cfg. Independently, production consumes its bytes.
        for root in [
            "mod cap;\n",
            "pub const DOC: &str = include_str!(\"cap.rs\");\nmod cap;\n",
        ] {
            let listed = members(&[
                ("src/lib.rs", root),
                ("src/cap.rs", "#![cfg(any(test, kani))]\nfn proof() {}\n"),
            ]);
            let findings = package_module_violations("ripr", &listed);
            assert!(findings.is_empty(), "{findings:?}");
        }
    }

    #[test]
    fn clean_list_has_no_violations() {
        assert_eq!(
            package_content_violations("ripr", CLEAN_LIST),
            Vec::<String>::new()
        );
        // `doctests.rs` is production (doc-test facts), not a test module.
        assert!(forbidden_rule("src/analysis/facts/doctests.rs").is_none());
    }

    #[test]
    fn production_tests_named_modules_are_not_flagged() {
        // Negative control: each allowlisted production `*_tests.rs` module
        // (and the deliberately shipped sample-workspace test) passes.
        assert_eq!(
            package_content_violations("ripr", PRODUCTION_LIST),
            Vec::<String>::new(),
        );
        for (_package, path, reason) in PRODUCTION_ALLOWLIST {
            assert!(!reason.is_empty(), "allowlist entry {path} needs a reason");
            assert_eq!(
                package_content_violations("ripr", path),
                Vec::<String>::new(),
                "allowlisted production path {path} must not be flagged"
            );
        }
    }

    #[test]
    fn production_allowlist_is_package_scoped_and_exact() {
        // The same path under the other published crate is not production
        // there, so it stays flagged (fail-closed, no cross-package leak).
        let violations =
            package_content_violations("ripr-contract", "src/analysis/classify/related_tests.rs\n");
        assert_eq!(violations.len(), 1, "{violations:?}");
        // A near-miss name is not the allowlisted path.
        let violations =
            package_content_violations("ripr", "src/analysis/classify/extra_tests.rs\n");
        assert_eq!(violations.len(), 1, "{violations:?}");
    }

    #[test]
    fn cfg_test_directory_module_children_are_flagged() {
        // `#[cfg(test)] mod bool_oracle_tests;` (python.rs) ships its
        // directory children past the basename rules: neither basename ends
        // in `_tests.rs`. The directory component must flag both.
        let list = "\
src/analysis/language/python/bool_oracle_tests/parametrized_names.rs
src/analysis/language/python/bool_oracle_tests/patch_scope_controls.rs
";
        let violations = package_content_violations("ripr", list);
        assert_eq!(violations.len(), 2, "{violations:?}");
        assert!(violations.iter().all(|v| v.contains(TESTS_DIR_RULE)));
        // Nested clean-named children and other packages behave the same.
        for (package, path) in [
            (
                "ripr",
                "src/analysis/language/python/bool_oracle_tests/nested/deep.rs",
            ),
            ("ripr-contract", "src/domain/widget_tests/helper.rs"),
            (
                "ripr",
                "src/lsp/backend/delivery_selection_parity_tests/helper.rs",
            ),
        ] {
            assert_eq!(
                package_content_violations(package, path).len(),
                1,
                "{package} {path}"
            );
        }
    }

    #[test]
    fn production_tests_directory_children_are_not_flagged() {
        // Production `*_tests.rs` modules own same-stem directories whose
        // clean-named children are production submodules and ship today.
        let list = "\
src/analysis/classify/related_tests/dispatch_target.rs
src/analysis/classify/related_tests/fmt_live.rs
src/analysis/language/python/owners_tests/route_body.rs
src/analysis/language/python/related_tests/dunder_entries.rs
src/analysis/language/python/related_tests/route_response.rs
src/analysis/test_grip_evidence/related_tests/context.rs
src/analysis/test_grip_evidence/related_tests/visibility.rs
";
        assert_eq!(
            package_content_violations("ripr", list),
            Vec::<String>::new()
        );
        // Exact-prefix care: a sibling `*_tests` directory that merely
        // shares the allowlisted stem string is not the owned directory.
        assert_eq!(
            package_content_violations(
                "ripr",
                "src/analysis/language/python/related_tests_extra_tests/helper.rs\n"
            )
            .len(),
            1
        );
        // Package scoping: the same production directory under the other
        // crate is not allowlisted there.
        assert_eq!(
            package_content_violations(
                "ripr-contract",
                "src/analysis/classify/related_tests/dispatch_target.rs\n"
            )
            .len(),
            1
        );
        // Basename rules still fire inside production directories.
        for path in [
            "src/analysis/language/python/owners_tests/tests.rs",
            "src/analysis/language/python/related_tests/hidden_code_scan_tests.rs",
            "src/analysis/classify/related_tests/dispatch_target/tests.rs",
        ] {
            assert_eq!(
                package_content_violations("ripr", path).len(),
                1,
                "{path} must stay flagged by its basename rule"
            );
        }
    }

    #[test]
    fn tests_dir_waiver_requires_exact_directory_owning_module() {
        // The waiver applies only when the triggering `*_tests` directory
        // component is exactly a verified directory-owning production
        // directory. A nested test directory inside it, and any child of a
        // file-only allowlisted module, must still flag.
        for path in [
            // Nested `*_tests` / `tests` descendants of an owned directory.
            "src/analysis/classify/related_tests/evil_tests/clean.rs",
            "src/analysis/classify/related_tests/tests/clean.rs",
            "src/analysis/classify/related_tests/nested_tests/deep/clean.rs",
            "src/analysis/language/python/related_tests/evil_tests/clean.rs",
            "src/analysis/language/python/owners_tests/tests/clean.rs",
            "src/analysis/test_grip_evidence/related_tests/nested_tests/deep/clean.rs",
            "src/analysis/language/typescript/related_tests/evil_tests/clean.rs",
            // File-only allowlisted modules own no directory waiver.
            "src/analysis/facts/macro_generated_tests/clean.rs",
            "src/analysis/facts/parameterized_tests/clean.rs",
            "src/analysis/executable_tests/clean.rs",
            "src/analysis/language/python/doctest_tests/evil_tests/clean.rs",
            // Backslash spellings of the same probes.
            "src\\analysis\\classify\\related_tests\\evil_tests\\clean.rs",
            "src\\analysis\\facts\\macro_generated_tests\\clean.rs",
            "src\\analysis\\executable_tests\\clean.rs",
        ] {
            let violations = package_content_violations("ripr", path);
            assert_eq!(violations.len(), 1, "{path} must flag: {violations:?}");
        }
        // Direct clean-named children (including clean subdirectories) of
        // each verified directory-owning module remain unflagged.
        for path in [
            "src/analysis/classify/related_tests/clean.rs",
            "src/analysis/language/python/doctest_tests/glob.rs",
            "src/analysis/language/python/owners_tests/clean.rs",
            "src/analysis/language/python/related_tests/clean.rs",
            "src/analysis/language/typescript/related_tests/default_spy_modules.rs",
            "src/analysis/test_grip_evidence/related_tests/clean.rs",
            "src/analysis/classify/related_tests/subdir/clean.rs",
        ] {
            assert_eq!(
                package_content_violations("ripr", path),
                Vec::<String>::new(),
                "{path} must not flag"
            );
        }
        // Directory waiver stays package-scoped.
        assert_eq!(
            package_content_violations(
                "ripr-contract",
                "src/analysis/classify/related_tests/clean.rs\n"
            )
            .len(),
            1
        );
    }

    #[test]
    fn backslash_directory_module_paths_are_flagged() {
        for (list, want) in [
            (
                "src\\analysis\\language\\python\\bool_oracle_tests\\parametrized_names.rs\n",
                1,
            ),
            (
                "src\\analysis\\language\\python\\bool_oracle_tests\\patch_scope_controls.rs\n",
                1,
            ),
            (
                "src\\analysis\\classify\\related_tests\\dispatch_target.rs\n",
                0,
            ),
            (
                "src\\analysis\\language\\python\\owners_tests\\route_body.rs\n",
                0,
            ),
            (
                "src\\analysis\\language\\python\\related_tests\\dunder_entries.rs\n",
                0,
            ),
        ] {
            assert_eq!(
                package_content_violations("ripr", list).len(),
                want,
                "list={list:?}"
            );
        }
    }

    #[test]
    fn production_allowlist_mirrors_manifest_reinclusions() -> Result<(), String> {
        // The allowlist and the manifest re-inclusions after
        // `!src/**/*_tests.rs` are two spellings of one decision; drift
        // between them means the packaged crate either drops production
        // code or ships a module the gate still flags.
        let manifest = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/ripr/Cargo.toml"),
        )
        .map_err(|err| format!("ripr manifest must be readable from the xtask test: {err}"))?;
        for (package, path, _reason) in PRODUCTION_ALLOWLIST {
            assert_eq!(*package, "ripr");
            assert!(
                manifest.contains(&format!("\"{path}\"")),
                "allowlisted {path} is not re-included in crates/ripr/Cargo.toml"
            );
        }
        Ok(())
    }

    #[test]
    fn violating_list_flags_every_category() {
        let violations = package_content_violations("ripr", VIOLATING_LIST);
        // 9 violating paths (all but Cargo.toml and src/lib.rs), one each.
        // `src/analysis/widget_tests.rs` is the true test-only positive: a
        // `*_tests.rs` that is not on the production allowlist.
        assert_eq!(violations.len(), 9, "{violations:?}");
        for needle in [
            "src/testing/mod.rs",
            "src/testing/fixture_git.rs",
            "src/domain/tests.rs",
            "src/domain/identity/tests.rs",
            "src/analysis/widget_tests.rs",
            "src/domain/refusal_remedy_corpus_tests.rs",
            "src/analysis/classify/decision/kani_proofs.rs",
            "src/testing/cwd_lock.rs",
            "tests/integration.rs",
        ] {
            assert!(
                violations.iter().any(|v| v.contains(needle)),
                "missing violation for {needle}: {violations:?}"
            );
        }
        assert!(
            violations
                .iter()
                .all(|v| v.contains("cargo package -p ripr --list"))
        );
    }

    #[test]
    fn backslash_paths_are_classified_like_forward_slash_paths() {
        for (list, want) in [
            ("src\\domain\\widget_tests.rs\n", 1),
            ("src\\testing\\fixture.rs\n", 1),
            ("src\\domain\\tests.rs\n", 1),
            ("tests\\integration.rs\n", 1),
            ("examples\\sample\\tests\\pricing.rs\n", 0),
            ("src\\analysis\\classify\\related_tests.rs\n", 0),
        ] {
            assert_eq!(
                package_content_violations("ripr", list).len(),
                want,
                "list={list:?}"
            );
        }
    }

    #[test]
    fn renamed_kani_proofs_are_flagged_in_both_crates() {
        // `#[cfg(kani)] #[path = "causal_delta_kani.rs"] mod kani_proofs;` and
        // its siblings ship under proof names, not `kani_proofs` components.
        for (package, path) in [
            ("ripr-contract", "src/domain/causal_delta_kani.rs"),
            ("ripr-contract", "src/domain/probe_kani.rs"),
            ("ripr-contract", "src/bounded_input_kani.rs"),
            ("ripr", "src/analysis/diff/parse/hunk_kani.rs"),
            ("ripr", "src/kani_smoke.rs"),
            ("ripr", "src\\terminal_text_kani.rs"),
        ] {
            let violations = package_content_violations(package, path);
            assert_eq!(violations.len(), 1, "{package} {path}: {violations:?}");
            assert!(violations[0].contains("Kani proof file"), "{violations:?}");
        }
        // Production Kani reporting code is not a proof harness.
        for path in ["src/output/kani_report.rs", "src/app/kani_import.rs"] {
            assert_eq!(
                package_content_violations("ripr", path),
                Vec::<String>::new(),
                "{path} is production Kani reporting code"
            );
        }
    }

    #[test]
    fn failed_listing_becomes_a_violation_without_losing_other_findings() {
        let mut violations = Vec::new();
        collect_package_violations(
            "ripr",
            Ok("src/testing/mod.rs\n".to_owned()),
            &mut violations,
        );
        collect_package_violations(
            "ripr-contract",
            Err("cargo exited with code 101".to_owned()),
            &mut violations,
        );
        assert_eq!(violations.len(), 2, "{violations:?}");
        assert!(
            violations[0].contains("src/testing/mod.rs"),
            "{violations:?}"
        );
        assert!(
            violations[1].contains("ripr-contract") && violations[1].contains("failed"),
            "{violations:?}"
        );
    }

    #[test]
    fn empty_list_fails_closed() {
        let violations = package_content_violations("ripr-contract", "  \n\n");
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("no files"));
    }

    #[test]
    fn contract_package_name_is_reported() {
        let violations = package_content_violations("ripr-contract", "src/domain/tests.rs\n");
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("ripr-contract"));
    }
}
