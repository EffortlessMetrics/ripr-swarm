#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;

/// A per-test temp root removed on drop.
struct TempRoot(std::path::PathBuf);
impl TempRoot {
    fn new(tag: &str) -> std::io::Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "ripr-verify-interpreter-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn evidence(lines: &[&str]) -> Vec<String> {
    lines.iter().map(ToString::to_string).collect()
}

/// A Python finding carrying only the evidence lines under test. Built here,
/// not borrowed from an output-layer fixture: analysis must not depend on
/// output, even in tests (`check-architecture`).
fn python_finding(evidence: Vec<String>) -> Finding {
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, ExposureClass, Probe, ProbeFamily, ProbeId,
        RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState,
    };
    let stage = || StageEvidence::new(StageState::Unknown, Confidence::Low, "unknown");
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:svc_a_x.py:1:predicate".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:svc_a_x.py:1:predicate".to_string()),
            location: SourceLocation::new("svc/a/x.py", 1, 1),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: String::new(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(),
            infect: stage(),
            propagate: stage(),
            reveal: RevealEvidence {
                observe: stage(),
                discriminate: stage(),
            },
        },
        confidence: 0.4,
        evidence,
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: None,
        language: Some(LanguageId::Python),
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

const ROUTE: [&str; 4] = [
    "suggested_verify_command: python -m pytest tests/test_a.py::test_total",
    "suggested_verify_command_confidence: high",
    "suggested_test_location_reason: strengthen existing weak pytest relation",
    "test_verify_command: python -m pytest tests/test_a.py::test_total (test_total)",
];

fn applied(venv: Option<&'static str>, pytest: VenvPytest) -> Vec<String> {
    let mut lines = evidence(&ROUTE);
    let decision = PytestVerifyInterpreter::from_facts(venv, pytest);
    decision.rewrite_evidence(&mut lines, &[]);
    // Idempotent: a second pass changes nothing.
    let once = lines.clone();
    decision.rewrite_evidence(&mut lines, &[]);
    assert_eq!(lines, once);
    once
}

#[test]
fn venv_with_pytest_names_the_venv_interpreter_and_keeps_high() {
    let evidence = applied(
        Some(".venv/bin/python"),
        VenvPytest::Present(Some("9.2.0".to_string())),
    );
    assert_eq!(
        evidence,
        [
            "suggested_verify_command: .venv/bin/python -m pytest tests/test_a.py::test_total",
            "suggested_verify_command_confidence: high",
            "suggested_verify_venv_pytest: present",
            "suggested_test_location_reason: strengthen existing weak pytest relation",
            "test_verify_command: .venv/bin/python -m pytest tests/test_a.py::test_total (test_total)",
        ]
    );
}

#[test]
fn venv_without_pytest_is_low_and_unreadable_venv_is_medium() {
    let missing = applied(Some("venv/bin/python"), VenvPytest::Missing);
    assert_eq!(
        missing[0],
        "suggested_verify_command: venv/bin/python -m pytest tests/test_a.py::test_total"
    );
    assert_eq!(missing[1], "suggested_verify_command_confidence: low");
    assert_eq!(missing[2], "suggested_verify_venv_pytest: missing");
    let unknown = applied(Some(".venv/bin/python"), VenvPytest::Unknown);
    assert_eq!(unknown[1], "suggested_verify_command_confidence: medium");
    assert_eq!(unknown[2], "suggested_verify_venv_pytest: unknown");
}

#[test]
fn no_venv_keeps_path_python_and_confidence_byte_for_byte() {
    assert_eq!(applied(None, VenvPytest::NoVenv), ROUTE);
    // A stale `pytest` fact without an interpreter cannot rewrite.
    assert_eq!(applied(None, VenvPytest::Missing), ROUTE);
}

