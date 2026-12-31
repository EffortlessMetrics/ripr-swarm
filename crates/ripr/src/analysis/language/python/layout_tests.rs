#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Project-relative module names (`related_tests::apply_project_module_names`),
//! established end to end through `analyze_diff`: a module of a nested Python
//! project is imported by its project-relative name (`from core import limit`
//! in `svc/b/tests`), and a same-named module of a sibling project is not it.

use super::reexport_tests::analyze_one_line;
use super::*;

const PROJECT: &str = "[project]\nname = \"p\"\nversion = \"0\"\n";
const CORE_PY: &str = "def limit(n):\n    return n > 10\n";
const STRONG_TEST: &str = "from core import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n";

fn classify(label: &str, test_project: &str) -> Result<ExposureClass, String> {
    let test_path = format!("svc/{test_project}/tests/test_core.py");
    let finding = analyze_one_line(
        label,
        &[
            ("svc/a/pyproject.toml", PROJECT),
            ("svc/b/pyproject.toml", PROJECT),
            ("svc/a/core.py", CORE_PY),
            ("svc/b/core.py", CORE_PY),
            (&test_path, STRONG_TEST),
        ],
        "svc/a/core.py",
        2,
    )?;
    Ok(finding.class)
}

#[test]
fn a_nested_project_test_importing_a_flat_module_credits_its_own_project() -> Result<(), String> {
    let class = classify("layout-own-project", "a")?;
    if class != ExposureClass::Exposed {
        return Err(format!("own-project strong test gave {class:?}"));
    }
    Ok(())
}

#[test]
fn a_sibling_project_test_importing_the_same_flat_name_credits_nothing() -> Result<(), String> {
    let class = classify("layout-sibling-project", "b")?;
    if class == ExposureClass::Exposed {
        return Err("a sibling project's `core` test credited this project's `core`".to_string());
    }
    Ok(())
}

#[test]
fn a_nested_project_flat_module_without_a_marker_keeps_the_old_behavior() -> Result<(), String> {
    // No project marker: no project-relative name is recorded, so the bare
    // import is not claimed for the module.
    let finding = analyze_one_line(
        "layout-no-marker",
        &[
            ("svc/a/core.py", CORE_PY),
            ("svc/a/tests/test_core.py", STRONG_TEST),
        ],
        "svc/a/core.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("an unmarked nested directory claimed a bare module name".to_string());
    }
    Ok(())
}

#[test]
fn a_rival_definition_import_ending_in_the_project_name_stays_withheld() -> Result<(), String> {
    // `other.core` ends with the owner's project-relative name `core`; the
    // short name must not lift the rival-definition withholding.
    let finding = analyze_one_line(
        "layout-rival-suffix",
        &[
            ("svc/b/pyproject.toml", PROJECT),
            ("svc/b/core.py", CORE_PY),
            ("other/core.py", CORE_PY),
            (
                "tests/test_other.py",
                "from other.core import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n",
            ),
        ],
        "svc/b/core.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("a test of `other.core` credited `svc/b/core.py`".to_string());
    }
    Ok(())
}

#[test]
fn a_sibling_project_package_attribute_call_credits_nothing() -> Result<(), String> {
    // `import pkg` then `pkg.core.limit(...)` in project b names b's own
    // `pkg/core.py`, never project a's.
    let attribute_test = "import pkg\n\n\ndef test_limit():\n    assert pkg.core.limit(10) == False\n    assert pkg.core.limit(11) == True\n";
    for (test_project, own) in [("a", true), ("b", false)] {
        let test_path = format!("svc/{test_project}/tests/test_core.py");
        let finding = analyze_one_line(
            &format!("layout-package-attribute-{test_project}"),
            &[
                ("svc/a/pyproject.toml", PROJECT),
                ("svc/b/pyproject.toml", PROJECT),
                ("svc/a/pkg/__init__.py", ""),
                ("svc/b/pkg/__init__.py", ""),
                ("svc/a/pkg/core.py", CORE_PY),
                ("svc/b/pkg/core.py", CORE_PY),
                (&test_path, attribute_test),
            ],
            "svc/a/pkg/core.py",
            2,
        )?;
        let exposed = finding.class == ExposureClass::Exposed;
        if own != exposed {
            return Err(format!(
                "`pkg.core.limit` test in project {test_project} gave {:?}",
                finding.class
            ));
        }
    }
    Ok(())
}

