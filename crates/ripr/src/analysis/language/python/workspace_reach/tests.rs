#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;
use crate::analysis::diff::ChangedLine;

fn changed(path: &str, added: &[(usize, &str)]) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from(path),
        added_lines: added
            .iter()
            .map(|(line, text)| ChangedLine {
                line: *line,
                text: (*text).to_string(),
                new_side_line: *line,
            })
            .collect(),
        removed_lines: Vec::new(),
    }
}

#[test]
fn module_level_change_searches_import_lines_for_the_module() -> Result<(), String> {
    let source = "import os\n\nRATE = 2\n\n\ndef total(amount):\n    return amount * RATE\n";
    let constant = changed("shop/settings.py", &[(3, "RATE = 2")]);
    let in_body = changed("shop/settings.py", &[(7, "    return amount * RATE")]);
    let import_only = changed("shop/settings.py", &[(1, "import os")]);
    assert!(changes_module_level(Some(source), &constant));
    assert!(!changes_module_level(Some(source), &in_body));
    // A re-pointed import is module behavior too.
    assert!(changes_module_level(Some(source), &import_only));

    let module = ModuleNeedle::of(Path::new("shop/settings.py"))
        .ok_or("a module file has a module needle")?;
    let file = Path::new("tests/test_checkout.py");
    // The adapter matches an imported module by its last segment alone.
    assert!(module.imported_by(file, "from other import settings\n"));
    assert!(module.imported_by(file, "import shop.settings as cfg\n"));
    assert!(module.imported_by(file, "from shop.settings import (\n    total,\n)\n"));
    // Another package's module of the same name, imported from.
    assert!(!module.imported_by(file, "from other.settings import total\n"));
    // A relative import names the package only from inside it.
    assert!(!module.imported_by(file, "from .settings import total\n"));
    assert!(module.imported_by(Path::new("shop/cart.py"), "from .settings import total\n"));
    assert!(!module.imported_by(file, "settings = load()\n"));
    Ok(())
}

#[test]
fn a_route_literal_without_a_word_cannot_be_searched_for() {
    let mut needles = HashSet::new();
    let routed = "@app.get(\"/items/{item_id}\")\ndef read_item(item_id):\n    return item_id\n";
    assert!(seed_lines(routed.lines(), &mut needles).is_some());
    assert!(needles.contains("items") && needles.contains("read_item"));
    let root = "@app.get(\n    \"/\",\n)\ndef index():\n    return 1\n";
    assert!(seed_lines(root.lines(), &mut HashSet::new()).is_none());
    // An empty literal that is not a route is just a value.
    let parametrized =
        "@pytest.mark.parametrize(\"value\", [\"\", \"x\"])\ndef test_v(value):\n    pass\n";
    assert!(seed_lines(parametrized.lines(), &mut HashSet::new()).is_some());
}

#[test]
fn src_layout_package_is_imported_by_its_own_name() -> Result<(), String> {
    let module = ModuleNeedle::of(Path::new("src/shop/__init__.py"))
        .ok_or("a package init has a module needle")?;
    let file = Path::new("tests/test_shop.py");
    assert!(module.imported_by(file, "from shop import Client\n"));
    assert!(module.imported_by(file, "from shop.api import Client\n"));
    assert!(!module.imported_by(file, "from other.shop import Client\n"));
    let single = ModuleNeedle::of(Path::new("src/shop.py")).ok_or("module needle")?;
    assert!(single.imported_by(file, "from shop import Client\n"));
    Ok(())
}

#[test]
fn dunder_change_searches_every_enclosing_package() -> Result<(), String> {
    let source = "class Base:\n    def __get__(self, obj, owner):\n        return self\n\n    def name(self):\n        return 1\n";
    assert!(changes_dunder(
        Some(source),
        &changed("src/cachetools/_cached.py", &[(3, "        return self")])
    ));
    assert!(!changes_dunder(
        Some(source),
        &changed("src/cachetools/_cached.py", &[(6, "        return 1")])
    ));
    let module = ModuleNeedle::with_ancestors(Path::new("src/cachetools/_cached.py"))
        .ok_or("ancestor needle")?;
    assert!(module.imported_by(
        Path::new("tests/test_method.py"),
        "from cachetools import cachedmethod\n"
    ));
    Ok(())
}

#[test]
fn a_fixture_over_a_changed_name_joins_the_needles() {
    let needles: HashSet<String> = ["make_order".to_string()].into_iter().collect();
    let conftest = "import pytest\n\n\n@pytest.fixture\ndef order():\n    return make_order(3)\n\n\n@pytest.fixture(name=\"cart\")\ndef _cart(order):\n    return [order]\n\n\n@pytest.fixture\ndef unrelated():\n    return 1\n";
    let first = fixtures_over(conftest, &needles);
    assert_eq!(first, vec!["order".to_string()]);
    // The next round sees `order` as a needle, so `cart` (by its
    // `name=` override) follows.
    let mut grown = needles.clone();
    grown.extend(first);
    let second = fixtures_over(conftest, &grown);
    assert!(second.contains(&"cart".to_string()) && !second.contains(&"unrelated".to_string()));
}

