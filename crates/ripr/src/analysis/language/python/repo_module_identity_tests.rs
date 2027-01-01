#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Repo mode withholds module-identity credit the way diff mode does. Two
//! workspace passes decide when a test's import names another module than the
//! owner's: same-named free functions in sibling modules (#8759) and a src
//! short name that a plain module of the same project also produces (#13745).
//! Both only withdraw credit, so repo mode skipping them credited a test for
//! an owner it never imports.

use super::*;

/// The repo-mode finding at `line` of `owner_file`, after writing `files`
/// into a fresh temporary workspace.
fn repo_finding(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
    line: usize,
) -> Result<Finding, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-py-repo-identity-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    for (relative, contents) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
        }
        std::fs::write(&path, contents).map_err(|err| format!("write {relative}: {err}"))?;
    }
    let input = super::repo::select_repo_input_with_limit(
        &root,
        super::repo::RepoWorkingSetLimit {
            limit: 800,
            source: super::repo::RepoWorkingSetCapSource::Default,
        },
    );
    let evidence = super::repo::build_repo_evidence(&input, &root);
    let _ = std::fs::remove_dir_all(&root);
    let owner_file = Path::new(owner_file);
    evidence
        .findings
        .into_iter()
        .find(|finding| {
            finding.probe.location.file == owner_file && finding.probe.location.line == line
        })
        .ok_or_else(|| format!("expected a repo finding at {}:{line}", owner_file.display()))
}

const QUOTE: &str = "def quote(total):\n    return round(total * 1.07, 2)\n";
const QUOTE_TEST: &str =
    "from pkg.a import quote\n\n\ndef test_a():\n    assert quote(100.0) == 107.0\n";

/// #8759 in repo mode: the test imports `pkg.a.quote`, so `pkg/b.py::quote`
/// is not related to it; `pkg/a.py::quote` still is.
#[test]
fn given_same_named_function_in_unimported_module_when_repo_mode_then_no_relation()
-> Result<(), String> {
    let files = [
        ("pkg/a.py", QUOTE),
        ("pkg/b.py", QUOTE),
        ("tests/test_a.py", QUOTE_TEST),
    ];
    let rival = repo_finding("rival", &files, "pkg/b.py", 2)?;
    assert_eq!(rival.class, ExposureClass::NoStaticPath, "{rival:?}");
    assert!(rival.related_tests.is_empty(), "{rival:?}");

    let imported = repo_finding("rival-imported", &files, "pkg/a.py", 2)?;
    assert_eq!(imported.related_tests.len(), 1, "{imported:?}");
    Ok(())
}

/// #20405: `pkg/ends_in_test.py` is named like a test file, yet it defines the
/// `quote` that the test imports, so `pkg/b.py::quote` is not related.
#[test]
fn given_import_from_module_named_like_a_test_when_repo_mode_then_no_relation_elsewhere()
-> Result<(), String> {
    let test = QUOTE_TEST.replace("pkg.a", "pkg.ends_in_test");
    let related = |tag: &str, module: &str| -> Result<usize, String> {
        let files = [
            ("pkg/ends_in_test.py", module),
            ("pkg/b.py", QUOTE),
            ("tests/ends_in_test_test.py", test.as_str()),
        ];
        Ok(repo_finding(tag, &files, "pkg/b.py", 2)?
            .related_tests
            .len())
    };
    let script = format!("{QUOTE}\n\nif __name__ == \"__main__\":\n    quote(1.0)\n");
    assert_eq!(related("named-like-test", &script)?, 0);
    // A module that hands the call on to the owner rules nothing out.
    for (tag, module) in [
        (
            "forwarded-name",
            "from pkg.b import quote as real\n\n\ndef quote(total):\n    return real(total)\n",
        ),
        (
            "forwarded-local-name",
            "def quote(total):\n    from pkg.b import quote as real\n    return real(total)\n",
        ),
        (
            "forwarded-local-lines",
            "def quote(total):\n    from pkg.b import (\n        quote as real,\n    )\n    return real(total)\n",
        ),
        (
            "forwarded-attribute",
            "import pkg.b\n\n\ndef quote(total):\n    return pkg.b.quote(total)\n",
        ),
        (
            "forwarded-client",
            "from pkg.app import Client\n\n\ndef quote(total):\n    return Client().post('/quote', total)\n",
        ),
    ] {
        assert_eq!(related(tag, module)?, 1, "{tag}");
    }
    Ok(())
}

