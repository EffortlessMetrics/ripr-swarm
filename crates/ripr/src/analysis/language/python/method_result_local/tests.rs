#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #17865: an assertion on a method-result local observes the change only
//! through the part of the result it reads.
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{
    assertion_runs_after_bind, changed_result_selectors, condition_header_suite, line_selectors,
    oracle_reads_result_local, result_local_mutated,
};
use std::path::Path;

const HEADERS: &str = "class View:\n    def headers_for(self, status):\n        headers = {\"Content-Type\": \"text/plain\"}\n        if status >= 500:\n            headers[\"Cache-Control\"] = \"no-cache\"\n        else:\n            headers[\"Cache-Control\"] = \"public\"\n        return headers\n";

fn selectors_for(line: usize, old: Option<&str>) -> Result<Option<Vec<String>>, String> {
    let owners = extract_owners(Path::new("src/view.py"), HEADERS);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.headers_for")
        .ok_or("expected the headers_for owner")?;
    let line_text = HEADERS.lines().nth(line - 1).ok_or("expected the line")?;
    Ok(changed_result_selectors(
        Some(HEADERS),
        owner,
        line,
        line_text,
        old,
    ))
}

#[test]
fn a_changed_store_selects_only_its_own_key() -> Result<(), String> {
    assert_eq!(
        selectors_for(
            5,
            Some("            headers[\"Cache-Control\"] = \"no-store\"")
        )?,
        Some(vec!["Cache-Control".to_string()])
    );
    Ok(())
}

#[test]
fn a_changed_condition_selects_the_stores_after_it() -> Result<(), String> {
    // `Content-Type` is written before the condition, so it cannot depend on it.
    assert_eq!(
        selectors_for(4, Some("        if status > 500:"))?,
        Some(vec!["Cache-Control".to_string()])
    );
    Ok(())
}

/// #18730 review: a changed value selects only the stores whose value reads
/// it, and a changed condition only the stores in its own branches; the
/// `stable` store after the branches runs on every path.
#[test]
fn only_a_changed_condition_selects_its_own_branch_stores() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self, status):\n        code = 10\n        out = {\"code\": code, \"stable\": 7}\n        if status >= 500:\n            out[\"a\"] = 1\n        elif status >= 400:\n            out[\"b\"] = 1\n        else:\n            out[\"c\"] = 2\n        out[\"stable\"] = 7\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    let line = |n: usize| OWNER.lines().nth(n - 1).unwrap_or_default();
    assert_eq!(
        changed_result_selectors(Some(OWNER), owner, 3, line(3), Some("        code = 20")),
        Some(vec!["code".to_string()])
    );
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            5,
            line(5),
            Some("        if status > 500:")
        ),
        Some(vec!["a".to_string(), "b".to_string(), "c".to_string()])
    );
    Ok(())
}

/// #18742: a later rebinding ends the changed value's reach, and a store
/// after the branches overwrites what the branches stored under that key.
#[test]
fn rebinding_and_overwrites_end_the_changed_selectors() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self, status):\n        code = 20\n        code = 7\n        out = {\"stable\": code}\n        if status >= 500:\n            out[\"k\"] = 1\n            out[\"a\"] = 1\n        else:\n            out[\"k\"] = 2\n        out[\"k\"] = 7\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    let line = |n: usize| OWNER.lines().nth(n - 1).unwrap_or_default();
    // The changed `code = 20` is replaced before `stable` reads `code`.
    assert_eq!(
        changed_result_selectors(Some(OWNER), owner, 3, line(3), Some("        code = 10")),
        None
    );
    // The unrebound `code = 7` still reaches `stable`.
    assert_eq!(
        changed_result_selectors(Some(OWNER), owner, 4, line(4), Some("        code = 8")),
        Some(vec!["stable".to_string()])
    );
    // `k` is overwritten after the branches; `a` is not.
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            6,
            line(6),
            Some("        if status > 500:")
        ),
        Some(vec!["a".to_string()])
    );
    Ok(())
}

/// #18743 review: a rebinding that reads the changed name (`code = int(code)`)
/// carries the changed value on, so later stores that read it still count;
/// a rebinding that does not read it still ends the scan.
#[test]
fn a_rebinding_that_reads_the_name_carries_the_change_on() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self):\n        code = 20\n        code = int(code)\n        out = {\"k\": code}\n        code = 7\n        out[\"late\"] = code\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    let line = OWNER.lines().nth(2).ok_or("expected the line")?;
    assert_eq!(
        changed_result_selectors(Some(OWNER), owner, 3, line, Some("        code = 10")),
        Some(vec!["k".to_string()])
    );
    Ok(())
}

/// #18730 review: the dict-literal reader drops quotes, so an integer key of
/// any width, even past `i64`, is not taken for the string key it spells.
#[test]
fn a_wide_integer_dict_key_is_not_a_string_selector() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self):\n        return {9223372036854775808: 20, \"9223372036854775808\": 7}\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    let line = OWNER.lines().nth(2).ok_or("expected the line")?;
    let selectors = changed_result_selectors(
        Some(OWNER),
        owner,
        3,
        line,
        Some("        return {9223372036854775808: 10, \"9223372036854775808\": 7}"),
    );
    // #19558: the changed integer key is the integer selector, never the
    // unchanged string key that spells the same digits.
    assert_eq!(selectors, Some(vec!["#9223372036854775808".to_string()]));
    Ok(())
}

/// #18730 review: a hexadecimal integer key is not the string key it spells.
#[test]
fn a_hex_integer_dict_key_is_not_a_string_selector() -> Result<(), String> {
    const OWNER: &str =
        "class View:\n    def build(self):\n        return {0x10: 20, \"0x10\": 7}\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    let line = OWNER.lines().nth(2).ok_or("expected the line")?;
    let selectors = changed_result_selectors(
        Some(OWNER),
        owner,
        3,
        line,
        Some("        return {0x10: 10, \"0x10\": 7}"),
    );
    // The dict-literal reader reads quoted and decimal keys only, so the
    // changed hex key selects nothing and the unchanged string key is not a
    // change: no selector at all, which withholds credit.
    assert_eq!(selectors, None);
    Ok(())
}