#[test]
fn a_conftest_already_reaching_is_rescanned_for_fixtures_built_on_fixtures() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-reach-chained-fixture-{}", std::process::id()));
    let files = [
        (
            "orders.py",
            "def make_order(count):\n    if count > 2:\n        return count * 3\n    return count\n",
        ),
        (
            "tests/conftest.py",
            "import pytest\n\nfrom orders import make_order\n\n\n@pytest.fixture\ndef cart(order):\n    return [order]\n\n\n@pytest.fixture\ndef order():\n    return make_order(3)\n",
        ),
        (
            "tests/test_cart.py",
            "def test_cart(cart):\n    assert cart == [9]\n",
        ),
        ("filler/a.py", "def a(value):\n    return value\n"),
        ("filler/b.py", "def b(value):\n    return value\n"),
    ];
    for (path, text) in files {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
        }
        std::fs::write(&full, text).map_err(|err| format!("write: {err}"))?;
    }
    let changed_files = vec![changed("orders.py", &[(2, "    if count > 2:")])];
    let changed_paths: BTreeSet<String> = ["orders.py".to_string()].into_iter().collect();
    let discovered = files.iter().map(|(path, _)| PathBuf::from(path)).collect();
    let admission = admit_by_reach(
        &root,
        discovered,
        &changed_files,
        &changed_paths,
        3,
        1 << 20,
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
    let admission = admission.ok_or("reach scan fell back")?;
    // `cart` joins the needles only after `order` does, in the conftest
    // that already reached in the first round.
    assert!(
        admission
            .kept
            .contains(&PathBuf::from("tests/test_cart.py")),
        "kept {:?}",
        admission.kept
    );
    assert_eq!(admission.refused_reaching, 0);
    assert_eq!(admission.refused_unreached, 2);
    Ok(())
}

#[test]
fn an_aliased_fixture_decorator_still_marks_a_fixture() {
    let needles: HashSet<String> = ["make_order".to_string()].into_iter().collect();
    let conftest = "from pytest import (\n    fixture as fx,\n    mark,\n)\n\n\n@fx\ndef order():\n    return make_order(3)\n\n\n@mark.slow\ndef helper():\n    return make_order(1)\n";
    assert_eq!(fixtures_over(conftest, &needles), vec!["order".to_string()]);
    let unaliased =
        "from other import fixture as fx\n\n\n@fx\ndef order():\n    return make_order(3)\n";
    assert!(fixtures_over(unaliased, &needles).is_empty());
}

#[test]
fn a_fixture_calling_an_owner_by_its_import_alias_joins_the_needles() {
    let needles: HashSet<String> = ["make_order".to_string()].into_iter().collect();
    let conftest = "import pytest\n\nfrom orders import make_order as build\n\n\n@pytest.fixture\ndef order():\n    return build(3)\n";
    assert_eq!(fixtures_over(conftest, &needles), vec!["order".to_string()]);
}

#[test]
fn a_fixture_body_ends_at_its_logical_header_and_body() {
    let needles: HashSet<String> = ["make_order".to_string()].into_iter().collect();
    let multiline = "@pytest.fixture\ndef order(\nrequest,  # )\nlabel=\")\",\n):\n    \"\"\"Doc.\n\nColumn zero.\n    \"\"\"\n    return make_order(3)\n";
    assert_eq!(
        fixtures_over(multiline, &needles),
        vec!["order".to_string()]
    );
    // The body still ends at the next logical line at the def's indent:
    // a later plain function calling the owner is not the fixture's.
    let ended = "@pytest.fixture(\nscope=\"module\",\n)\ndef order(\n):\n    return 3\n\n\ndef helper():\n    return make_order(1)\n";
    assert!(fixtures_over(ended, &needles).is_empty());
    let lines = [
        "def f(a,  # (",
        "b='(',",
        "):",
        "    s = '''x",
        "y'''",
        "    t = 1 \\",
        "+ 2",
        "z = 0",
    ];
    assert_eq!(
        continuation_lines(&lines),
        vec![false, true, true, false, true, false, true, false]
    );
}

#[test]
fn import_statements_read_every_spelling_python_accepts() {
    let source = "from pytest\timport fixture as fx\nfrom  pytest  import(fixture  as  fy)\nfrom.orders import make_order as build\nimport os; from pytest import fixture as fz\nfrom pytest import \\\n    fixture as fw\nfrom pytest import (  # fixtures (and more)\n    # decorator\n    fixture as fv,  # alias\n)\nfrom_x = 1\npass; from pytest import fixture as fu\nimport os; '#'; from pytest import fixture as ft\ntry: from pytest import fixture as fs\nexcept ImportError: pass\nNOTE = \"\"\"\nimport not_an_import\n\"\"\"\n";
    let statements: Vec<String> = import_statements(source).collect();
    assert_eq!(
        statements,
        vec![
            "from pytest import fixture as fx",
            "from pytest import ( fixture as fy )",
            "from .orders import make_order as build",
            "import os",
            "from pytest import fixture as fz",
            "from pytest import fixture as fw",
            "from pytest import ( fixture as fv , )",
            "from pytest import fixture as fu",
            "import os",
            "from pytest import fixture as ft",
            "from pytest import fixture as fs",
        ]
    );
    assert_eq!(
        fixture_aliases(source),
        vec!["fx", "fy", "fz", "fw", "fv", "fu", "ft", "fs"]
    );
    let needles: HashSet<String> = ["make_order".to_string()].into_iter().collect();
    assert_eq!(imported_aliases(source, &needles), vec!["build"]);
}