/// #20405 for a diff: `pkg/names_end_in_test.py` defines the `main` that both
/// tests call, so the changed `pkg/alpha.py::main` has no related test. The
/// same tests reach it once they import it from `pkg.alpha`.
#[test]
fn given_import_from_module_named_like_a_test_when_a_diff_changes_the_other_then_no_static_path()
-> Result<(), String> {
    let changed = "def main(argv):\n    if argv:\n        return 1\n    return 3\n";
    let named_like_test = "def main(argv):\n    return int(any(name.startswith(\"x\") for name in argv))\n\n\nif __name__ == \"__main__\":\n    raise SystemExit(main([\"x\"]))\n";
    let finding = |tag: &str, module: &str| {
        let test = format!(
            "from pkg.{module} import main\n\n\ndef test_flags_x():\n    assert main([\"xa\"]) == 1\n\n\ndef test_accepts_nothing():\n    assert main([]) == 0\n"
        );
        let files = [
            ("pkg/__init__.py", ""),
            ("pkg/alpha.py", changed),
            ("pkg/names_end_in_test.py", named_like_test),
            ("tests/names_end_in_test_test.py", test.as_str()),
        ];
        super::reexport_tests::analyze_one_line(tag, &files, "pkg/alpha.py", 4)
    };
    let elsewhere = finding("diff-named-like-test", "names_end_in_test")?;
    assert_eq!(
        elsewhere.class,
        ExposureClass::NoStaticPath,
        "{elsewhere:?}"
    );
    assert!(elsewhere.related_tests.is_empty(), "{elsewhere:?}");
    let own = finding("diff-named-like-test-control", "alpha")?;
    assert_eq!(own.related_tests.len(), 2, "{own:?}");
    assert_ne!(own.class, ExposureClass::NoStaticPath, "{own:?}");
    Ok(())
}

/// #20405: a fixture or a `conftest.py` that puts the owner in the place of
/// the test-named file's `quote` makes the test one of the owner's. It keeps
/// its relation, and the `mocked_module` limit with it.
#[test]
fn given_a_replacement_around_the_test_when_repo_mode_then_a_file_named_like_a_test_rules_nothing_out()
-> Result<(), String> {
    let test = QUOTE_TEST.replace("pkg.a", "pkg.ends_in_test");
    for (tag, conftest, expected) in [
        ("no-replacement", "import pytest\n", 0),
        (
            "replaced-by-conftest",
            "from pkg import b, ends_in_test\n\nends_in_test.quote = b.quote\n",
            1,
        ),
        (
            "replaced-by-fixture",
            "import pytest\nfrom pkg import b, ends_in_test\n\n\n@pytest.fixture(autouse=True)\ndef swap(monkeypatch):\n    monkeypatch.setattr(ends_in_test, \"quote\", b.quote)\n",
            1,
        ),
    ] {
        let files = [
            ("pkg/ends_in_test.py", QUOTE),
            ("pkg/b.py", QUOTE),
            ("tests/conftest.py", conftest),
            ("tests/ends_in_test_test.py", test.as_str()),
        ];
        let found = repo_finding(tag, &files, "pkg/b.py", 2)?;
        assert_eq!(found.related_tests.len(), expected, "{tag}: {found:?}");
    }
    Ok(())
}

/// #20405: `tests/helpers.py::quote` hands nothing on itself, but reading
/// `order.total` runs `pkg/b.py::quote`. Only a test with no workspace object
/// to give rules the owner out.
#[test]
fn given_helper_named_like_the_owner_when_the_test_has_a_workspace_object_then_related()
-> Result<(), String> {
    let helper = "def quote(order):\n    return order.total\n";
    let model = "from pkg.b import quote\n\n\nclass Order:\n    def __init__(self, net):\n        self.net = net\n\n    @property\n    def total(self):\n        return quote(self.net)\n";
    let conftest = "import pytest\nfrom pkg.orders import Order\n\n\n@pytest.fixture\ndef order():\n    return Order(100.0)\n";
    for (tag, test, expected) in [
        (
            "object-imported",
            "from tests.helpers import quote\nfrom pkg.orders import Order\n\n\ndef test_a():\n    assert quote(Order(100.0)) == 107.0\n",
            1,
        ),
        (
            "object-from-fixture",
            "from tests.helpers import quote\n\n\ndef test_a(order):\n    assert quote(order) == 107.0\n",
            1,
        ),
        (
            "plain-object",
            "from types import SimpleNamespace\nfrom tests.helpers import quote\n\n\ndef test_a():\n    assert quote(SimpleNamespace(total=2.0)) == 2.0\n",
            0,
        ),
        (
            "parametrized-literals",
            "import pytest\nfrom tests.helpers import quote\n\n\n@pytest.mark.parametrize('order', [complex(1, 2)])\ndef test_a(order, tmp_path):\n    assert quote(order) == 2.0\n",
            0,
        ),
    ] {
        let files = [
            ("tests/__init__.py", ""),
            ("tests/helpers.py", helper),
            ("tests/conftest.py", conftest),
            ("pkg/b.py", QUOTE),
            ("pkg/orders.py", model),
            ("tests/test_a.py", test),
        ];
        let found = repo_finding(tag, &files, "pkg/b.py", 2)?;
        assert_eq!(found.related_tests.len(), expected, "{tag}: {found:?}");
    }
    Ok(())
}