#[test]
fn unittest_and_findings_without_a_pytest_route_are_untouched() {
    let decision =
        PytestVerifyInterpreter::from_facts(Some(".venv/bin/python"), VenvPytest::Missing);
    for lines in [
        &[
            "suggested_verify_command: python -m unittest tests.test_a.TestA.test_total",
            "suggested_verify_command_confidence: high",
        ][..],
        &["suggested_verify_command_confidence: high", "owner: total"][..],
        &[][..],
    ] {
        let mut rewritten = evidence(lines);
        decision.rewrite_evidence(&mut rewritten, &[]);
        assert_eq!(rewritten, lines);
    }
    // Per-test commands follow the venv without capping a confidence
    // that no suggested route carries.
    let mut per_test = evidence(&["test_verify_command: python -m pytest t.py::test_a (test_a)"]);
    decision.rewrite_evidence(&mut per_test, &[]);
    assert_eq!(
        per_test,
        ["test_verify_command: .venv/bin/python -m pytest t.py::test_a (test_a)"]
    );
}

/// #20823: the unittest route runs in the project venv too. A foreign line and
/// a run without a venv keep PATH `python`, and a second pass changes nothing.
#[test]
fn unittest_route_names_the_project_venv() {
    let lines = [
        "suggested_verify_command: python -m unittest tests.test_a.TestA.test_total",
        "suggested_verify_command_confidence: high",
        "test_verify_command: python -m unittest tests.test_a.TestA.test_total (test_total)",
        "test_verify_command: python -m unittest other.test_b.TestB.test_x (test_x)",
    ];
    let decision =
        PytestVerifyInterpreter::from_facts(Some(".venv/bin/python"), VenvPytest::Missing);
    let mut rewritten = evidence(&lines);
    for _ in 0..2 {
        decision.rewrite_unittest(&mut rewritten, &[3]);
        assert_eq!(
            rewritten,
            [
                "suggested_verify_command: .venv/bin/python -m unittest tests.test_a.TestA.test_total",
                "suggested_verify_command_confidence: high",
                "test_verify_command: .venv/bin/python -m unittest tests.test_a.TestA.test_total (test_total)",
                "test_verify_command: python -m unittest other.test_b.TestB.test_x (test_x)",
            ]
        );
    }
    let mut kept = evidence(&lines);
    PytestVerifyInterpreter::from_facts(None, VenvPytest::NoVenv).rewrite_unittest(&mut kept, &[]);
    assert_eq!(kept, lines);
}

/// #15302: a related test outside the nested project keeps its
/// root-relative PATH command; only in-project lines take the project's
/// venv, and a second pass changes nothing.
#[test]
fn nested_move_leaves_foreign_related_tests_root_relative_without_the_venv() {
    let mut lines = evidence(&[
        "suggested_verify_command: python -m pytest py/tests/test_a.py::test_total",
        "suggested_verify_command_confidence: high",
        "test_verify_command: python -m pytest py/tests/test_a.py::test_total (test_total)",
        "test_verify_command: python -m pytest other/tests/test_b.py::test_b (test_b)",
    ]);
    let foreign = relativize_to_project("py", &mut lines);
    assert_eq!(foreign, Some(vec![4]));
    let decision = PytestVerifyInterpreter::from_facts(
        Some(".venv/bin/python"),
        VenvPytest::Present(Some("9.2.0".to_string())),
    );
    decision.rewrite_evidence(&mut lines, &foreign.unwrap_or_default());
    let expected = [
        "suggested_verify_command: .venv/bin/python -m pytest tests/test_a.py::test_total",
        "suggested_verify_command_confidence: high",
        "suggested_verify_venv_pytest: present",
        "suggested_verify_cwd: py",
        "test_verify_command: .venv/bin/python -m pytest tests/test_a.py::test_total (test_total)",
        "test_verify_command: python -m pytest other/tests/test_b.py::test_b (test_b)",
    ];
    assert_eq!(lines, expected);
    let again = relativize_to_project("py", &mut lines);
    decision.rewrite_evidence(&mut lines, &again.unwrap_or_default());
    assert_eq!(lines, expected);
}

