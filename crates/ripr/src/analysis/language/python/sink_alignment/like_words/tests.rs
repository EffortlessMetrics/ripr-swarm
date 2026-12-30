#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::super::super::significant_change_tokens;
use super::{Split, Text, read_alike};

/// The words of `line` that `assertion` reads alike.
fn read(line: &str, assertion: &str) -> Vec<String> {
    let mut words = read_alike(line, &significant_change_tokens(line), assertion);
    words.sort();
    words.dedup();
    words
}

#[test]
fn a_shared_word_of_a_message_is_not_a_read() {
    for (line, assertion) in [
        (
            "\"The 'Content-Location' header must be a URI, but it was an IRI.\"",
            "assert resp.get_wsgi_headers({})[\"Content-Length\"] == \"12\"",
        ),
        (
            "\" 'response.location' to handle that. An invalid header will not be\"",
            "assert resp.response == [\"Hello\".encode()]",
        ),
        (
            "headers[\"Content-Location\"] = uri",
            "assert resp.get_wsgi_headers({})[\"Content-Length\"] == \"12\"",
        ),
        (
            "raise TypeError(\"plugin must not be None\")",
            "pytest.raises(HookCallError, match=\"hook call must provide argument 'missing'\")",
        ),
        (
            "\"\"\"Use :attr:`response` directly as the iterable, rather than",
            "assert response.json == value",
        ),
        (
            "help=help,",
            "assert words(cli) == [\"-t\", \"--test\", \"--help\"]",
        ),
        ("data = memoryview(data)", "assert sent == b\"some data\""),
        (
            "raise Error(f\"no {name} given\")",
            "assert err == \"nothing given\"",
        ),
    ] {
        assert_eq!(read(line, assertion), Vec::<String>::new(), "{line}");
    }
}

#[test]
fn a_word_in_the_same_role_is_a_read() {
    for (line, assertion, word) in [
        (
            "f\"Loader could not find a {path!r} directory\"",
            "pytest.raises(ValueError, match=\"could not find a 'templates' directory\")",
            "find",
        ),
        (
            "kind = NAME",
            "assert scan(text) == Token(kind=NAME)",
            "kind",
        ),
        (
            "kind = NAME",
            "assert scan(text) == [Token(at=1, kind=2)]",
            "kind",
        ),
        ("kind = NAME", "assert scan(text) == dict(kind=2)", "kind"),
        ("if limit > 3:", "assert total(limit) == 4", "limit"),
        (
            "self.status = \"paid\"",
            "assert order.status == \"open\"",
            "status",
        ),
        (
            "self.status = \"paid\"",
            "assert order.state == \"paid\"",
            "paid",
        ),
        (
            "\"help\": self.help,",
            "assert info[\"help\"] == \"files\"",
            "help",
        ),
        (
            "self.count = count + 2",
            "assert str(item) == \"<Item count=2>\"",
            "count",
        ),
        (
            "self.count = count + 2",
            "assert out == '{\"count\": 2}'",
            "count",
        ),
        (
            "setattr(self, \"limit\", 3)",
            "assert item.limit == 3",
            "limit",
        ),
        (
            "raise ValueError(\"limit must be positive\")",
            "pytest.raises(ValueError, match=\"must be positive\")",
            "positive",
        ),
        (
            "raise ValueError(f\"limit {limit} must be positive\")",
            "pytest.raises(ValueError, match=r\"limit \\d+ must be positive\")",
            "positive",
        ),
        (
            "warn(\"old name\")",
            "assert str(seen.message) == \"Warning: old name, see docs\"",
            "name",
        ),
        (
            "raise Error(f\"no {name} given\")",
            "assert err.name == 1",
            "name",
        ),
    ] {
        assert!(
            read(line, assertion).iter().any(|known| known == word),
            "{line}: {:?}",
            read(line, assertion)
        );
    }
}

#[test]
fn text_that_does_not_split_keeps_its_words() {
    let line = "it doesn't handle a response";
    assert_eq!(Split::of(line), None);
    assert!(
        read(line, "assert response.json == value")
            .iter()
            .any(|word| word == "response")
    );
}

#[test]
fn strings_are_split_from_the_code_around_them() {
    let split = |code: &str, whole: bool, texts: &[&str]| {
        Some(Split {
            code: code.to_string(),
            texts: texts
                .iter()
                .map(|said| Text {
                    said: said.to_string(),
                    whole,
                })
                .collect(),
        })
    };
    assert_eq!(
        Split::of("x = rb'a\\'b' + y  # \"no\""),
        split("x =   + y  ", true, &["a\\'b"])
    );
    assert_eq!(
        Split::of("f\"a {b!r:>5} {{c}} d\""),
        split(" b!r:>5  ", false, &["a ", " {c} d"])
    );
    assert_eq!(
        Split::of("('''a\n'b''', 2)"),
        split("( , 2)", true, &["a\n'b"])
    );
    assert_eq!(Split::of("\"\"\"runs on"), split(" ", true, &["runs on"]));
}