#[test]
fn a_project_name_without_a_rival_credits_only_tests_inside_the_project() -> Result<(), String> {
    // No other `core` exists, yet a repo-root test importing `core` is not a
    // test of `svc/a/core.py`: the project-relative name is scoped to `svc/a`.
    let finding = analyze_one_line(
        "layout-outside-root",
        &[
            ("svc/a/pyproject.toml", PROJECT),
            ("svc/a/core.py", CORE_PY),
            ("tests/test_core.py", STRONG_TEST),
        ],
        "svc/a/core.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("a test outside `svc/a` credited its project-relative name".to_string());
    }
    Ok(())
}

#[test]
fn a_rival_definition_module_equal_to_the_project_name_stays_withheld() -> Result<(), String> {
    // The rival `x/src/core.py` is importable as `core`, the owner's
    // project-relative name too; a test outside the owner's project importing
    // `from core import limit` is the rival's.
    let finding = analyze_one_line(
        "layout-rival-exact",
        &[
            ("svc/b/pyproject.toml", PROJECT),
            ("svc/b/core.py", CORE_PY),
            ("x/src/core.py", CORE_PY),
            ("x/tests/test_core.py", STRONG_TEST),
        ],
        "svc/b/core.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("a rival `core` test credited `svc/b/core.py`".to_string());
    }
    Ok(())
}

#[test]
fn a_nested_project_lib_module_is_not_its_bare_name() -> Result<(), String> {
    // Inside a project, `lib/core.py` is `lib.core`; `from core import` loads
    // the project's own `core.py`, so it is no evidence for `lib/core.py`.
    let finding = analyze_one_line(
        "layout-nested-lib",
        &[
            ("svc/a/pyproject.toml", PROJECT),
            ("svc/a/core.py", CORE_PY),
            ("svc/a/lib/core.py", CORE_PY),
            ("svc/a/tests/test_core.py", STRONG_TEST),
        ],
        "svc/a/lib/core.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("`from core import` credited `svc/a/lib/core.py`".to_string());
    }
    Ok(())
}

#[test]
fn a_module_beside_a_same_named_package_takes_no_credit_from_the_name() -> Result<(), String> {
    // `pkg.py` and `pkg/__init__.py` in one project both spell `pkg`; Python
    // loads the package, so a `from pkg import` test is not evidence for
    // `pkg.py`.
    let finding = analyze_one_line(
        "layout-module-vs-package",
        &[
            ("svc/a/pyproject.toml", PROJECT),
            ("svc/a/pkg.py", CORE_PY),
            ("svc/a/pkg/__init__.py", CORE_PY),
            (
                "svc/a/tests/test_pkg.py",
                "from pkg import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n",
            ),
        ],
        "svc/a/pkg.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("a `pkg` package test credited the shadowed `pkg.py`".to_string());
    }
    Ok(())
}

#[test]
fn a_lone_nested_project_lib_module_is_not_its_bare_name() -> Result<(), String> {
    // No top-level `core.py` to collide with: the project's `lib/` is still
    // not an import root, so `from core import` names nothing in the project.
    let finding = analyze_one_line(
        "layout-lone-nested-lib",
        &[
            ("svc/a/pyproject.toml", PROJECT),
            ("svc/a/lib/core.py", CORE_PY),
            ("svc/a/tests/test_core.py", STRONG_TEST),
        ],
        "svc/a/lib/core.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("`from core import` credited a lone `svc/a/lib/core.py`".to_string());
    }
    Ok(())
}

const PKG_INIT: &str = "from .core import limit\n";
const PKG_TEST: &str = "from pkg import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n";

fn project_package_files(test_path: &str) -> Vec<(&str, &str)> {
    vec![
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/a/pkg/__init__.py", PKG_INIT),
        ("svc/b/pkg/__init__.py", PKG_INIT),
        ("svc/a/pkg/core.py", CORE_PY),
        ("svc/b/pkg/core.py", CORE_PY),
        (test_path, PKG_TEST),
    ]
}