/// #15302: a suggested command that cannot move into the nested project
/// leaves the evidence untouched, so the caller keeps the root route.
#[test]
fn nested_move_that_cannot_relativize_leaves_the_root_route() {
    let original = evidence(&[
        "suggested_verify_command: python -m pytest other/tests/test_b.py::test_b",
        "suggested_verify_command_confidence: high",
    ]);
    let mut lines = original.clone();
    assert_eq!(relativize_to_project("py", &mut lines), None);
    assert_eq!(lines, original);
    // #15500: a unittest module outside the project cannot move either.
    let mut unittest = evidence(&[
        "suggested_verify_command: python -m unittest other.tests.test_a",
        "suggested_verify_command_confidence: high",
    ]);
    let before = unittest.clone();
    assert_eq!(relativize_to_project("py", &mut unittest), None);
    assert_eq!(unittest, before);
}

/// #15500: a unittest module under the project moves into it like the
/// pytest route; a quoted directory leaves a plain module unquoted, so the
/// card's canonical display still matches.
#[test]
fn nested_unittest_module_moves_into_the_project() {
    for (dir, selector) in [
        ("py", "py.tests.test_a.TestA.test_x"),
        ("py work", "'py work.tests.test_a'.TestA.test_x"),
    ] {
        let mut lines = evidence(&[
            &format!("suggested_verify_command: python -m unittest {selector}"),
            "suggested_verify_command_confidence: high",
        ]);
        assert_eq!(relativize_to_project(dir, &mut lines), Some(Vec::new()));
        assert_eq!(
            lines,
            evidence(&[
                "suggested_verify_command: python -m unittest tests.test_a.TestA.test_x",
                "suggested_verify_command_confidence: high",
                &format!("suggested_verify_cwd: {dir}"),
            ])
        );
    }
}

/// #15302: only a declared project owns the verify cwd; a trailing
/// header comment still counts, tool-only configuration does not.
#[test]
fn project_ownership_needs_a_packaging_declaration() -> std::io::Result<()> {
    let dir = TempRoot::new("ownership")?;
    let cases: [(&str, &str, bool); 7] = [
        (
            "pyproject.toml",
            "[project]  # metadata\nname = \"pkg\"\n",
            true,
        ),
        (
            "pyproject.toml",
            "[tool.poetry.dependencies]\npython = \"^3.12\"\n",
            true,
        ),
        ("pyproject.toml", "[build-system]\nrequires = []\n", true),
        ("pyproject.toml", "[tool.ruff]\nline-length = 100\n", false),
        ("setup.cfg", "[options]\npackages = find:\n", true),
        ("setup.cfg", "[flake8]\nmax-line-length = 100\n", false),
        ("tox.ini", "[tox]\nenvlist = py312\n", false),
    ];
    for (file, text, owns) in cases {
        let case = dir.path().join(format!("{file}-{owns}-{}", text.len()));
        std::fs::create_dir_all(&case)?;
        std::fs::write(case.join(file), text)?;
        assert_eq!(owns_python_project(&case), owns, "{file}: {text}");
    }
    let with_setup_py = dir.path().join("setup-py");
    std::fs::create_dir_all(&with_setup_py)?;
    std::fs::write(with_setup_py.join("setup.py"), "")?;
    assert!(owns_python_project(&with_setup_py));
    Ok(())
}

#[test]
fn cap_confidence_only_lowers() {
    for (current, capped) in [("high", "medium"), ("medium", "medium"), ("low", "low")] {
        let mut lines = vec![format!("{CONFIDENCE}{current}")];
        cap_confidence(&mut lines, "medium");
        assert_eq!(lines, [format!("{CONFIDENCE}{capped}")]);
    }
}

#[cfg(not(windows))]
#[test]
fn root_with_dot_venv_selects_its_interpreter_from_static_facts() -> std::io::Result<()> {
    let dir = TempRoot::new("posix")?;
    assert_eq!(
        PytestVerifyInterpreter::at(dir.path()),
        PytestVerifyInterpreter::from_facts(None, VenvPytest::NoVenv)
    );
    let site = dir.path().join(".venv/lib/python3.13/site-packages");
    std::fs::create_dir_all(site.join("pytest-9.2.0.dist-info"))?;
    std::fs::create_dir_all(dir.path().join(".venv/bin"))?;
    std::fs::write(dir.path().join(".venv/bin/python"), "")?;
    assert_eq!(
        PytestVerifyInterpreter::at(dir.path()),
        PytestVerifyInterpreter::from_facts(
            Some(".venv/bin/python"),
            VenvPytest::Present(Some("9.2.0".to_string()))
        )
    );
    Ok(())
}