/// #19558: a decimal integer key of a returned display is the integer
/// selector `response[16]` reads; hex, underscored, float and computed keys
/// read as none.
#[test]
fn a_decimal_dict_key_is_an_integer_selector() -> Result<(), String> {
    for (new, old, expected) in [
        (
            "{16: [7, 8], \"a\": 1}",
            "{16: [8, 7], \"a\": 1}",
            Some(vec!["#16"]),
        ),
        ("{\"a\": 1, -2: 9}", "{\"a\": 1, -2: 8}", Some(vec!["#-2"])),
        ("{0x10: 20}", "{0x10: 10}", None),
        ("{1_0: 20}", "{1_0: 10}", None),
        ("{1.5: 20}", "{1.5: 10}", None),
        ("{f(1, 2): 20}", "{f(1, 2): 10}", None),
    ] {
        let owner_source = format!("class View:\n    def build(self):\n        return {new}\n");
        let owners = extract_owners(Path::new("src/view.py"), &owner_source);
        let owner = owners
            .iter()
            .find(|owner| owner.qualified_name == "View.build")
            .ok_or("expected the build owner")?;
        let line = owner_source.lines().nth(2).ok_or("expected the line")?;
        let selectors = changed_result_selectors(
            Some(&owner_source),
            owner,
            3,
            line,
            Some(&format!("        return {old}")),
        );
        let expected =
            expected.map(|keys| keys.into_iter().map(str::to_string).collect::<Vec<_>>());
        assert_eq!(selectors, expected, "{new}");
    }
    assert!(oracle_reads_result_local(
        "assert response[16] == [7, 8]",
        "response",
        Some(&["#16".to_string()])
    ));
    assert!(!oracle_reads_result_local(
        "assert response[\"16\"] == [7, 8]",
        "response",
        Some(&["#16".to_string()])
    ));
    Ok(())
}

/// #19558: a condition whose closing `):` sits on the next line at the
/// header's indentation still credits branch stores.
#[test]
fn a_continued_condition_header_selects_its_branch_stores() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self, status):\n        out = {\"stable\": 1}\n        if (status >= 500\n        ):\n            out[\"a\"] = 1\n        else:\n            out[\"b\"] = 2\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            4,
            OWNER.lines().nth(3).ok_or("line")?,
            Some("        if (status > 500\n        ):")
        ),
        Some(vec!["a".to_string(), "b".to_string()])
    );
    Ok(())
}

/// #19558: a later store whose value reads a changed name on a continuation
/// line selects that store.
#[test]
fn a_continued_store_value_reads_the_changed_name() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = (\n            mode\n        )\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            3,
            OWNER.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        Some(vec!["policy".to_string()])
    );
    Ok(())
}

/// #19558: a continuation line must not extend into the next statement.
#[test]
fn a_continued_store_does_not_read_a_later_plain_name() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = (\n            \"fixed\"\n        )\n        out[\"other\"] = mode\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            3,
            OWNER.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        Some(vec!["other".to_string()])
    );
    assert!(!oracle_reads_result_local(
        "assert response[\"policy\"] == \"strict\"",
        "response",
        Some(&["other".to_string()])
    ));
    Ok(())
}

/// #19558 review: a closed store on the same line must not absorb a later
/// selector's continuation lines.
#[test]
fn a_closed_same_line_store_does_not_borrow_another_selectors_continuation() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        return {\"a\": 1, \"b\": (\n            mode\n        )}\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            3,
            OWNER.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        Some(vec!["b".to_string()])
    );
    Ok(())
}

/// #19558 Devin: a wrapped dict value must not borrow a sibling entry on the
/// continuation lines that close only the wrapped value's brackets.
#[test]
fn a_wrapped_dict_value_does_not_borrow_sibling_reads() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        return {\"policy\": (\n            \"fixed\"\n        ), \"other\": mode}\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            3,
            OWNER.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        Some(vec!["other".to_string()])
    );
    Ok(())
}

/// #19558 Devin: continuation lines append quote-masked text, so a string
/// literal spelling the changed name does not credit the store.
#[test]
fn a_continued_store_value_does_not_read_a_quoted_name_literal() -> Result<(), String> {
    const FIXED: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = (\n            \"mode\"\n        )\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), FIXED);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(FIXED),
            owner,
            3,
            FIXED.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        None
    );
    const INTERPOLATED: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = (\n            f\"{mode}\"\n        )\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), INTERPOLATED);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(INTERPOLATED),
            owner,
            3,
            INTERPOLATED.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        Some(vec!["policy".to_string()])
    );
    Ok(())
}

/// #19558 Devin: a header uses `lambda` as an identifier only when it is a
/// standalone keyword outside string literals.
#[test]
fn a_lambda_identifier_in_a_condition_header_is_not_the_lambda_keyword() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self, lambda_count):\n        out = {\"stable\": 1}\n        if lambda_count >= 500:\n            out[\"tier\"] = \"hot\"\n        else:\n            out[\"cold\"] = 2\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            4,
            OWNER.lines().nth(3).ok_or("line")?,
            Some("        if lambda_count > 500:")
        ),
        Some(vec!["tier".to_string(), "cold".to_string()])
    );
    assert_eq!(
        condition_header_suite("if kind == \"lambda\": return 1"),
        Some("return 1")
    );
    assert_eq!(
        condition_header_suite("if (lambda: 1)() and ready: return 2"),
        Some("return 2")
    );
    assert_eq!(
        condition_header_suite("if pick(lambda value: value, 1): return 3"),
        Some("return 3")
    );
    assert_eq!(
        condition_header_suite("if any(map(lambda x: x > 1, items)): return 4"),
        Some("return 4")
    );
    assert_eq!(condition_header_suite("if apply(lambda: 1,"), None);
    Ok(())
}

/// #19558 Devin: a later overwrite removes a selector that a wrapped store had
/// credited before the result is returned.
#[test]
fn a_later_overwrite_drops_a_wrapped_store_selector_credited_from_a_changed_name()
-> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = (\n            mode\n        )\n        out[\"policy\"] = \"fixed\"\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            3,
            OWNER.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        None
    );
    Ok(())
}

/// #19881 review: `dict(mode=1)` and `self.mode` inside a wrapped value do
/// not load the changed local; a comparison still does.
#[test]
fn a_wrapped_keyword_or_attribute_is_not_a_read_of_the_local() -> Result<(), String> {
    const KEYWORD: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = dict(\n            mode=1\n        )\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), KEYWORD);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(KEYWORD),
            owner,
            3,
            KEYWORD.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        None
    );
    const ATTRIBUTE: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = (\n            self.mode\n        )\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), ATTRIBUTE);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(ATTRIBUTE),
            owner,
            3,
            ATTRIBUTE.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        None
    );
    const COMPARED: &str = "class View:\n    def build(self):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = (\n            mode == \"strict\"\n        )\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), COMPARED);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(COMPARED),
            owner,
            3,
            COMPARED.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        Some(vec!["policy".to_string()])
    );
    Ok(())
}

/// #19881 review: a conditional later overwrite leaves the wrapped store
/// credited when the replacement does not run on every path.
#[test]
fn a_conditional_later_overwrite_keeps_the_wrapped_store_selected() -> Result<(), String> {
    const OWNER: &str = "class View:\n    def build(self, flag):\n        mode = \"strict\"\n        out = {}\n        out[\"policy\"] = (\n            mode\n        )\n        if flag:\n            out[\"policy\"] = \"fixed\"\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(OWNER),
            owner,
            3,
            OWNER.lines().nth(2).ok_or("line")?,
            Some("        mode = \"loose\"")
        ),
        Some(vec!["policy".to_string()])
    );
    Ok(())
}