#[test]
fn a_nested_project_package_reexport_resolves_for_its_own_project() -> Result<(), String> {
    // Positive control for #13737: `svc/a/pkg/__init__.py` re-exports
    // `limit`, so `from pkg import limit` in project a reaches it.
    let finding = analyze_one_line(
        "layout-reexport-own",
        &project_package_files("svc/a/tests/test_core.py"),
        "svc/a/pkg/core.py",
        2,
    )?;
    if finding.class != ExposureClass::Exposed {
        return Err(format!("own-project re-export gave {:?}", finding.class));
    }
    Ok(())
}

#[test]
fn a_sibling_project_package_reexport_credits_nothing() -> Result<(), String> {
    let finding = analyze_one_line(
        "layout-reexport-sibling",
        &project_package_files("svc/b/tests/test_core.py"),
        "svc/a/pkg/core.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("project b's `from pkg import limit` credited project a".to_string());
    }
    Ok(())
}

#[test]
fn a_package_reexport_name_is_not_claimed_outside_every_project() -> Result<(), String> {
    let finding = analyze_one_line(
        "layout-reexport-outside",
        &project_package_files("tests/test_core.py"),
        "svc/a/pkg/core.py",
        2,
    )?;
    if finding.class == ExposureClass::Exposed {
        return Err("a repo-root test credited a project-relative package name".to_string());
    }
    Ok(())
}

/// The folder that holds the package names it for the tests beside it, without a
/// project file too (#23645).
#[test]
fn a_package_reexport_without_a_project_marker_is_named_from_its_folder() -> Result<(), String> {
    let finding = analyze_one_line(
        "layout-reexport-no-marker",
        &[
            ("svc/a/pkg/__init__.py", PKG_INIT),
            ("svc/a/pkg/core.py", CORE_PY),
            ("svc/a/tests/test_core.py", PKG_TEST),
        ],
        "svc/a/pkg/core.py",
        2,
    )?;
    if finding.class != ExposureClass::Exposed {
        return Err(format!(
            "the test beside the package reads {:?}",
            finding.class
        ));
    }
    Ok(())
}

#[test]
fn a_package_reexport_without_a_project_marker_is_not_another_folders() -> Result<(), String> {
    for test in ["tests/test_core.py", "svc/b/tests/test_core.py"] {
        let finding = analyze_one_line(
            "layout-reexport-no-marker-twin",
            &[
                ("svc/a/pkg/__init__.py", PKG_INIT),
                ("svc/a/pkg/core.py", CORE_PY),
                ("svc/b/pkg/__init__.py", PKG_INIT),
                ("svc/b/pkg/core.py", CORE_PY),
                (test, PKG_TEST),
            ],
            "svc/a/pkg/core.py",
            2,
        )?;
        if finding.class == ExposureClass::Exposed {
            return Err(format!("{test} credited one of two packages of the name"));
        }
    }
    Ok(())
}

#[test]
fn a_package_reexport_beside_a_same_named_module_claims_no_bare_name() -> Result<(), String> {
    // `pkg.py` beside `pkg/__init__.py`: the name identifies neither.
    let mut files = project_package_files("svc/a/tests/test_core.py");
    files.push(("svc/a/pkg.py", CORE_PY));
    let finding = analyze_one_line("layout-reexport-twin", &files, "svc/a/pkg/core.py", 2)?;
    if finding.class == ExposureClass::Exposed {
        return Err("a `pkg` name shared with `pkg.py` credited the package".to_string());
    }
    Ok(())
}

/// Repo-scan counterpart: the class `build_repo_evidence` (the production
/// path of repository scans) gives line 2 of `owner_file` (#13737).
pub(super) fn repo_scan_class(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
) -> Result<ExposureClass, String> {
    let root = super::reexport_tests::unique_tempdir(label)?;
    files.iter().try_for_each(|(path, contents)| {
        super::reexport_tests::write_file(&root.join(path), contents)
    })?;
    let input = repo::select_repo_input_with_limit(
        &root,
        repo::RepoWorkingSetLimit {
            limit: 800,
            source: repo::RepoWorkingSetCapSource::Default,
        },
    );
    let evidence = repo::build_repo_evidence(&input, &root);
    let _ = std::fs::remove_dir_all(&root);
    let mut matching = evidence.findings.iter().filter(|finding| {
        finding.probe.location.line == 2
            && normalized_path(&finding.probe.location.file) == owner_file
    });
    let finding = matching
        .next()
        .ok_or_else(|| format!("{label}: no finding for line 2 of {owner_file}"))?;
    if matching.next().is_some() {
        return Err(format!("{label}: more than one finding for {owner_file}:2"));
    }
    Ok(finding.class.clone())
}