#[test]
fn windows_project_venv_caps_only_the_suggested_path_pytest_route() -> std::io::Result<()> {
    for name in [".venv", "venv"] {
        let root = TempRoot::new(&format!("windows-confidence-{name}"))?;
        let bin = root.path().join(name).join("Scripts");
        std::fs::create_dir_all(&bin)?;
        let mut lines = evidence(&ROUTE);
        PytestVerifyInterpreter::windows_at(root.path()).rewrite_evidence(&mut lines, &[]);
        assert_eq!(lines, ROUTE);

        std::fs::write(bin.join("python.exe"), "")?;
        let decision = PytestVerifyInterpreter::windows_at(root.path());
        let mut expected = evidence(&ROUTE);
        expected[1] = format!("{CONFIDENCE}medium");
        decision.rewrite_evidence(&mut lines, &[]);
        assert_eq!(lines, expected);
        lines[1] = format!("{CONFIDENCE}low");
        decision.rewrite_evidence(&mut lines, &[]);
        assert_eq!(lines[1], format!("{CONFIDENCE}low"));

        let mut unittest = evidence(&ROUTE);
        unittest[0] = format!("{SUGGESTED}python -m unittest tests.test_a");
        let original = unittest.clone();
        decision.rewrite_evidence(&mut unittest, &[]);
        assert_eq!(unittest, original);
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_keeps_path_python_even_with_a_venv_layout() -> std::io::Result<()> {
    let dir = TempRoot::new("windows")?;
    std::fs::create_dir_all(dir.path().join(".venv/bin"))?;
    std::fs::write(dir.path().join(".venv/bin/python"), "")?;
    let mut lines = evidence(&ROUTE);
    PytestVerifyInterpreter::at(dir.path()).rewrite_evidence(&mut lines, &[]);
    assert_eq!(lines, ROUTE);
    Ok(())
}

/// #14230: the nested-project decision reads the same checkout on every
/// platform. POSIX moves the route into the project; Windows keeps the
/// root-relative route, which may not import the project's package, so it is
/// not `high` there. A root-level project keeps `high` on both.
#[test]
fn windows_keeps_a_nested_project_route_at_the_root_below_high() -> std::io::Result<()> {
    let dir = TempRoot::new("nested-windows")?;
    std::fs::create_dir_all(dir.path().join("svc/a/tests"))?;
    std::fs::write(
        dir.path().join("svc/a/pyproject.toml"),
        "[project]\nname = \"a\"\n",
    )?;
    let nested_route = [
        "suggested_test_file: svc/a/tests/test_x.py",
        "suggested_test_node_id: svc/a/tests/test_x.py::test_price",
        "suggested_verify_command: python -m pytest svc/a/tests/test_x.py::test_price",
        "suggested_verify_command_confidence: high",
    ];
    let run = |windows: bool, lines: &[&str]| {
        let mut findings = vec![python_finding(evidence(lines))];
        apply_at_on(dir.path(), &mut findings, &[], windows);
        findings.remove(0).evidence
    };

    let posix = run(false, &nested_route);
    assert!(
        posix.contains(&"suggested_verify_cwd: svc/a".to_string()),
        "{posix:?}"
    );
    assert!(posix.contains(&format!(
        "suggested_verify_command: {}",
        crate::domain::python_pytest_verify_display("tests/test_x.py", "test_price", false)
            .unwrap_or_default()
    )));
    assert!(posix.contains(&"suggested_verify_command_confidence: high".to_string()));

    let windows = run(true, &nested_route);
    assert!(windows.contains(&format!(
        "{}svc/a",
        crate::domain::WINDOWS_PYTEST_PROJECT_CWD
    )));
    assert!(
        !posix
            .iter()
            .any(|line| line.starts_with(crate::domain::WINDOWS_PYTEST_PROJECT_CWD))
    );
    assert!(
        !windows.iter().any(|line| line.starts_with(VERIFY_CWD)),
        "{windows:?}"
    );
    assert!(windows.contains(
        &"suggested_verify_command: python -m pytest svc/a/tests/test_x.py::test_price".to_string()
    ));
    assert!(
        windows.contains(&"suggested_verify_command_confidence: medium".to_string()),
        "{windows:?}"
    );

    // No nested project: Windows keeps the root route at its confidence.
    let root_route = [
        "suggested_test_file: tests/test_x.py",
        "suggested_test_node_id: tests/test_x.py::test_price",
        "suggested_verify_command: python -m pytest tests/test_x.py::test_price",
        "suggested_verify_command_confidence: high",
    ];
    assert_eq!(run(true, &root_route), run(false, &root_route));
    assert!(
        run(true, &root_route).contains(&"suggested_verify_command_confidence: high".to_string())
    );
    Ok(())
}

/// #17400: which static facts configure Django settings for each runner.
/// A Django test module with none of them gets `low` and a reason line; a
/// module that never imports `django` is untouched.
#[test]
fn django_route_needs_static_settings_for_its_runner() -> std::io::Result<()> {
    const DJANGO: &str = "from django.test import TestCase\n\n\nclass T(TestCase):\n    def test_x(self):\n        pass\n";
    const PYTEST: &str = "suggested_verify_command: python -m pytest tests/test_w.py::T::test_x";
    const UNITTEST: &str = "suggested_verify_command: python -m unittest tests.test_w.T.test_x";
    type Case<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)], bool);
    let cases: &[Case] = &[
        (
            "unittest-bare",
            UNITTEST,
            &[("tests/test_w.py", DJANGO)],
            true,
        ),
        ("pytest-bare", PYTEST, &[("tests/test_w.py", DJANGO)], true),
        (
            "not-django",
            UNITTEST,
            &[("tests/test_w.py", "import unittest\n")],
            false,
        ),
        (
            "module-setdefault",
            UNITTEST,
            &[(
                "tests/test_w.py",
                "import os\nimport django\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\ndjango.setup()\nfrom django.test import TestCase\n",
            )],
            false,
        ),
        (
            "package-init-configure",
            UNITTEST,
            &[
                ("tests/test_w.py", DJANGO),
                (
                    "tests/__init__.py",
                    "import django\nfrom django.conf import settings\nsettings.configure(DEBUG=True)\ndjango.setup()\n",
                ),
            ],
            false,
        ),
        (
            "pytest-ini",
            PYTEST,
            &[
                ("tests/test_w.py", DJANGO),
                (
                    "pytest.ini",
                    "[pytest]\nDJANGO_SETTINGS_MODULE = tests.settings\n",
                ),
            ],
            false,
        ),
        (
            "conftest-environ",
            PYTEST,
            &[
                ("tests/test_w.py", DJANGO),
                (
                    "tests/conftest.py",
                    "import os\nos.environ[\"DJANGO_SETTINGS_MODULE\"] = \"tests.settings\"\n",
                ),
            ],
            false,
        ),
        // unittest never reads pytest config or conftest files.
        (
            "unittest-ignores-pytest-config",
            UNITTEST,
            &[
                ("tests/test_w.py", DJANGO),
                (
                    "pytest.ini",
                    "[pytest]\nDJANGO_SETTINGS_MODULE = tests.settings\n",
                ),
                (
                    "tests/conftest.py",
                    "import os\nos.environ[\"DJANGO_SETTINGS_MODULE\"] = \"tests.settings\"\n",
                ),
            ],
            true,
        ),
        // A comment or a tox setenv does not configure the printed command.
        (
            "conftest-comment",
            PYTEST,
            &[
                ("tests/test_w.py", DJANGO),
                (
                    "tests/conftest.py",
                    "# DJANGO_SETTINGS_MODULE is set by tox\n",
                ),
                (
                    "tox.ini",
                    "[testenv]\nsetenv =\n    DJANGO_SETTINGS_MODULE = tests.settings\n",
                ),
            ],
            true,
        ),
        // `django_settings.configure` is not `settings.configure(`.
        (
            "other-configure",
            PYTEST,
            &[
                ("tests/test_w.py", DJANGO),
                (
                    "tests/conftest.py",
                    "logging.configure()\nsettings.configured\n",
                ),
            ],
            true,
        ),
    ];
    for &(tag, command, files, capped) in cases
        .iter()
        .chain(DJANGO_17837_CASES)
        .chain(DJANGO_18643_CASES)
    {
        let root = TempRoot::new(&format!("django-{tag}"))?;
        for (file, text) in files {
            let path = root.path().join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, text)?;
        }
        let mut lines = evidence(&[
            command,
            "suggested_verify_command_confidence: high",
            "suggested_test_file: tests/test_w.py",
        ]);
        let test_file = project_test_file(&lines, None);
        django_settings::cap_unconfigured_django(root.path(), test_file.as_deref(), &mut lines);
        let expected = if capped {
            evidence(&[
                command,
                "suggested_verify_command_confidence: low",
                "suggested_verify_django_settings: unconfigured",
                "suggested_test_file: tests/test_w.py",
            ])
        } else {
            evidence(&[
                command,
                "suggested_verify_command_confidence: high",
                "suggested_test_file: tests/test_w.py",
            ])
        };
        assert_eq!(lines, expected, "{tag}");
        // Idempotent: a second pass changes nothing.
        django_settings::cap_unconfigured_django(root.path(), test_file.as_deref(), &mut lines);
        assert_eq!(lines, expected, "{tag} (second pass)");
    }
    Ok(())
}