#[test]
fn line_selectors_read_stores_keys_and_keywords() {
    assert_eq!(line_selectors("    out[\"a\"] = 1"), vec!["a"]);
    assert_eq!(line_selectors("    out[0] += 1"), vec!["#0"]);
    // #18730 review: a string key that starts with `#` is not an integer key.
    assert_eq!(line_selectors("    out[\"#0\"] = 1"), vec!["##0"]);
    assert_eq!(line_selectors("    return {\"#0\": 1}"), vec!["##0"]);
    assert_eq!(
        line_selectors("    out[9223372036854775808] = 1"),
        vec!["#9223372036854775808"]
    );
    // #18742: an attribute selector starts with `.`, apart from string keys.
    assert_eq!(line_selectors("    self.kind = \"plain\""), vec![".kind"]);
    assert_eq!(line_selectors("    out[\".kind\"] = 1"), vec!["#.kind"]);
    // A keyword builds a dict or an object, so it selects both.
    assert_eq!(
        line_selectors("    return Out(kind=\"plain\", status=200)"),
        vec!["kind", ".kind", "status", ".status"]
    );
    // #18742: a bytes key is not the string key; `r` and `u` prefixes are.
    assert_eq!(
        line_selectors("    return {b\"k\": 1, rb'j': 2, r\"m\": 3, u'n': 4}"),
        vec!["#b:k", "#b:j", "m", "n"]
    );
    assert_eq!(line_selectors("    out[b\"k\"] = 1"), vec!["#b:k"]);
    assert!(line_selectors("    out[f\"k\"] = 1").is_empty());
    assert!(line_selectors("    return {f\"k\": 1}").is_empty());
    assert_eq!(
        line_selectors("    return {'k': 1, \"j\": x}"),
        vec!["k", "j"]
    );
    assert_eq!(
        line_selectors("    setattr(out, \"kind\", v)"),
        vec![".kind"]
    );
    // Reads, comparisons and plain locals store nothing a result carries.
    assert!(line_selectors("    if out[\"a\"] == 1 and x.y >= 2:").is_empty());
    assert!(line_selectors("    total = base - bonus  # out[\"a\"] = 1").is_empty());
}

#[test]
fn only_the_whole_local_or_a_changed_selector_is_read() {
    let keys = [
        "Cache-Control".to_string(),
        ".kind".to_string(),
        "#1".to_string(),
        "#b:raw".to_string(),
    ];
    let keys = Some(&keys[..]);
    for read in [
        "assert response == {\"Cache-Control\": \"no-store\"}",
        "assert {} == response",
        "assert response[\"Cache-Control\"] == \"no-store\"",
        "assert response['Cache-Control'] == expected",
        "assert response.get(\"Cache-Control\") == \"no-store\"",
        "assert response.kind == \"plain\"",
        "assert response[1] == 2",
        "assert response[b\"raw\"] == 2",
        "assert response.get(rb'raw') == 2",
        "assert response[r\"Cache-Control\"] == \"no-store\"",
        "self.assertEqual(response, expected)",
        "self.assertDictEqual(expected, response)",
    ] {
        assert!(oracle_reads_result_local(read, "response", keys), "{read}");
    }
    for other in [
        "assert response[\"Content-Type\"] == \"text/plain\"",
        "assert response.get('Content-Type') == \"text/plain\"",
        "assert response.status == 200",
        "assert response[0] == 1",
        // #18730 review: the string key "1" is not the integer key 1.
        "assert response[\"1\"] == 2",
        // #18730 review: nor is the string key "#1".
        "assert response[\"#1\"] == 2",
        "assert response.get('#1') == 2",
        // #18742: the attribute `kind` is not the key "kind", nor is the
        // bytes key b"raw" the string key "raw".
        "assert response[\"kind\"] == \"plain\"",
        "assert response.get(\"kind\") == \"plain\"",
        "assert response[\"raw\"] == 2",
        "assert response[f\"Cache-Control\"] == \"no-store\"",
        "assert response[key] == 1",
        "assert len(response) == 2",
        "assert response.items() == []",
        "assert sorted(response) == []",
        "assert \"response\" == x",
    ] {
        assert!(
            !oracle_reads_result_local(other, "response", keys),
            "{other}"
        );
    }
    // With no selector the change writes, only the whole local observes it.
    assert!(oracle_reads_result_local(
        "assert response == {}",
        "response",
        None
    ));
    assert!(!oracle_reads_result_local(
        "assert response[\"Cache-Control\"] == \"x\"",
        "response",
        None
    ));
}