fn flat_scan_files(test_project: &str) -> Vec<(&'static str, &'static str)> {
    let test_path = match test_project {
        "a" => "svc/a/tests/test_core.py",
        "b" => "svc/b/tests/test_core.py",
        _ => "tests/test_core.py",
    };
    vec![
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/a/core.py", CORE_PY),
        ("svc/b/core.py", CORE_PY),
        (test_path, STRONG_TEST),
    ]
}

#[test]
fn repo_scan_credits_a_nested_project_test_importing_a_flat_module() -> Result<(), String> {
    let class = repo_scan_class("scan-flat-own", &flat_scan_files("a"), "svc/a/core.py")?;
    if class != ExposureClass::Exposed {
        return Err(format!("own-project strong test gave {class:?}"));
    }
    Ok(())
}

#[test]
fn repo_scan_does_not_credit_a_sibling_project_test_for_a_flat_module() -> Result<(), String> {
    let class = repo_scan_class("scan-flat-sibling", &flat_scan_files("b"), "svc/a/core.py")?;
    if class == ExposureClass::Exposed {
        return Err("a sibling project's `core` test credited svc/a/core.py".to_string());
    }
    Ok(())
}

#[test]
fn repo_scan_does_not_credit_a_test_outside_the_project() -> Result<(), String> {
    let class = repo_scan_class(
        "scan-flat-outside",
        &flat_scan_files("root"),
        "svc/a/core.py",
    )?;
    if class == ExposureClass::Exposed {
        return Err("a repo-root test credited a project-relative name".to_string());
    }
    Ok(())
}

#[test]
fn repo_scan_does_not_credit_a_flat_name_without_a_project_marker() -> Result<(), String> {
    let files = [
        ("svc/a/core.py", CORE_PY),
        ("svc/a/tests/test_core.py", STRONG_TEST),
    ];
    let class = repo_scan_class("scan-no-marker", &files, "svc/a/core.py")?;
    if class == ExposureClass::Exposed {
        return Err("an unmarked project claimed a bare module name".to_string());
    }
    Ok(())
}

#[test]
fn repo_scan_credits_a_package_reexport_to_its_own_project_only() -> Result<(), String> {
    for (test_project, own) in [("a", true), ("b", false)] {
        let test_path = format!("svc/{test_project}/tests/test_core.py");
        let class = repo_scan_class(
            &format!("scan-reexport-{test_project}"),
            &project_package_files(&test_path),
            "svc/a/pkg/core.py",
        )?;
        if own != (class == ExposureClass::Exposed) {
            return Err(format!(
                "`from pkg import limit` in project {test_project} gave {class:?}"
            ));
        }
    }
    Ok(())
}

fn assert_not_exposed_both_modes(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
) -> Result<(), String> {
    let diff = analyze_one_line(&format!("{label}-diff"), files, owner_file, 2)?;
    if diff.class == ExposureClass::Exposed {
        return Err(format!("{label}: diff mode gave Exposed"));
    }
    let scan = repo_scan_class(&format!("{label}-scan"), files, owner_file)?;
    if scan == ExposureClass::Exposed {
        return Err(format!("{label}: repo scan gave Exposed"));
    }
    Ok(())
}

#[test]
fn a_root_package_rival_withholds_a_project_package_reexport_import() -> Result<(), String> {
    // A repo-root `pkg/__init__.py` defines its own `limit`; a root test doing
    // `from pkg import limit` binds that one, not svc/a's re-exported one.
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/a/pkg/__init__.py", PKG_INIT),
        ("svc/a/pkg/core.py", CORE_PY),
        ("pkg/__init__.py", CORE_PY),
        ("tests/test_core.py", PKG_TEST),
    ];
    assert_not_exposed_both_modes("root-package-rival", &files, "svc/a/pkg/core.py")?;
    // "Not Exposed" alone is what the project-root gate gives any test
    // outside the project, so it does not show the rival was recognised
    // (#14083 T1). Binding the rival's `limit` leaves the test unrelated to
    // this owner in diff mode; treating the package name as possibly the
    // owner's own keeps a name-based relation instead.
    let diff = analyze_one_line("root-package-rival-related", &files, "svc/a/pkg/core.py", 2)?;
    if !diff.related_tests.is_empty() {
        return Err(format!(
            "a test bound to the root rival is still related: {:?}",
            diff.related_tests
        ));
    }
    Ok(())
}