/// #17837: a read or a message is not a settings write, plain unittest also
/// needs `django.setup()`, and pytest reads only the one configuration file
/// it selects. Each capped case has a control beside it that stays `high`.
/// One Django route case: tag, printed command, files written, capped.
type DjangoCase = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    bool,
);

/// #18643: only code that loading the module runs configures Django. Every
/// settings row except `init-called-under-guard` and the parenthesized
/// guard was run under Django 6.1.4 on the pre-#17837 route: `true` rows
/// stop with `ImproperlyConfigured`, `false` rows pass.
const DJANGO_18643_CASES: &[DjangoCase] = {
    const UNITTEST: &str = "suggested_verify_command: python -m unittest tests.test_w.T.test_x";
    const PYTEST: &str = "suggested_verify_command: python -m pytest tests/test_w.py::T::test_x";
    const SETUP: &str = "import django\ndjango.setup()\nfrom django.test import TestCase\n";
    const PYTEST_DJANGO: &str = "from django.test import TestCase\n";
    &[
        // The settings write: the test module calls `django.setup()` at module
        // level, so only the write's position varies.
        (
            "init-uncalled-function",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\n\ndef configure():\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            true,
        ),
        (
            "init-called-function",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\n\ndef configure():\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n\nconfigure()\n",
                ),
            ],
            false,
        ),
        (
            "init-main-guard",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nif __name__ == \"__main__\":\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            true,
        ),
        (
            "init-parenthesized-main-guard",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nif (__name__ == \"__main__\"):\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            true,
        ),
        (
            "init-main-guard-else",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nif __name__ == \"__main__\":\n    pass\nelse:\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            false,
        ),
        (
            "init-class-body",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nclass Holder:\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            false,
        ),
        (
            "init-call-chain",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\n\ndef a():\n    b()\n\ndef b():\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n\na()\n",
                ),
            ],
            false,
        ),
        // A bare call reaches the module function, not the same-named method.
        (
            "init-method-not-called",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nclass Holder:\n    def configure(self):\n        os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n\ndef configure():\n    pass\n\nconfigure()\n",
                ),
            ],
            true,
        ),
        (
            "init-one-line-function",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\ndef configure(): os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            true,
        ),
        // A function called only under the guard does not run on import.
        (
            "init-called-under-guard",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\n\ndef configure():\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n\nif \"__main__\" == __name__:\n    configure()\n",
                ),
            ],
            true,
        ),
        // `django.setup()`: the package writes settings at module level, so only
        // the call's position varies.
        (
            "init-setup-uncalled-function",
            UNITTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/__init__.py",
                    "import os\nimport django\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n\ndef boot():\n    django.setup()\n",
                ),
            ],
            true,
        ),
        (
            "init-setup-called-function",
            UNITTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/__init__.py",
                    "import os\nimport django\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n\ndef boot():\n    django.setup()\n\nboot()\n",
                ),
            ],
            false,
        ),
        (
            "init-setup-main-guard",
            UNITTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/__init__.py",
                    "import os\nimport django\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\nif __name__ == \"__main__\":\n    django.setup()\n",
                ),
            ],
            true,
        ),
        // pytest calls a conftest's module-level hook functions.
        (
            "conftest-hook",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/conftest.py",
                    "from django.conf import settings\n\ndef pytest_configure():\n    settings.configure(SECRET_KEY=\"x\")\n",
                ),
            ],
            false,
        ),
        (
            "conftest-uncalled-function",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/conftest.py",
                    "from django.conf import settings\n\ndef helper():\n    settings.configure(SECRET_KEY=\"x\")\n",
                ),
            ],
            true,
        ),
        (
            "conftest-main-guard",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/conftest.py",
                    "import os\nif __name__ == \"__main__\":\n    os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            true,
        ),
        (
            "conftest-hook-in-class",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/conftest.py",
                    "from django.conf import settings\n\nclass Plugin:\n    def pytest_configure(self):\n        settings.configure(SECRET_KEY=\"x\")\n",
                ),
            ],
            true,
        ),
    ]
};