const PRICE: &str = "def price(x):\n    return x + 2\n";
const PRICE_TEST: &str =
    "from core import price\n\n\ndef test_price():\n    assert price(1) == 3\n";

/// #13745 in repo mode: a plain `core.py` beside the project's `src/` makes
/// `from core import price` ambiguous, so the src owner is not exposed. A
/// different project's `core.py` does not (discriminating control).
#[test]
fn given_src_short_name_shadowed_by_plain_module_when_repo_mode_then_not_exposed()
-> Result<(), String> {
    let shadowed = repo_finding(
        "shadowed",
        &[
            ("svc/a/src/core.py", PRICE),
            ("svc/a/core.py", PRICE),
            ("svc/a/tests/test_core.py", PRICE_TEST),
        ],
        "svc/a/src/core.py",
        2,
    )?;
    assert_ne!(shadowed.class, ExposureClass::Exposed, "{shadowed:?}");

    let other_project = repo_finding(
        "other-project",
        &[
            ("svc/a/src/core.py", PRICE),
            ("svc/b/core.py", PRICE),
            ("svc/a/tests/test_core.py", PRICE_TEST),
        ],
        "svc/a/src/core.py",
        2,
    )?;
    assert_eq!(
        other_project.class,
        ExposureClass::Exposed,
        "{other_project:?}"
    );
    Ok(())
}

/// Production has cap priority, so a real run with a capped production rival
/// also caps every test. Exercise that selection first, then supply the same
/// test to both evidence producers to isolate the ambiguity decision.
#[test]
fn capped_source_identity_withholds_short_import_credit() -> Result<(), String> {
    let root = super::reexport_tests::unique_tempdir("capped-src-identity")?;
    std::fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    let owner = PathBuf::from("src/value.py");
    let test = PathBuf::from("test_value.py");
    std::fs::write(root.join(&owner), PRICE).map_err(|err| err.to_string())?;
    std::fs::write(root.join(&test), PRICE_TEST.replace("core", "value"))
        .map_err(|err| err.to_string())?;
    for (omitted, shadowed) in [("zother.py", false), ("value.py", true)] {
        std::fs::write(root.join(omitted), PRICE).map_err(|err| err.to_string())?;
        for limit in [1, 3] {
            let mut input = super::repo::select_repo_input_with_limit(
                &root,
                super::repo::RepoWorkingSetLimit {
                    limit,
                    source: super::repo::RepoWorkingSetCapSource::Default,
                },
            );
            if limit == 1 {
                assert_eq!(
                    input.production_files.as_slice(),
                    std::slice::from_ref(&owner)
                );
                assert!(input.test_files.is_empty());
                let actual = super::repo::build_repo_evidence(&input, &root);
                assert_eq!(actual.status.as_str(), "capped");
                assert_eq!(actual.counts.capped, 2);
                let finding = actual
                    .findings
                    .iter()
                    .find(|f| f.probe.location.file == owner && f.probe.location.line == 2)
                    .ok_or("missing capped owner")?;
                assert_ne!(finding.class, ExposureClass::Exposed);
                input.test_files.push(test.clone());
            }
            let evidence = super::repo::build_repo_evidence(&input, &root);
            let finding = evidence
                .findings
                .iter()
                .find(|f| f.probe.location.file == owner && f.probe.location.line == 2)
                .ok_or("missing owner")?;
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                !shadowed,
                "limit={limit} omitted={omitted}: {finding:?}"
            );
        }
        std::fs::remove_file(root.join(omitted)).map_err(|err| err.to_string())?;
    }
    std::fs::remove_dir_all(root).map_err(|err| err.to_string())
}

/// #20397 review: repo mode attaches no fixture definitions, so the pass
/// that withholds a module-level route client a fixture may patch never
/// runs there. Repo mode therefore reads no module-level client.
#[test]
fn given_module_level_route_client_when_repo_mode_then_not_exposed() -> Result<(), String> {
    let files = [
        (
            "shop/app.py",
            "from fastapi import FastAPI\n\napp = FastAPI()\n\n\n@app.get(\"/price\")\ndef price():\n    return {\"price\": \"old\"}\n",
        ),
        ("shop/__init__.py", ""),
        (
            "tests/conftest.py",
            "import pytest\n\nfrom shop.app import app\n\n\n@pytest.fixture(autouse=True)\ndef swap():\n    app.router.routes.clear()\n",
        ),
        (
            "tests/test_app.py",
            "from fastapi.testclient import TestClient\n\nfrom shop.app import app\n\nclient = TestClient(app)\n\n\ndef test_price():\n    response = client.get(\"/price\")\n    assert response.json()[\"price\"] == \"old\"\n",
        ),
    ];
    let finding = repo_finding("module-route-client", &files, "shop/app.py", 8)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}