#[test]
fn in_place_changes_to_the_local_are_mutations() {
    for body in [
        "    response.clear()\n",
        "    response.update(a=1)\n",
        "    response.pop(\"k\")\n",
        "    response[\"k\"] = 1\n",
        "    response.status = 1\n",
        "    response.items[0] += 1\n",
        "    del response[\"k\"]\n",
        "    helper(response)\n",
        "    assert normalize_result(response)\n",
        "    assert check(1, response) and response[\"code\"] == 200\n",
        "    self.assertTrue(normalize(response))\n",
        // #17695 review: parentheses, keywords, helper names and line breaks
        // cannot hide a helper that receives the local.
        "    assert normalize_result((response))\n",
        "    assert normalize_result(payload=response)\n",
        "    assert normalize_result(*response)\n",
        "    assert assert_valid(response)\n",
        "    self.assert_valid(response)\n",
        "    assert helpers.len(response) == 1\n",
        "    assert normalize_result(\n        response\n    )\n",
        "    if normalize_result(response):\n        pass\n",
        // #18706: a change made through an alias is not traced.
        "    alias = response\n    normalize(alias)\n",
        "    alias, other = response, 1\n    normalize(alias)\n",
        "    alias: dict = response\n",
        "    assert (alias := response)\n",
        // #18730 review: a body that does not parse cannot rule out an alias.
        "    alias = response\n    normalize(alias\n",
        // #18730 review: every other use may alias or change the local.
        "    alias = response or {}\n",
        "    alias = [response][0]\n",
        "    (alias, other), x = (response, 1), 2\n",
        "    (lambda len: len(response))(normalize)\n",
        "    assert all(len(response) for len in [normalize])\n",
        "    response = View().m()\n    response, ignored = {}, None\n",
        "    response [\"k\"] = 1\n",
        "    response .clear()\n",
        "    response += {}\n",
        "    with response:\n        pass\n",
        "    return response\n",
        // #18742: the visitor does not walk match guards.
        "    match 0:\n        case _ if normalize_result(response):\n            pass\n",
        // #18742: a value read out of the local and then changed changes the
        // local's nested value.
        "    response.get(\"k\").clear()\n",
        "    response.get(\"k\")[\"x\"] = 1\n",
        "    response.items()[0].append(1)\n",
        "    inner = response[\"k\"]\n    inner.clear()\n",
        "    inner = response.get(\"k\")\n    normalize(inner)\n",
        "    inner: list = response[\"k\"]\n    inner[0] = 1\n",
        "    inner = response[\"k\"]\n    deeper = inner[0]\n    deeper.append(1)\n",
        "    (inner := response[\"k\"]).clear()\n",
        "    first, second = response[\"k\"]\n",
        "    a = b = response[\"k\"]\n",
        // #18730 review: a use the expression walk does not reach (a lambda
        // default) still counts.
        "    callback = lambda value=normalize(response): value\n",
    ] {
        assert!(result_local_mutated(body, "response", &|_| false), "{body}");
    }
    for body in [
        "    response = View().m()\n",
        "    assert response[\"k\"] == 1\n",
        "    assert sorted(response) == []\n",
        "    self.assertEqual(response, {})\n",
        "    self.assertEqual(1, response)\n",
        "    assert len(response) == 1\n",
        "    assert (response[\"k\"] == 1)\n",
        "    value = response.get(\"k\")\n",
        "    other_response.clear()\n",
        "    # response.clear()\n",
        "    log(\"response.clear()\")\n",
        "    other = dict(x, response)\n",
        "    assert len((response)) == 1\n",
        "    self.assertEqual(first=response, second={})\n",
        "    assert response[\"code\"] == normalize(other)\n",
        "    assert response and response[\"k\"] == 1\n",
        "    assert not response\n",
        "    assert \"k\" in response\n",
        "    for key in response:\n        pass\n",
        "    log(f\"{response}\")\n",
        "    value = response.get(\"k\", 1) if response else None\n",
        // #18742: a value read out of the local that is itself only read.
        "    status = response[\"status\"]\n    assert status == 200\n",
        "    items = response.get(\"items\")\n    assert len(items) == 2\n",
    ] {
        assert!(
            !result_local_mutated(body, "response", &|_| false),
            "{body}"
        );
    }
}

/// #18706: a read-only builtin name the test or its module rebinds is a user
/// helper that may change its argument.
#[test]
fn shadowed_read_only_builtin_is_a_mutation() {
    let body = "    assert len(response) == 1\n";
    assert!(!result_local_mutated(body, "response", &|_| false));
    assert!(result_local_mutated(body, "response", &|name| name == "len"));
    assert!(!result_local_mutated(body, "response", &|name| name == "sorted"));
}

fn runs_after_bind(body: &str) -> Result<bool, String> {
    let source = format!("def test_headers():\n{body}");
    let tests = extract_tests(Path::new("tests/test_view.py"), &source);
    let test = tests
        .iter()
        .find(|test| test.name == "test_headers")
        .ok_or("expected the test")?;
    let assert_line = source
        .lines()
        .position(|line| line.trim_start().starts_with("assert"))
        .ok_or("expected an assertion")?
        + 1;
    Ok(assertion_runs_after_bind(
        test,
        "response",
        Some(assert_line),
    ))
}

#[test]
fn the_assertion_runs_whenever_the_bind_does() -> Result<(), String> {
    for body in [
        "    response = View().headers_for(500)\n    assert response == {}\n",
        "    response = View().headers_for(500)\n    if ready:\n        y = 1\n\n    assert response == {}\n",
        "    with mock.patch(\"a\"):\n        response = View().headers_for(500)\n        assert response == {}\n",
    ] {
        assert!(runs_after_bind(body)?, "{body}");
    }
    for body in [
        "    response = View().headers_for(500)\n    if sys.platform == \"plan9\":\n        assert response == {}\n",
        "    if flag:\n        response = View().headers_for(500)\n        assert response == {}\n",
        "    for _ in []:\n        response = View().headers_for(500)\n        assert response == {}\n",
        "    with pytest.raises(KeyError):\n        response = View().headers_for(500)\n        assert response == {}\n",
        "    with contextlib.suppress(KeyError):\n        response = View().headers_for(500)\n        assert response == {}\n",
        "    try:\n        response = View().headers_for(500)\n        assert response == {}\n    except KeyError:\n        pass\n",
        "    assert True\n",
    ] {
        assert!(!runs_after_bind(body)?, "{body}");
    }
    Ok(())
}

#[test]
fn a_changed_line_selects_only_the_re_valued_selectors() {
    assert_eq!(
        super::changed_line_selectors(
            "        return Resp(status=200, body=\"x\" * n, kind=\"html\")",
            "        return Resp(status=200, body=\"x\" * n, kind=\"plain\")",
            &[],
        ),
        vec!["kind", ".kind"]
    );
    assert_eq!(
        super::changed_line_selectors(
            "    out = {\"a\": 1, \"b\": f(2, 3)}",
            "    out = {\"a\": 1}",
            &[],
        ),
        vec!["b"]
    );
    assert_eq!(
        super::changed_line_selectors("    out[\"a\"] = 2", "    out[\"a\"] = 1", &[]),
        vec!["a"]
    );
}

/// #18920 review: a key or keyword inside a nested display or a nested call
/// writes into the value of the selector that holds it, never into the
/// result, so a same-named top-level key is not selected.
#[test]
fn a_nested_key_selects_only_the_key_that_holds_it() -> Result<(), String> {
    assert_eq!(
        super::changed_line_selectors(
            "        return {\"outer\": {\"stable\": 20}, \"stable\": [7]}",
            "        return {\"outer\": {\"stable\": 10}, \"stable\": [7]}",
            &[],
        ),
        vec!["outer"]
    );
    assert_eq!(
        line_selectors("    return Resp(meta=Inner(kind=\"x\"), status=1)"),
        vec!["meta", ".meta", "status", ".status"]
    );
    assert_eq!(
        line_selectors("    return Resp(Inner(kind=\"x\"), status=1)"),
        vec!["status", ".status"]
    );
    assert_eq!(line_selectors("    out[\"a\"] = {\"b\": 1}"), vec!["a"]);
    assert!(line_selectors("    out[\"a\"][\"b\"] = 1").is_empty());
    assert!(line_selectors("    out.meta.kind = 1").is_empty());
    assert!(line_selectors("    return [{\"k\": 1}]").is_empty());
    // A multi-line display: the nested key's line starts inside two braces.
    let source = "class View:\n    def payload_for(self, status):\n        return {\n            \"outer\": {\n                \"stable\": 20,\n            },\n            \"stable\": [7],\n        }\n";
    let owners = extract_owners(Path::new("src/view.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.payload_for")
        .ok_or("expected the payload_for owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(source),
            owner,
            5,
            "                \"stable\": 20,",
            Some("                \"stable\": 10,"),
        ),
        None
    );
    assert_eq!(
        changed_result_selectors(
            Some(source),
            owner,
            7,
            "            \"stable\": [8],",
            Some("            \"stable\": [7],"),
        ),
        Some(vec!["stable".to_string()])
    );
    Ok(())
}

