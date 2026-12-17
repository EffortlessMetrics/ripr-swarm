#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #17865: an assertion on a method-result local observes the change only
//! through the part of the result it reads.
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{
    assertion_runs_after_bind, changed_result_selectors, line_selectors, oracle_reads_result_local,
    result_local_mutated,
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

#[test]
fn line_selectors_read_stores_keys_and_keywords() {
    assert_eq!(line_selectors("    out[\"a\"] = 1"), vec!["a"]);
    assert_eq!(line_selectors("    out[0] += 1"), vec!["0"]);
    assert_eq!(line_selectors("    self.kind = \"plain\""), vec!["kind"]);
    assert_eq!(
        line_selectors("    return Out(kind=\"plain\", status=200)"),
        vec!["kind", "status"]
    );
    assert_eq!(
        line_selectors("    return {'k': 1, \"j\": x}"),
        vec!["k", "j"]
    );
    assert_eq!(
        line_selectors("    setattr(out, \"kind\", v)"),
        vec!["kind"]
    );
    // Reads, comparisons and plain locals store nothing a result carries.
    assert!(line_selectors("    if out[\"a\"] == 1 and x.y >= 2:").is_empty());
    assert!(line_selectors("    total = base - bonus  # out[\"a\"] = 1").is_empty());
}

#[test]
fn only_the_whole_local_or_a_changed_selector_is_read() {
    let keys = [
        "Cache-Control".to_string(),
        "kind".to_string(),
        "1".to_string(),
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
        ),
        vec!["kind"]
    );
    assert_eq!(
        super::changed_line_selectors(
            "    out = {\"a\": 1, \"b\": f(2, 3)}",
            "    out = {\"a\": 1}"
        ),
        vec!["b"]
    );
    assert_eq!(
        super::changed_line_selectors("    out[\"a\"] = 2", "    out[\"a\"] = 1"),
        vec!["a"]
    );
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
    assert_eq!(paths, vec![super::nested::member_path("status", "code")]);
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
