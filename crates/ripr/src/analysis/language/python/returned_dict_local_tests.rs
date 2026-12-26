//! Pins for the returned-dict local rewrite (#18851): when it is offered and,
//! more importantly, every shape where it must stay silent.

use super::returned_dict_local::pair_in_body;

const BUILD: &str = "\
def build(values):
    items = [value * 3 for value in values]
    errors = [value for value in values if value < 0]
    return {\"items\": items, \"errors\": errors}
";
const OLD_ITEMS: &str = "    items = [value * 2 for value in values]";

fn pair(source: &str, line: usize, old: &str) -> Option<(String, String)> {
    let text = source.lines().nth(line - 1)?;
    pair_in_body(source, (1, source.lines().count()), line, text, Some(old))
}

#[test]
fn a_local_feeding_one_key_is_rewritten_into_the_returned_display() {
    assert_eq!(
        pair(BUILD, 2, OLD_ITEMS),
        Some((
            "return {\"items\": ([value * 3 for value in values]), \"errors\": errors}".to_string(),
            "return {\"items\": ([value * 2 for value in values]), \"errors\": errors}".to_string(),
        )),
    );
}

#[test]
fn a_local_feeding_two_keys_changes_both_fields() {
    let source = "\
def build(n):
    base = n + 2
    return {'low': base, 'high': base * 10, 'name': 'b'}
";
    assert_eq!(
        pair(source, 2, "    base = n + 1"),
        Some((
            "return {\"low\": (n + 2), \"high\": (n + 2) * 10, \"name\": 'b'}".to_string(),
            "return {\"low\": (n + 1), \"high\": (n + 1) * 10, \"name\": 'b'}".to_string(),
        )),
    );
}

#[test]
fn no_rewrite_when_the_local_can_reach_the_result_another_way() {
    for (why, source, line, old) in [
        (
            "another line reads the local",
            "def build(values):\n    items = [v * 3 for v in values]\n    errors = [v for v in items if v < 0]\n    return {\"items\": items, \"errors\": errors}\n",
            2,
            "    items = [v * 2 for v in values]",
        ),
        (
            "another line rebinds the local",
            "def build(n):\n    items = n + 2\n    items += 1\n    return {\"items\": items, \"errors\": 0}\n",
            2,
            "    items = n + 1",
        ),
        (
            "the body returns twice",
            "def build(n):\n    items = n + 2\n    if n > 0:\n        return {\"items\": 0, \"errors\": 1}\n    return {\"items\": items, \"errors\": 0}\n",
            2,
            "    items = n + 1",
        ),
        (
            "the body reads its locals by reflection",
            "def build(n):\n    items = n + 2\n    extra = locals()\n    return {\"items\": items, \"errors\": extra}\n",
            2,
            "    items = n + 1",
        ),
        (
            "the new expression calls",
            "def build(n):\n    items = compute(n)\n    return {\"items\": items, \"errors\": 0}\n",
            2,
            "    items = n + 1",
        ),
        (
            "the old expression calls",
            "def build(n):\n    items = n + 1\n    return {\"items\": items, \"errors\": 0}\n",
            2,
            "    items = compute(n)",
        ),
        (
            "the old line binds another name",
            "def build(n):\n    items = n + 1\n    return {\"items\": items, \"errors\": 0}\n",
            2,
            "    other = n + 2",
        ),
        (
            "an f-string on another line reads the local",
            "def build(n):\n    items = n + 2\n    label = f\"{items}\"\n    return {\"items\": items, \"errors\": label}\n",
            2,
            "    items = n + 1",
        ),
        (
            "an f-string in the return reads the local",
            "def build(n):\n    items = n + 2\n    return {\"items\": items, \"errors\": f\"{items}\"}\n",
            2,
            "    items = n + 1",
        ),
        (
            "the return does not name the local",
            "def build(n):\n    items = n + 2\n    return {\"items\": 0, \"errors\": 0}\n",
            2,
            "    items = n + 1",
        ),
    ] {
        assert_eq!(pair(source, line, old), None, "{why}");
    }
}

#[test]
fn no_rewrite_when_the_return_is_not_a_one_line_literal_keyed_display() {
    for (why, ret) in [
        ("a bare name", "return items"),
        ("a tuple", "return items, 0"),
        ("a spread", "return {\"items\": items, **extra}"),
        ("a computed key", "return {key: items, \"errors\": 0}"),
        (
            "a comprehension",
            "return {\"items\": items for _ in range(1)}",
        ),
        ("a display left open", "return {\"items\": items,"),
        (
            "a call around the display",
            "return dict({\"items\": items})",
        ),
    ] {
        let source = format!("def build(n, key, extra):\n    items = n + 2\n    {ret}\n");
        assert_eq!(pair(&source, 2, "    items = n + 1"), None, "{why}");
    }
}

#[test]
fn no_rewrite_for_a_target_that_is_not_a_plain_name() {
    for (new, old) in [
        ("    self.items = n + 2", "    self.items = n + 1"),
        ("    items[0] = n + 2", "    items[0] = n + 1"),
        ("    items, rest = n, 2", "    items, rest = n, 1"),
        ("    items: int = n + 2", "    items: int = n + 1"),
        ("    items = rest = n + 2", "    items = rest = n + 1"),
        ("    items == n + 2", "    items == n + 1"),
    ] {
        let source =
            format!("def build(n):\n{new}\n    return {{\"items\": items, \"errors\": 0}}\n");
        assert_eq!(pair(&source, 2, old), None, "{new}");
    }
}

#[test]
fn a_line_outside_the_owner_is_not_rewritten() {
    let source = format!("items = 2\n{BUILD}");
    assert_eq!(
        pair_in_body(&source, (2, 5), 1, "items = 2", Some("items = 1")),
        None,
    );
}