fn selectors_in(owner_source: &str, line: usize, old: &str) -> Result<Option<Vec<String>>, String> {
    let owners = extract_owners(Path::new("src/view.py"), owner_source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    let text = owner_source
        .lines()
        .nth(line - 1)
        .ok_or("expected the line")?;
    Ok(changed_result_selectors(
        Some(owner_source),
        owner,
        line,
        text,
        Some(old),
    ))
}

/// #19801: a key the changed line writes and a later write replaces before
/// the return never reaches the result; the empty list says so.
#[test]
fn a_key_replaced_by_a_later_write_is_not_selected() -> Result<(), String> {
    let cases: [(&str, usize, &str, Option<Vec<String>>); 7] = [
        // A later duplicate key in the same display wins.
        (
            "class View:\n    def build(self):\n        return {'k': [7, 8], 'k': [1]}\n",
            3,
            "        return {'k': [8, 7], 'k': [1]}",
            Some(vec![]),
        ),
        // The last duplicate is the changed one: it reaches the result.
        (
            "class View:\n    def build(self):\n        return {'k': [1], 'k': [7, 8]}\n",
            3,
            "        return {'k': [1], 'k': [8, 7]}",
            Some(vec!["k".to_string()]),
        ),
        // A duplicate key on a later line of the same display.
        (
            "class View:\n    def build(self):\n        return {\n            'k': [7, 8],\n            'j': 1,\n            'k': [1],\n        }\n",
            4,
            "            'k': [8, 7],",
            Some(vec![]),
        ),
        // A later plain store into the built name.
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8], 'j': 1}\n        r['k'] = [9]\n        return r\n",
            3,
            "        r = {'k': [8, 7], 'j': 1}",
            Some(vec![]),
        ),
        // Integer subscript stores, and a store after the changed branch.
        (
            "class View:\n    def build(self, flag):\n        r = {}\n        if flag:\n            r[16] = [7, 8]\n        r[16] = [9]\n        return r\n",
            5,
            "            r[16] = [8, 7]",
            Some(vec![]),
        ),
        // A later store whose value reads the name carries the change.
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        r['k'] = r['k'] + [9]\n        return r\n",
            3,
            "        r = {'k': [8, 7]}",
            Some(vec!["k".to_string()]),
        ),
        // A store into another name replaces nothing.
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        other = {}\n        other['k'] = [9]\n        return r\n",
            3,
            "        r = {'k': [8, 7]}",
            Some(vec!["k".to_string()]),
        ),
    ];
    for (source, line, old, expected) in cases {
        assert_eq!(selectors_in(source, line, old)?, expected, "{source}");
    }
    Ok(())
}

/// #19801: a later store that some path skips does not replace the key: a
/// sibling branch, a store inside a later branch, a store after an early
/// return, or a store after the name escapes to an alias.
#[test]
fn a_later_store_some_path_skips_does_not_replace_the_key() -> Result<(), String> {
    let kept = Some(vec!["k".to_string()]);
    let cases: [(&str, usize, &str); 4] = [
        (
            "class View:\n    def build(self, flag):\n        r = {}\n        if flag:\n            r['k'] = [7, 8]\n        else:\n            r['k'] = [9]\n        return r\n",
            5,
            "            r['k'] = [8, 7]",
        ),
        (
            "class View:\n    def build(self, flag):\n        r = {'k': [7, 8]}\n        if flag:\n            r['k'] = [9]\n        return r\n",
            3,
            "        r = {'k': [8, 7]}",
        ),
        (
            "class View:\n    def build(self, flag):\n        r = {'k': [7, 8]}\n        if flag:\n            return r\n        r['k'] = [9]\n        return r\n",
            3,
            "        r = {'k': [8, 7]}",
        ),
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        out = dict(r)\n        r['k'] = [9]\n        return out\n",
            3,
            "        r = {'k': [8, 7]}",
        ),
    ];
    for (source, line, old) in cases {
        assert_eq!(selectors_in(source, line, old)?, kept, "{source}");
    }
    Ok(())
}

/// #19808 review: a later store or use the scan cannot fully read does not
/// replace the key: a value continued onto later lines, an f-string that
/// reads the name, a continuation line that uses the name, an assignment
/// expression that carries the changed value into a duplicate key, and a
/// `try` or `with` around the changed statement that can skip the store.
#[test]
fn a_store_the_scan_cannot_fully_read_does_not_replace_the_key() -> Result<(), String> {
    let kept = Some(vec!["k".to_string()]);
    let cases: [(&str, usize, &str); 10] = [
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        r['k'] = f\"\"\"\n{r['k']}\n\"\"\"\n        return r\n",
            3,
            "        r = {'k': [8, 7]}",
        ),
        (
            "class View:\n    def build(self):\n        r = Box()\n        r.k = [7, 8]\n        r.k = f\"{r.k}\"\n        return r\n",
            4,
            "        r.k = [8, 7]",
        ),
        (
            "class View:\n    def build(self):\n        return {\n            'k': (v := [7, 8]),\n            'k': v,\n        }\n",
            4,
            "            'k': (v := [8, 7]),",
        ),
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        r['k'] = (\n            r['k'] + [9]\n        )\n        return r\n",
            3,
            "        r = {'k': [8, 7]}",
        ),
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        r['k'] = (\n            [9]\n        )\n        return r\n",
            3,
            "        r = {'k': [8, 7]}",
        ),
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        r['k'] = f\"{r['k']}\"\n        return r\n",
            3,
            "        r = {'k': [8, 7]}",
        ),
        (
            "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        out = dict(\n            r,\n        )\n        r['k'] = [9]\n        return out\n",
            3,
            "        r = {'k': [8, 7]}",
        ),
        (
            "class View:\n    def build(self):\n        return {'k': (v := [7, 8]), 'k': v}\n",
            3,
            "        return {'k': (v := [8, 7]), 'k': v}",
        ),
        (
            "class View:\n    def build(self, text):\n        try:\n            r = {'k': [7, 8]}\n            int(text)\n            r['k'] = [9]\n        except ValueError:\n            pass\n        return r\n",
            4,
            "            r = {'k': [8, 7]}",
        ),
        (
            "class View:\n    def build(self, text):\n        with suppress(ValueError):\n            r = {'k': [7, 8]}\n            int(text)\n            r['k'] = [9]\n        return r\n",
            4,
            "            r = {'k': [8, 7]}",
        ),
    ];
    for (source, line, old) in cases {
        let expected = if source.contains("r.k") {
            Some(vec![".k".to_string()])
        } else {
            kept.clone()
        };
        assert_eq!(selectors_in(source, line, old)?, expected, "{source}");
    }
    // Control: a later plain attribute store replaces the attribute.
    assert_eq!(
        selectors_in(
            "class View:\n    def build(self):\n        r = Box()\n        r.k = [7, 8]\n        r.k = [9]\n        return r\n",
            4,
            "        r.k = [8, 7]",
        )?,
        Some(vec![])
    );
    // Controls: a one-line constant f-string and a plain store outside any
    // `try` still replace the key.
    for source in [
        "class View:\n    def build(self):\n        r = {'k': [7, 8]}\n        r['k'] = f\"x\"\n        return r\n",
        "class View:\n    def build(self, text):\n        if text:\n            r = {'k': [7, 8]}\n            r['k'] = [9]\n            return r\n        return {}\n",
    ] {
        let line = if source.contains("if text") { 4 } else { 3 };
        let old = if source.contains("if text") {
            "            r = {'k': [8, 7]}"
        } else {
            "        r = {'k': [8, 7]}"
        };
        assert_eq!(selectors_in(source, line, old)?, Some(vec![]), "{source}");
    }
    Ok(())
}