#[test]
fn a_test_local_module_shadows_a_flat_project_module_in_both_modes() -> Result<(), String> {
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/a/core.py", CORE_PY),
        ("svc/a/tests/core.py", CORE_PY),
        ("svc/a/tests/test_core.py", STRONG_TEST),
    ];
    assert_not_exposed_both_modes("shadow-flat", &files, "svc/a/core.py")
}

#[test]
fn a_test_local_module_shadows_a_project_package_reexport_in_both_modes() -> Result<(), String> {
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/a/pkg/__init__.py", PKG_INIT),
        ("svc/a/pkg/core.py", CORE_PY),
        ("svc/a/tests/pkg.py", CORE_PY),
        ("svc/a/tests/test_core.py", PKG_TEST),
    ];
    assert_not_exposed_both_modes("shadow-package", &files, "svc/a/pkg/core.py")
}

#[test]
fn a_capped_repo_run_records_no_project_names() -> Result<(), String> {
    for test_project in ["a", "b"] {
        let root = super::reexport_tests::unique_tempdir(&format!("scan-capped-{test_project}"))?;
        for (path, contents) in flat_scan_files(test_project) {
            super::reexport_tests::write_file(&root.join(path), contents)?;
        }
        // Production files take cap priority, so the limit of 3 selects both
        // `core.py` files and the one evidence file that sorts first, the
        // project's `test_core.py`; this extra test file sorts last and is
        // capped. The selected test would credit its own project's `core` if
        // the cap did not withhold project-relative names.
        super::reexport_tests::write_file(
            &root.join("zz/test_extra.py"),
            "def test_extra():\n    assert True\n",
        )?;
        let input = repo::select_repo_input_with_limit(
            &root,
            repo::RepoWorkingSetLimit {
                limit: 3,
                source: repo::RepoWorkingSetCapSource::Default,
            },
        );
        let evidence = repo::build_repo_evidence(&input, &root);
        let _ = std::fs::remove_dir_all(&root);
        if input.counts.capped != 1 || input.counts.selected != 3 {
            return Err(format!(
                "fixture did not select the project test and cap the extra file: {:?}",
                input.counts
            ));
        }
        if !input
            .test_files
            .iter()
            .any(|file| normalized_path(file) == format!("svc/{test_project}/tests/test_core.py"))
        {
            return Err("the project's test file was not selected".to_string());
        }
        if evidence
            .findings
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed)
        {
            return Err(format!(
                "a capped run credited a project-relative name for the project {test_project} test"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_project_root_init_reexport_does_not_relate_a_repo_root_test() -> Result<(), String> {
    // `svc/a/__init__.py` is the project itself; its re-export must not give
    // `svc/a/core.py` a bare name usable by a test outside the project.
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/a/__init__.py", PKG_INIT),
        ("svc/a/core.py", CORE_PY),
        ("tests/test_core.py", STRONG_TEST),
    ];
    assert_not_exposed_both_modes("project-root-init", &files, "svc/a/core.py")
}

/// #14083 T1: the test above stays not-Exposed whether or not the empty name
/// is skipped, so the recorded names are read directly. A project-root
/// `__init__.py` has the empty project-relative name; recording it would let
/// an empty import source stand for the owner.
#[test]
fn a_project_root_init_records_no_empty_module_name() -> Result<(), String> {
    use super::related_tests::{apply_project_module_names, owner_import_modules_for};
    use super::source_facts::extract_source_facts;
    let files: Vec<PathBuf> = ["svc/a/__init__.py", "svc/a/core.py"]
        .iter()
        .map(PathBuf::from)
        .collect();
    let marker = Path::new("svc/a/pyproject.toml");
    // The names a test inside the project may import each owner under.
    let names_of = |path: &str| -> Result<Vec<String>, String> {
        let mut owners = extract_source_facts(Path::new(path), CORE_PY).owners;
        apply_project_module_names(&mut owners, files.iter(), |candidate| candidate == marker);
        let owner = owners
            .first()
            .ok_or_else(|| format!("fixture: no owner extracted from {path}"))?;
        Ok(owner_import_modules_for(
            owner,
            Path::new("svc/a/tests/test_core.py"),
        ))
    };
    // Control: the same pass records the sibling module's project-relative
    // name, so a missing empty name for the initializer is not an idle pass.
    let core = names_of("svc/a/core.py")?;
    if !core.contains(&"core".to_string()) {
        return Err(format!(
            "fixture: `svc/a/core.py` is importable as {core:?}"
        ));
    }
    let init = names_of("svc/a/__init__.py")?;
    if init.iter().any(String::is_empty) {
        return Err(format!(
            "a project-root initializer is importable as {init:?}"
        ));
    }
    Ok(())
}

#[test]
fn one_shadow_index_reused_across_owner_slices_matches_the_per_slice_wrapper() -> Result<(), String>
{
    use super::related_tests::{TestLocalShadowIndex, apply_test_local_shadows};
    use super::source_facts::extract_source_facts;
    let files: Vec<PathBuf> = ["core.py", "other.py", "tests/core.py", "tests/test_core.py"]
        .iter()
        .map(PathBuf::from)
        .collect();
    let owners_of = |path: &str| extract_source_facts(Path::new(path), CORE_PY).owners;
    let (mut shadowed_wrapper, mut plain_wrapper) = (owners_of("core.py"), owners_of("other.py"));
    apply_test_local_shadows(&mut shadowed_wrapper, files.iter());
    apply_test_local_shadows(&mut plain_wrapper, files.iter());
    let index = TestLocalShadowIndex::build(files.iter());
    let (mut shadowed_index, mut plain_index) = (owners_of("core.py"), owners_of("other.py"));
    index.apply(&mut shadowed_index);
    index.apply(&mut plain_index);
    if shadowed_wrapper
        .iter()
        .all(|owner| owner.test_local_shadows.is_empty())
    {
        return Err("fixture: `core.py` was not shadowed by `tests/core.py`".to_string());
    }
    if plain_wrapper
        .iter()
        .any(|owner| !owner.test_local_shadows.is_empty())
    {
        return Err("fixture: `other.py` was shadowed".to_string());
    }
    let shadows = |owners: &[PythonOwner]| {
        owners
            .iter()
            .map(|owner| owner.test_local_shadows.clone())
            .collect::<Vec<_>>()
    };
    if shadows(&shadowed_wrapper) != shadows(&shadowed_index)
        || shadows(&plain_wrapper) != shadows(&plain_index)
    {
        return Err("a reused index disagrees with the per-slice wrapper".to_string());
    }
    Ok(())
}

const LIBA_TEST: &str = "from liba.core import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n";

/// #17534 F1: project `svc/a` (flat layout) is installed as `liba`; project
/// `svc/b`'s test imports `liba.core`, the name it has once installed.
fn installed_package_files(marker: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        (marker, PROJECT),
        ("svc/a/liba/__init__.py", ""),
        ("svc/a/liba/core.py", CORE_PY),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/b/tests/test_core.py", LIBA_TEST),
    ]
}

#[test]
fn an_installed_package_name_credits_a_sibling_project_test_in_both_modes() -> Result<(), String> {
    let files = installed_package_files("svc/a/pyproject.toml");
    let diff = analyze_one_line("installed-sibling-diff", &files, "svc/a/liba/core.py", 2)?;
    if diff.class != ExposureClass::Exposed {
        return Err(format!("diff mode gave {:?}", diff.class));
    }
    let scan = repo_scan_class("installed-sibling-scan", &files, "svc/a/liba/core.py")?;
    if scan != ExposureClass::Exposed {
        return Err(format!("repo scan gave {scan:?}"));
    }
    Ok(())
}

#[test]
fn a_package_name_of_a_test_only_project_stays_scoped_to_it() -> Result<(), String> {
    // `pytest.ini` configures a test run; nothing installs `svc/a` as `liba`.
    let mut files = installed_package_files("svc/a/pytest.ini");
    files[0].1 = "[pytest]\n";
    assert_not_exposed_both_modes("installed-pytest-ini", &files, "svc/a/liba/core.py")
}

#[test]
fn a_package_name_another_file_answers_to_stays_scoped() -> Result<(), String> {
    // A repository-root `liba/core.py` is importable as `liba.core` too, so
    // the name does not say which file project b's test loads.
    let mut files = installed_package_files("svc/a/pyproject.toml");
    files.push(("liba/__init__.py", ""));
    files.push(("liba/core.py", CORE_PY));
    assert_not_exposed_both_modes("installed-repo-rival", &files, "svc/a/liba/core.py")
}

#[test]
fn a_bare_module_name_of_an_installable_project_stays_scoped() -> Result<(), String> {
    // A single-segment name (`core`) is no package name: control for the
    // dotted-name rule, with no rival anywhere.
    let files = [
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/a/core.py", CORE_PY),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/b/tests/test_core.py", STRONG_TEST),
    ];
    assert_not_exposed_both_modes("installed-bare-name", &files, "svc/a/core.py")
}

const COMMON_TEST: &str =
    "from common.util import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n";

/// #17534 F2: `common.util` names a module in both projects; project b's test
/// imports its own.
fn shared_name_files(rival_util: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/a/common/__init__.py", ""),
        ("svc/b/common/__init__.py", ""),
        ("svc/a/common/util.py", CORE_PY),
        ("svc/b/common/util.py", rival_util),
        ("svc/b/tests/test_util.py", COMMON_TEST),
    ]
}