const DJANGO_17837_CASES: &[DjangoCase] = {
    const UNITTEST: &str = "suggested_verify_command: python -m unittest tests.test_w.T.test_x";
    const PYTEST: &str = "suggested_verify_command: python -m pytest tests/test_w.py::T::test_x";
    const SETUP: &str = "import django\ndjango.setup()\nfrom django.test import TestCase\n";
    const PYTEST_DJANGO: &str = "from django.test import TestCase\n";
    &[
        // 1. Reads and messages name the variable without writing it.
        (
            "unittest-environ-read",
            UNITTEST,
            &[(
                "tests/test_w.py",
                "import os\nimport django\nSETTINGS = os.environ[\"DJANGO_SETTINGS_MODULE\"]\ndjango.setup()\nfrom django.test import TestCase\n",
            )],
            true,
        ),
        (
            "unittest-environ-get-and-message",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nif os.environ.get(\"DJANGO_SETTINGS_MODULE\") is None:\n    raise RuntimeError(\"DJANGO_SETTINGS_MODULE\")\nprint(os.getenv(\"DJANGO_SETTINGS_MODULE\"), \"DJANGO_SETTINGS_MODULE\" in os.environ)\n",
                ),
            ],
            true,
        ),
        (
            "unittest-environ-subscript-write",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nos.environ[\"DJANGO_SETTINGS_MODULE\"] = \"tests.settings\"\n",
                ),
            ],
            false,
        ),
        (
            "unittest-environ-update-write",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nos.environ.update({\"DEBUG\": \"1\", \"DJANGO_SETTINGS_MODULE\": \"tests.settings\"})\n",
                ),
            ],
            false,
        ),
        // `os.putenv` leaves `os.environ`, which Django reads, unchanged.
        (
            "unittest-putenv",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nos.putenv(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            true,
        ),
        // A dict key outside `environ.update(` writes nothing.
        (
            "unittest-plain-dict-key",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "ENV = {\"DJANGO_SETTINGS_MODULE\": \"tests.settings\"}\n",
                ),
            ],
            true,
        ),
        (
            "pytest-conftest-environ-read",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/conftest.py",
                    "import os\nassert os.environ[\"DJANGO_SETTINGS_MODULE\"]\n",
                ),
            ],
            true,
        ),
        // 3. Plain unittest: named settings without `django.setup()`.
        (
            "unittest-settings-without-setup",
            UNITTEST,
            &[(
                "tests/test_w.py",
                "import os\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\nfrom django.test import TestCase\n",
            )],
            true,
        ),
        (
            "unittest-configure-without-setup",
            UNITTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "tests/__init__.py",
                    "from django.conf import settings\nsettings.configure(DEBUG=True)\n",
                ),
            ],
            true,
        ),
        // `other.django.setup(` is not Django's.
        (
            "unittest-foreign-setup",
            UNITTEST,
            &[(
                "tests/test_w.py",
                "import os\nimport vendor\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\nvendor.django.setup()\nfrom django.test import TestCase\n",
            )],
            true,
        ),
        // Settings in the package, setup in the test module.
        (
            "unittest-settings-in-package-setup-in-module",
            UNITTEST,
            &[
                ("tests/test_w.py", SETUP),
                (
                    "tests/__init__.py",
                    "import os\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\n",
                ),
            ],
            false,
        ),
        // pytest-django sets Django up itself: no `django.setup()` needed.
        (
            "pytest-module-setdefault-without-setup",
            PYTEST,
            &[(
                "tests/test_w.py",
                "import os\nos.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"tests.settings\")\nfrom django.test import TestCase\n",
            )],
            false,
        ),
        // 2. pytest selects one configuration file; others are ignored.
        (
            "pytest-ini-wins-over-pyproject",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                ("pytest.ini", ""),
                (
                    "pyproject.toml",
                    "[tool.pytest.ini_options]\nDJANGO_SETTINGS_MODULE = \"tests.settings\"\n",
                ),
            ],
            true,
        ),
        (
            "pytest-tox-section-wins-over-setup-cfg",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                ("tox.ini", "[pytest]\naddopts = -q\n"),
                (
                    "setup.cfg",
                    "[tool:pytest]\nDJANGO_SETTINGS_MODULE = tests.settings\n",
                ),
            ],
            true,
        ),
        // Control: a tox.ini without `[pytest]` is not selected.
        (
            "pytest-setup-cfg-when-tox-has-no-pytest-section",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                ("tox.ini", "[testenv]\ncommands = pytest\n"),
                (
                    "setup.cfg",
                    "[tool:pytest]\naddopts = --ds=tests.settings\n",
                ),
            ],
            false,
        ),
        // A configuration file in the test's own directory wins over the
        // project's.
        (
            "pytest-nearer-config-wins",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                ("tests/pytest.ini", "[pytest]\naddopts = -q\n"),
                (
                    "pytest.ini",
                    "[pytest]\nDJANGO_SETTINGS_MODULE = tests.settings\n",
                ),
            ],
            true,
        ),
        (
            "pytest-toml",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "pytest.toml",
                    "[pytest]\nDJANGO_SETTINGS_MODULE = \"tests.settings\"\n",
                ),
            ],
            false,
        ),
        (
            "pyproject-native-tool-pytest",
            PYTEST,
            &[
                ("tests/test_w.py", PYTEST_DJANGO),
                (
                    "pyproject.toml",
                    "[project]\nname = \"w\"\n\n[tool.pytest]\naddopts = [\"--ds\", \"tests.settings\"]\n",
                ),
            ],
            false,
        ),
    ]
};

#[test]
fn pytest_sections_name_django_settings_and_other_sections_do_not() {
    for (text, named) in [
        ("[pytest]\nDJANGO_SETTINGS_MODULE = tests.settings\n", true),
        (
            "[tool.pytest.ini_options]\nDJANGO_SETTINGS_MODULE = \"tests.settings\"\n",
            true,
        ),
        ("[tool:pytest]\naddopts = --ds=tests.settings\n", true),
        (
            "[tool.pytest.ini_options]\naddopts = [\"--ds\", \"tests.settings\"]\n",
            true,
        ),
        (
            "[testenv]\nsetenv =\n    DJANGO_SETTINGS_MODULE = tests.settings\n",
            false,
        ),
        (
            "[pytest]\n# DJANGO_SETTINGS_MODULE = tests.settings\n",
            false,
        ),
        ("[pytest]\naddopts = --dsx\n", false),
        ("DJANGO_SETTINGS_MODULE = tests.settings\n", false),
    ] {
        assert_eq!(
            django_settings::pytest_section_names_settings(text),
            named,
            "{text}"
        );
    }
}