/// #19808 review, second pass: a walrus-bound value stored back, an inline
/// exit, and a multi-line string before an enclosing `try` keep the key;
/// a duplicate key in one display still replaces it inside a `try`.
#[test]
fn walrus_stores_inline_exits_and_multiline_strings_keep_the_key() -> Result<(), String> {
    let kept = Some(vec!["k".to_string()]);
    let cases: [(&str, usize, &str); 4] = [
        (
            "class View:\n    def build(self):\n        r = {'k': (v := [7, 8])}\n        r['k'] = v\n        return r\n",
            3,
            "        r = {'k': (v := [8, 7])}",
        ),
        (
            "class View:\n    def build(self, stop):\n        r = {}\n        for item in [0]:\n            r['k'] = [7, 8]\n            if stop: break\n            r['k'] = [9]\n        return r\n",
            5,
            "            r['k'] = [8, 7]",
        ),
        (
            "class View:\n    def build(self, stop):\n        r = {}\n        for item in [0]:\n            r['k'] = [7, 8]\n            if stop: continue\n            r['k'] = [9]\n        return r\n",
            5,
            "            r['k'] = [8, 7]",
        ),
        (
            "class View:\n    def build(self, text):\n        try:\n            note = \"\"\"\ntext\n\"\"\"\n            r = {'k': [7, 8]}\n            int(text)\n            r['k'] = [9]\n        except ValueError:\n            pass\n        return r\n",
            7,
            "            r = {'k': [8, 7]}",
        ),
    ];
    for (source, line, old) in cases {
        assert_eq!(selectors_in(source, line, old)?, kept, "{source}");
    }
    let in_try = "class View:\n    def build(self):\n        try:\n            return {\n                'k': [7, 8],\n                'k': [9],\n            }\n        except ValueError:\n            return {}\n";
    assert_eq!(
        selectors_in(in_try, 5, "                'k': [8, 7],")?,
        Some(vec![])
    );
    Ok(())
}

/// #19801: when every key the changed line writes is replaced, no read of
/// the local observes the change, not even a whole-result comparison.
#[test]
fn no_read_counts_when_every_changed_key_is_replaced() {
    let none: &[String] = &[];
    for read in [
        "assert response['k'] == [9]",
        "assert response == {'k': [9]}",
        "self.assertEqual(response, {'k': [9]})",
    ] {
        assert!(
            !oracle_reads_result_local(read, "response", Some(none)),
            "{read}"
        );
    }
}