#[test]
fn a_sibling_project_import_of_a_shared_name_relates_no_test() -> Result<(), String> {
    // Project b's `common.util` defines its own `limit`: the test calls that
    // one, so project a's `limit` has no test path at all.
    let files = shared_name_files("def limit(n):\n    return n > 99\n");
    let finding = analyze_one_line("shared-name-rival", &files, "svc/a/common/util.py", 2)?;
    if finding.class != ExposureClass::NoStaticPath {
        return Err(format!(
            "a test of project b's `common.util.limit` related to project a's: {:?}",
            finding.class
        ));
    }
    // Control: when project b's module defines no `limit`, nothing affirms
    // the import loads another definition, so the name-based relation stays.
    let files = shared_name_files("def other(n):\n    return n\n");
    let control = analyze_one_line(
        "shared-name-no-rival-def",
        &files,
        "svc/a/common/util.py",
        2,
    )?;
    if control.class == ExposureClass::NoStaticPath {
        return Err("control: the relation was withdrawn without a rival definition".to_string());
    }
    Ok(())
}

const CHARGES_TEST: &str =
    "from charges import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n";

/// #20822: projects a and b define `limit` in modules of different names, and
/// project b's test imports its own.
fn differently_named_modules(
    rival_file: &'static str,
    rival: &'static str,
) -> Vec<(&'static str, &'static str)> {
    vec![
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/b/pyproject.toml", PROJECT),
        ("svc/a/pricing.py", CORE_PY),
        (rival_file, rival),
        ("svc/b/tests/test_charges.py", CHARGES_TEST),
    ]
}

