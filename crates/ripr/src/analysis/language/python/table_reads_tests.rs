#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::{LexedSource, dict_literal_names, unsafe_table_uses, unsafe_table_uses_lexed};
use std::collections::BTreeSet;

type Check = Result<(), String>;

fn unsafe_in(source: &str, defining_line: Option<usize>) -> BTreeSet<String> {
    unsafe_table_uses(source, &|word| word == "RATES", defining_line)
}

fn assert_safe(source: &str) -> Check {
    let found = unsafe_in(source, Some(1));
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "expected a safe read in {source:?}, found {found:?}"
        ))
    }
}

fn assert_unsafe(source: &str) -> Check {
    if unsafe_in(source, Some(1)).contains("RATES") {
        Ok(())
    } else {
        Err(format!("expected a possible write in {source:?}"))
    }
}

const DEFINITION: &str = "RATES = {\"gold\": 10}\n";

#[test]
fn definition_imports_and_pure_reads_are_safe() -> Check {
    assert_safe(&format!(
        "{DEFINITION}\ndef price(tier):\n    return RATES.get(tier, 0)\n"
    ))?;
    assert_safe(&format!(
        "{DEFINITION}\ndef price(tier):\n    return RATES[tier]\n"
    ))?;
    assert_safe("from hostile.settings import RATES, price\n\n__all__ = [\"RATES\"]\n")?;
    assert_safe("import hostile.settings\n\nvalue = hostile.settings.RATES.get(\"gold\")\n")?;
    assert_safe("RATES: dict = {\"gold\": 10}\n")
}

#[test]
fn in_place_writes_aliases_and_bare_uses_are_unsafe() -> Check {
    for body in [
        "RATES[\"gold\"] = 1",
        "RATES[\"gold\"] += 1",
        "del RATES[\"gold\"]",
        "RATES.update({\"gold\": 1})",
        "RATES.setdefault(\"x\", 1)",
        "RATES.pop(\"gold\")",
        "RATES |= {\"gold\": 1}",
        "alias = RATES",
        "alias = RATES; alias[\"gold\"] = 1",
        "other = dict(RATES)",
        "for tier in RATES: pass",
        "total = [RATES[t] for t in (1, 2)]",
        "RATES, other = {}, 1",
        "(RATES := {})",
        "print(f\"{RATES.update({})}\")",
        "RATES = {}",
        "global RATES",
        "x = RATES",
    ] {
        assert_unsafe(&format!("{DEFINITION}\ndef run():\n    {body}\n"))?;
    }
    assert_unsafe("from hostile.settings import RATES as table\n")?;
    assert_unsafe("import hostile.settings as settings\nsettings.RATES[\"a\"] = 1\n")
}

#[test]
fn a_second_definition_or_a_lexing_error_is_unsafe() -> Check {
    assert_unsafe(&format!("{DEFINITION}RATES = {{}}\n"))?;
    assert_unsafe("RATES = {\"gold\": 10}\nx = \"unterminated\n")
}

#[test]
fn only_a_foreign_definition_with_no_defining_line_is_unsafe() {
    assert!(unsafe_in(DEFINITION, None).contains("RATES"));
}

#[test]
fn module_scope_dict_literals_are_found() {
    let source = "RATES = {\"a\": 1}\nNAMES: dict = {}\nLIMIT = 3\nx = y = {}\n\ndef f():\n    LOCAL = {}\n\nclass Box:\n    FIELD = {}\n";
    let names = dict_literal_names(source);
    assert!(names.contains("RATES"), "{names:?}");
    assert!(names.contains("NAMES"), "{names:?}");
    assert!(names.contains("x"), "{names:?}");
    assert!(!names.contains("LIMIT"), "{names:?}");
    assert!(!names.contains("LOCAL"), "{names:?}");
    assert!(!names.contains("FIELD"), "{names:?}");
}

#[test]
fn a_definition_after_an_indented_block_is_still_found_and_scanned() -> Check {
    let source = "def first():\n    return 1\n\n\nRATES = {\"a\": 1}\n";
    assert!(dict_literal_names(source).contains("RATES"));
    // The defining statement after a block is the allowed definition, not a write.
    assert!(unsafe_in(source, Some(5)).is_empty());
    // A write after a block is still seen.
    assert_unsafe("def first():\n    return 1\n\n\nRATES[\"a\"] = 2\n")?;
    // So is an import after a block.
    assert_safe("def first():\n    return 1\n\nfrom hostile.settings import RATES\n")
}