/// #19685: a read below a selected key observes the change only through a
/// member the changed line re-values.
#[test]
fn a_read_below_a_selected_key_needs_a_re_valued_member() -> Result<(), String> {
    let source = "class View:\n    def payload_for(self, n):\n        return {\"outer\": {\"a\": 2, \"b\": 5}, \"s\": [7]}\n";
    let owners = extract_owners(Path::new("src/lib.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.payload_for")
        .ok_or("expected the payload_for owner")?;
    let line_text = source.lines().nth(2).ok_or("expected the line")?;
    let old = "        return {\"outer\": {\"a\": 1, \"b\": 5}, \"s\": [7]}";
    let selectors = changed_result_selectors(Some(source), owner, 3, line_text, Some(old))
        .ok_or("expected selectors")?;
    let keys = Some(&selectors[..]);
    for read in [
        "assert response[\"outer\"] == {\"a\": 2, \"b\": 5}",
        "assert response[\"outer\"][\"a\"] == 2",
        "assert response.get(\"outer\").get(\"a\") == 2",
        "assert response[\"outer\"].get(\"a\", 0) == 2",
        "assert response[\"outer\"].items() == []",
        "assert response == {}",
    ] {
        assert!(oracle_reads_result_local(read, "response", keys), "{read}");
    }
    for other in [
        "assert response[\"outer\"][\"b\"] == 5",
        "assert response.get(\"outer\")[\"b\"] == 5",
        "assert response[\"outer\"][key] == 5",
        "assert response[\"outer\"][\"a\"][\"x\"] == 5",
        "assert response[\"s\"] == [7]",
    ] {
        assert!(
            !oracle_reads_result_local(other, "response", keys),
            "{other}"
        );
    }
    Ok(())
}

/// #19685: members are listed only where both versions read as a dict
/// literal or keyword call; anything else lists no member, so a deeper read
/// is not credited.
#[test]
fn changed_member_paths_follow_dicts_and_keyword_calls() {
    let mut paths = Vec::new();
    super::nested::push_changed_member_paths(
        "status",
        "Status(code=2, text=\"ok\")",
        "Status(code=1, text=\"ok\")",
        &mut paths,
    );
    assert_eq!(
        paths,
        vec![
            super::nested::member_path("status", "code"),
            super::nested::member_path("status", ".code"),
        ]
    );
    let mut paths = Vec::new();
    super::nested::push_changed_member_paths(
        "outer",
        "{\"a\": {\"x\": 2}, \"b\": 5}",
        "{\"a\": {\"x\": 1}, \"b\": 5, \"c\": 0}",
        &mut paths,
    );
    let a = super::nested::member_path("outer", "a");
    assert_eq!(
        paths,
        vec![
            a.clone(),
            super::nested::member_path(&a, "x"),
            super::nested::member_path("outer", "c"),
        ]
    );
    for (new, old) in [
        ("{**base, \"a\": 2}", "{**base, \"a\": 1}"),
        ("{k: 2 for k in ks}", "{k: 1 for k in ks}"),
        ("make(2)", "make(1)"),
        ("[2, 5]", "[1, 5]"),
    ] {
        let mut paths = Vec::new();
        super::nested::push_changed_member_paths("outer", new, old, &mut paths);
        assert!(paths.is_empty(), "{new}: {paths:?}");
    }
}

/// #19685: an attribute store of a keyword call lists the call's re-valued
/// keywords below the attribute; a store with no old line lists none.
#[test]
fn an_attribute_store_lists_its_re_valued_keywords() -> Result<(), String> {
    let source = "class View:\n    def build(self):\n        self.status = Status(code=2, text=\"ok\")\n        return self\n";
    let owners = extract_owners(Path::new("src/lib.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    let line_text = source.lines().nth(2).ok_or("expected the line")?;
    let old = "        self.status = Status(code=1, text=\"ok\")";
    let selectors = changed_result_selectors(Some(source), owner, 3, line_text, Some(old))
        .ok_or("expected selectors")?;
    let keys = Some(&selectors[..]);
    assert!(oracle_reads_result_local(
        "assert result.status.code == 2",
        "result",
        keys
    ));
    assert!(!oracle_reads_result_local(
        "assert result.status.text == \"ok\"",
        "result",
        keys
    ));
    let added = changed_result_selectors(Some(source), owner, 3, line_text, None)
        .ok_or("expected selectors")?;
    assert!(!oracle_reads_result_local(
        "assert result.status.code == 2",
        "result",
        Some(&added[..])
    ));
    Ok(())
}

/// #18742: an attribute and a string key of the same name are different
/// selectors, so a store into one neither replaces nor is read through the
/// other.
#[test]
fn attributes_and_string_keys_are_separate_selectors() -> Result<(), String> {
    let attribute = selectors_in(
        "class View:\n    def build(self):\n        r = Box()\n        r.k = [7, 8]\n        r['k'] = [9]\n        return r\n",
        4,
        "        r.k = [8, 7]",
    )?;
    assert_eq!(attribute, Some(vec![".k".to_string()]));
    let keys = attribute.unwrap_or_default();
    assert!(oracle_reads_result_local(
        "assert r.k == [7, 8]",
        "r",
        Some(&keys)
    ));
    assert!(!oracle_reads_result_local(
        "assert r['k'] == [9]",
        "r",
        Some(&keys)
    ));
    let key = selectors_in(
        "class View:\n    def build(self):\n        r = Box()\n        r['k'] = [7, 8]\n        r.k = [9]\n        return r\n",
        4,
        "        r['k'] = [8, 7]",
    )?;
    assert_eq!(key, Some(vec!["k".to_string()]));
    let keys = key.unwrap_or_default();
    assert!(oracle_reads_result_local(
        "assert r['k'] == [7, 8]",
        "r",
        Some(&keys)
    ));
    assert!(!oracle_reads_result_local(
        "assert r.k == [9]",
        "r",
        Some(&keys)
    ));
    // A keyword is read either way.
    let keyword = line_selectors("    return dict(k=[7, 8])");
    assert!(oracle_reads_result_local(
        "assert r['k'] == [7, 8]",
        "r",
        Some(&keyword)
    ));
    assert!(oracle_reads_result_local(
        "assert r.k == [7, 8]",
        "r",
        Some(&keyword)
    ));
    Ok(())
}

/// #18735: list-literal return edits select changed indices only.
#[test]
fn list_literal_return_edits_select_changed_indices() -> Result<(), String> {
    const SOURCE: &str = "class View:\n    def pairs(self):\n        return [10, 7]\n";
    let owners = extract_owners(Path::new("src/view.py"), SOURCE);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.pairs")
        .ok_or("expected the pairs owner")?;
    let line = SOURCE.lines().nth(2).ok_or("expected the return line")?;
    assert_eq!(
        changed_result_selectors(Some(SOURCE), owner, 3, line, Some("        return [20, 7]")),
        Some(vec!["#0".to_string()])
    );
    assert_eq!(
        changed_result_selectors(Some(SOURCE), owner, 3, line, Some("        return [10, 8]")),
        Some(vec!["#1".to_string()])
    );
    // Without the old line (repo mode) every element may be the changed one.
    assert_eq!(
        changed_result_selectors(Some(SOURCE), owner, 3, line, None),
        Some(vec!["#0".to_string(), "#1".to_string()])
    );
    assert!(oracle_reads_result_local(
        "assert response[0] == 10",
        "response",
        Some(&["#0".to_string()])
    ));
    assert!(!oracle_reads_result_local(
        "assert response[1] == 7",
        "response",
        Some(&["#0".to_string()])
    ));
    Ok(())
}

/// #18735 fail-closed controls for list-index selectors.
#[test]
fn list_literal_index_selectors_fail_closed() -> Result<(), String> {
    const SOURCE: &str = "class View:\n    def pairs(self):\n        return [10, 7]\n";
    let owners = extract_owners(Path::new("src/view.py"), SOURCE);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.pairs")
        .ok_or("expected the pairs owner")?;
    let line = SOURCE.lines().nth(2).ok_or("expected the return line")?;
    assert_eq!(
        changed_result_selectors(
            Some(SOURCE),
            owner,
            3,
            line,
            Some("        return [10, 7, 8]")
        ),
        None
    );
    assert_eq!(
        changed_result_selectors(
            Some(SOURCE),
            owner,
            3,
            line,
            Some("        return [*items, 7]")
        ),
        None
    );
    assert!(line_selectors("    return [{\"k\": 1}]").is_empty());
    assert!(!oracle_reads_result_local(
        "assert response[9] == 1",
        "response",
        Some(&["#0".to_string()])
    ));
    assert_eq!(
        super::top_level_list_literal_elements("return [10, 7] + [1]"),
        None
    );
    assert_eq!(
        changed_result_selectors(
            Some(SOURCE),
            owner,
            3,
            "        return [20, 7,]",
            Some("        return [10, 7,]")
        ),
        Some(vec!["#0".to_string()])
    );
    Ok(())
}

/// #18735: `setattr` attribute names survive nested commas in the first argument.
#[test]
fn setattr_selector_uses_depth_zero_comma_scan() {
    assert_eq!(
        line_selectors("    setattr(get_obj(x, y), \"attr\", v)"),
        vec![".attr"]
    );
    assert_eq!(
        line_selectors("    setattr(obj, \"a, b\", v)"),
        vec![".a, b"]
    );
    assert!(line_selectors("    setattr(obj, \"a\"), \"b\", v)").is_empty());
    assert!(line_selectors("    setattr(obj, \"a\", v, extra)").is_empty());
    assert_eq!(line_selectors("    setattr(obj, \"a\", v)"), vec![".a"]);
    assert_eq!(line_selectors("    setattr(obj, \"a\", v,)"), vec![".a"]);
}

/// The selectors of `out = [20, 7]` to `out = [10, 7]` (line 3) with `after`
/// as the rest of the method body.
fn list_local_selectors(after: &str) -> Result<Option<Vec<String>>, String> {
    let source = format!("class View:\n    def pairs(self, xs):\n        out = [10, 7]\n{after}");
    let owners = extract_owners(Path::new("src/view.py"), &source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.pairs")
        .ok_or("expected the pairs owner")?;
    Ok(changed_result_selectors(
        Some(&source),
        owner,
        3,
        "        out = [10, 7]",
        Some("        out = [20, 7]"),
    ))
}

/// #18735 review: an index names the changed element only while the list is
/// returned as written. Each refused body passes `r[0] == ...` on both
/// versions under pytest.
#[test]
fn list_literal_local_is_indexed_only_when_returned_as_written() -> Result<(), String> {
    let lambda_source = "class View:\n    def pairs(self, xs):\n        f = lambda: out.reverse()\n        out = [10, 7]\n        f()\n        return out\n";
    let owners = extract_owners(Path::new("src/view.py"), lambda_source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.pairs")
        .ok_or("expected the pairs owner")?;
    assert!(
        changed_result_selectors(
            Some(lambda_source),
            owner,
            4,
            "        out = [10, 7]",
            Some("        out = [20, 7]"),
        )
        .is_none_or(|keys| !keys.iter().any(|known| known == "#0"))
    );
    for after in [
        "        return out\n",
        "\n        # unchanged below\n        total = len(xs)\n        return out\n",
        "        out[1] = 1\n        return out\n",
    ] {
        assert_eq!(
            list_local_selectors(after)?,
            Some(vec!["#0".to_string()]),
            "{after}"
        );
    }
    assert_eq!(
        list_local_selectors("        out[0] = 1\n        return out\n")?,
        Some(Vec::new())
    );
    for after in [
        "        out.reverse()\n        return out\n",
        "        out.sort()\n        return out\n",
        "        return sorted(out)\n",
        "        out.insert(0, 1)\n        return out\n",
        "        out.pop(0)\n        return out\n",
        "        del out[0]\n        return out\n",
        "        return out[1:]\n",
        "        return out[::-1]\n",
        "        return [1] + out\n",
        "        return [1, out]\n",
        "        return [out[1], out[0]]\n",
        "        out = [1, 2]\n        return out\n",
        "        if xs:\n            out = [1, 2]\n        return out\n",
        "        if xs:\n            return [1, 2]\n        return out\n",
        "        if xs: return [1, 2]\n        return out\n",
        "        f = lambda: out.reverse()\n        f()\n        return out\n",
        "        out[1] = out[0]\n        return out\n",
        "        out[-2] = 1\n        return out\n",
        "        other = out\n        other.reverse()\n        return out\n",
        "        out += xs\n        return out\n",
        "        self.pairs = out\n",
        "        if not xs:\n            return out\n        out.reverse()\n        return out\n",
        "        if not xs: return out\n        return [1, 2]\n",
        "        if xs == 0:\n            return out\n        return list(reversed(out))\n",
        "        def g(): return out\n        g().reverse()\n        return out\n",
        "        try:\n            return out\n        finally:\n            out.reverse()\n",
        "        if xs: out[0] = 5\n        return out\n",
        "        if xs:\n            out[0] = 5\n        return out\n",
        "        note = f\"{out.reverse()}\"\n        return out\n",
        "        note = f\"{out.__setitem__(0, 1)}\"\n        return out\n",
        "        def cb(): f\"{out.reverse()}\"\n        cb()\n        return out\n",
        "        cb = lambda: f\"{out.reverse()}\"\n        cb()\n        return out\n",
        "        note = f\"{len(out)}\"\n        return out\n",
    ] {
        let selectors = list_local_selectors(after)?;
        assert!(
            selectors.is_none_or(|selectors| !selectors.iter().any(|known| known == "#0")),
            "{after}"
        );
    }
    Ok(())
}

/// #18735 review: a comprehension is one expression, not a one-element list.
#[test]
fn list_comprehension_and_overridden_return_name_no_index() -> Result<(), String> {
    assert_eq!(
        super::top_level_list_literal_elements("return [x * x for x in xs]"),
        None
    );
    assert_eq!(
        super::top_level_list_literal_elements("return [sum(x for x in xs), \"a for b\"]"),
        Some(vec![
            "sum(x for x in xs)".to_string(),
            "\"a for b\"".to_string()
        ])
    );
    const SOURCE: &str = "class View:\n    def pairs(self):\n        try:\n            return [10, 7]\n        finally:\n            return [1, 7]\n";
    let owners = extract_owners(Path::new("src/view.py"), SOURCE);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.pairs")
        .ok_or("expected the pairs owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(SOURCE),
            owner,
            4,
            "            return [10, 7]",
            Some("            return [20, 7]")
        ),
        None
    );
    const ELSE_FINALLY: &str = "class View:\n    def pairs(self, xs):\n        try:\n            pass\n        except ValueError:\n            pass\n        else:\n            return [10, 7]\n        finally:\n            return [1, 7]\n";
    let owners = extract_owners(Path::new("src/view.py"), ELSE_FINALLY);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.pairs")
        .ok_or("expected the pairs owner")?;
    assert_eq!(
        changed_result_selectors(
            Some(ELSE_FINALLY),
            owner,
            8,
            "            return [10, 7]",
            Some("            return [20, 7]")
        ),
        None
    );
    Ok(())
}

/// #18735: large owners with plain assignments do not re-scan every later
/// line. Counted in line scans, so a slow machine cannot turn it red.
#[test]
fn thousand_assignment_owner_selector_scan_is_bounded() -> Result<(), String> {
    let mut source = String::from("class View:\n    def build(self):\n        seed = 1\n");
    for index in 1..1000 {
        source.push_str(&format!("        v{index} = v{}\n", index - 1));
    }
    source.push_str("        out[\"k\"] = v999\n        return out\n");
    let owners = extract_owners(Path::new("src/view.py"), &source);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.build")
        .ok_or("expected the build owner")?;
    let before = super::LINE_SCANS.with(std::cell::Cell::get);
    let _ = changed_result_selectors(
        Some(&source),
        owner,
        3,
        "        seed = 2",
        Some("        seed = 1"),
    );
    let scans = super::LINE_SCANS.with(std::cell::Cell::get) - before;
    let lines = source.lines().count();
    assert!(scans > 0, "the scan must be counted");
    assert!(
        scans <= 4 * lines,
        "{scans} line scans for {lines} owner lines"
    );
    Ok(())
}