#[test]
fn a_sibling_projects_own_module_binds_its_same_named_function() -> Result<(), String> {
    let rival = "def limit(n):\n    return n > 99\n";
    for rival_file in ["svc/b/charges.py", "svc/b/src/charges.py"] {
        let files = differently_named_modules(rival_file, rival);
        let finding = analyze_one_line("own-module-rival", &files, "svc/a/pricing.py", 2)?;
        if finding.class != ExposureClass::NoStaticPath {
            return Err(format!(
                "{rival_file}: project b's own `limit` related to project a's: {:?}",
                finding.class
            ));
        }
        let scan = repo_scan_class("own-module-rival-scan", &files, "svc/a/pricing.py")?;
        if scan != ExposureClass::NoStaticPath {
            return Err(format!("{rival_file}: repo scan gave {scan:?}"));
        }
    }
    Ok(())
}

#[test]
fn an_import_no_directory_above_the_test_defines_keeps_the_name_relation() -> Result<(), String> {
    // Nothing affirms which `limit` the test loads: the imported module
    // defines no `limit`, or it belongs to a third project.
    let defines = "def limit(n):\n    return n > 99\n";
    for (rival_file, rival) in [
        ("svc/b/charges.py", "from elsewhere import limit\n"),
        ("svc/c/charges.py", defines),
    ] {
        let files = differently_named_modules(rival_file, rival);
        let finding = analyze_one_line("own-module-control", &files, "svc/a/pricing.py", 2)?;
        if finding.class == ExposureClass::NoStaticPath {
            return Err(format!("{rival_file}: the relation was withdrawn"));
        }
    }
    Ok(())
}