#[test]
fn only_conftests_on_a_changed_file_or_reaching_test_chain_are_structural() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-reach-conftest-chain-{}", std::process::id()));
    let files = [
        (
            "orders.py",
            "def make_order(count):\n    if count > 2:\n        return count * 3\n    return count\n",
        ),
        ("tests/conftest.py", "import pytest\n"),
        (
            "tests/test_a.py",
            "from orders import make_order\n\n\ndef test_a():\n    assert make_order(3) == 9\n",
        ),
        (
            "other/conftest.py",
            "import pytest\nfrom other.helpers import h\n",
        ),
        ("other/helpers.py", "def h():\n    return 1\n"),
        ("other/test_b.py", "def test_b():\n    assert True\n"),
    ];
    for (path, text) in files {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
        }
        std::fs::write(&full, text).map_err(|err| format!("write: {err}"))?;
    }
    let changed_files = vec![changed("orders.py", &[(2, "    if count > 2:")])];
    let changed_paths: BTreeSet<String> = ["orders.py".to_string()].into_iter().collect();
    let discovered = files.iter().map(|(path, _)| PathBuf::from(path)).collect();
    let admission = admit_by_reach(
        &root,
        discovered,
        &changed_files,
        &changed_paths,
        3,
        1 << 20,
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
    let admission = admission.ok_or("reach scan fell back")?;
    // The unrelated `other/conftest.py` neither takes a slot nor makes
    // what it imports count as reaching.
    assert_eq!(
        admission.kept,
        ["orders.py", "tests/conftest.py", "tests/test_a.py"].map(PathBuf::from)
    );
    assert_eq!(admission.refused_reaching, 0);
    assert_eq!(admission.refused_unreached, 3);
    Ok(())
}

#[test]
fn an_unreadable_changed_file_keeps_the_plain_cap() -> Result<(), String> {
    // The changed file is missing from the worktree, so what it defines
    // is unknown and admission must not claim the rest cannot reach it.
    let root = std::env::temp_dir().join(format!(
        "ripr-reach-unreadable-changed-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    std::fs::write(root.join("other.py"), "def other():\n    return 1\n")
        .map_err(|err| format!("write: {err}"))?;
    let changed_files = vec![changed("orders.py", &[(2, "    if count > 2:")])];
    let changed_paths: BTreeSet<String> = ["orders.py".to_string()].into_iter().collect();
    let discovered = vec![PathBuf::from("orders.py"), PathBuf::from("other.py")];
    let admission = admit_by_reach(
        &root,
        discovered,
        &changed_files,
        &changed_paths,
        1,
        1 << 20,
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
    assert!(admission.is_none());
    Ok(())
}

#[test]
fn a_route_of_placeholders_alone_cannot_be_searched_for() {
    let routed = "@app.get(\"/{item_id}\")\ndef read_item(item_id):\n    return item_id\n";
    assert!(seed_lines(routed.lines(), &mut HashSet::new()).is_none());
    let flask = "@app.route(\"/<name>/<int:page>\")\ndef page(name, page):\n    return name\n";
    assert!(seed_lines(flask.lines(), &mut HashSet::new()).is_none());
    let annotated = "RATES: dict[str, int] = {}\n";
    let mut needles = HashSet::new();
    assert!(seed_lines(annotated.lines(), &mut needles).is_some());
    assert!(needles.contains("RATES"));
}

#[test]
fn import_targets_resolve_relative_and_suffix_match_absolute_imports() {
    let source =
        "from . import helpers\nfrom ..common import assert_ok as ok\nimport pkg.util, other\n";
    let targets: Vec<String> = import_targets(Path::new("tests/unit/test_a.py"), source)
        .into_iter()
        .map(|target| match target {
            ImportTarget::Exact(path) => format!("exact:{path}"),
            ImportTarget::Suffix(path) => format!("suffix:{path}"),
        })
        .collect();
    for expected in [
        "exact:tests/unit/helpers.py",
        "exact:tests/common.py",
        "exact:tests/common/assert_ok.py",
        "suffix:pkg/util.py",
        "suffix:other/__init__.py",
    ] {
        assert!(
            targets.iter().any(|target| target == expected),
            "missing {expected} in {targets:?}"
        );
    }
    assert!(
        !targets.iter().any(|target| target.contains("/ok")),
        "an alias is not a module: {targets:?}"
    );
}