#[test]
fn a_semicolon_cannot_hide_a_write_behind_an_import() -> Check {
    assert_unsafe("from hostile.settings import RATES; RATES[\"a\"] = 5\n")?;
    assert_unsafe("import os; RATES[\"a\"] = 5\n")?;
    assert_safe("from hostile.settings import RATES; import os\n")
}

#[test]
fn a_multi_line_fstring_is_scanned_whole() -> Check {
    assert_unsafe("x = f\"\"\"\n{RATES.clear()}\n\"\"\"\n")
}

#[test]
fn the_defining_line_need_not_be_the_first() {
    let source = "# rates\n\nRATES = {\"a\": 1}\n";
    assert!(unsafe_in(source, Some(3)).is_empty());
    assert!(unsafe_in(source, Some(1)).contains("RATES"));
}

#[test]
fn a_parenthesized_dict_definition_is_found() {
    for source in [
        "RATES = ({\"a\": 1})\n",
        "RATES = (({\"a\": 1}))\n",
        "RATES: dict = ({\"a\": 1})\n",
    ] {
        assert!(dict_literal_names(source).contains("RATES"), "{source}");
    }
    assert!(!dict_literal_names("RATES = f({\"a\": 1})\n").contains("RATES"));
}

#[test]
fn a_method_call_on_a_subscripted_value_is_a_possible_write() -> Check {
    assert_unsafe("def f(x):\n    RATES[\"k\"].append(x)\n")?;
    assert_unsafe("def f():\n    return RATES[\"k\"].pop()\n")?;
    assert_unsafe("def f(i):\n    RATES[i][0].sort()\n")?;
    // Controls: bare subscript reads stay safe.
    assert_safe("def f():\n    return RATES[\"k\"]\n")?;
    assert_safe("def f(i):\n    return RATES[i] + 1\n")
}

#[test]
fn a_definition_after_a_semicolon_continuation_is_found() {
    for source in [
        "MARKER = 0; \\\nRATES = {\"a\": 1}\n",
        "MARKER = 0; RATES = {\"a\": 1}\n",
    ] {
        let names = dict_literal_names(source);
        assert!(names.contains("RATES"), "{source}");
        assert!(!names.contains("MARKER"), "{source}");
    }
    // A definition nested under a block is still not a module constant.
    assert!(!dict_literal_names("if flag:\n    RATES = {\"a\": 1}\n").contains("RATES"));
}

#[test]
fn an_import_prefix_or_a_module_attribute_does_not_make_a_write_safe() -> Check {
    assert_unsafe("import os; RATES[\"k\"] = 1\n")?;
    assert_unsafe("import os; RATES.update({})\n")?;
    assert_unsafe("import settings\nsettings.RATES[\"k\"] = 1\n")?;
    assert_unsafe("import settings\nsettings.RATES.update({})\n")?;
    assert_unsafe("import settings\nalias = settings.RATES\n")
}

#[test]
fn every_name_filtered_to_a_watched_set_matches_watching_that_set() {
    // The foreign index persists one file's unsafe uses of every name and
    // filters them to the workspace's tables (#10914), which holds only if a
    // name's verdict reads its own tokens alone.
    let sources = [
        "from .t import RATES, LIMITS as L\nRATES.update(x)\nL[k] = 1\nprint(RATES.get(k))\n",
        "x = f\"{RATES} {OTHER}\"\nreturn LIMITS[k]\nfor v in LIMITS[k].items(): pass\n",
        "RATES = {\"gold\": 10}\nx = \"unterminated\n",
        "def f():\n    alias = RATES\n    return OTHER[0]\n",
    ];
    for source in sources {
        let every: BTreeSet<String> =
            unsafe_table_uses_lexed(source, &LexedSource::new(source), &|_| true, None);
        for watched in [
            &["RATES"][..],
            &["LIMITS", "OTHER"],
            &["RATES", "LIMITS", "L"],
        ] {
            let filtered: BTreeSet<String> = every
                .iter()
                .filter(|name| watched.contains(&name.as_str()))
                .cloned()
                .collect();
            let direct = unsafe_table_uses(source, &|word| watched.contains(&word), None);
            assert_eq!(filtered, direct, "{source:?} watching {watched:?}");
        }
    }
    assert!(
        dict_literal_names("RATES = {\"gold\": 10}\nx = \"unterminated\n").contains("RATES"),
        "a lexing error keeps the names before it"
    );
}
