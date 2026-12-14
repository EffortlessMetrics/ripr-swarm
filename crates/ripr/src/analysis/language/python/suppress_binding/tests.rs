use super::{SuppressBindings, SuppressSpelling};

fn resolve(source: &str, spelling: &str) -> SuppressSpelling {
    SuppressBindings::scan(source).resolve(spelling)
}

#[test]
fn only_a_contextlib_suppress_binding_resolves() {
    use SuppressSpelling::{NotSuppress, Suppress, Unresolved};
    for (source, spelling, expected) in [
        ("from contextlib import suppress\n", "suppress", Suppress),
        (
            "from contextlib import suppress as quiet\n",
            "quiet",
            Suppress,
        ),
        (
            "from contextlib import (\n    nullcontext,\n    suppress as quiet,\n)\n",
            "quiet",
            Suppress,
        ),
        ("from contextlib import *\n", "suppress", Suppress),
        ("import contextlib\n", "contextlib.suppress", Suppress),
        ("import contextlib as cl\n", "cl.suppress", Suppress),
        (
            "from contextlib import nullcontext as suppress\n",
            "suppress",
            Unresolved,
        ),
        ("from mylib import suppress\n", "suppress", Unresolved),
        ("", "suppress", Unresolved),
        ("", "contextlib.suppress", Unresolved),
        (
            "import mylib as contextlib\n",
            "contextlib.suppress",
            Unresolved,
        ),
        (
            "from contextlib import suppress\ndef suppress(*a):\n    pass\n",
            "suppress",
            Unresolved,
        ),
        (
            "from contextlib import suppress as quiet\nquiet = make()\n",
            "quiet",
            Unresolved,
        ),
        (
            "from contextlib import suppress\nwith x as suppress:\n    pass\n",
            "suppress",
            Unresolved,
        ),
        ("from contextlib import suppress\n", "quiet", NotSuppress),
        ("import contextlib\n", "contextlib.nullcontext", NotSuppress),
    ] {
        assert_eq!(
            resolve(source, spelling),
            expected,
            "{spelling} in {source:?}"
        );
    }
}

#[test]
fn a_comparison_is_not_a_binding() {
    let source = "from contextlib import suppress\nif suppress == other:\n    pass\n";
    assert_eq!(resolve(source, "suppress"), SuppressSpelling::Suppress);
}

#[test]
fn review_forms_resolve_fail_closed() {
    use SuppressSpelling::{NotSuppress, Suppress, Unresolved};
    for (source, spelling, expected) in [
        // A comment inside a parenthesized import does not hide later names.
        (
            "from contextlib import (  # noqa: F401\n    nullcontext,  # why\n    suppress,\n)\n",
            "suppress",
            Suppress,
        ),
        (
            "from contextlib import (suppress)  # c\n",
            "suppress",
            Suppress,
        ),
        // An alias by assignment is a swallow no import shows.
        (
            "import contextlib\nignore = contextlib.suppress\n",
            "ignore",
            Unresolved,
        ),
        (
            "from contextlib import suppress\nquiet = suppress\n",
            "quiet",
            Unresolved,
        ),
        // Rebinding forms the first scan missed.
        (
            "from contextlib import suppress\na, suppress = f()\n",
            "suppress",
            Unresolved,
        ),
        (
            "from contextlib import suppress\ndel suppress\n",
            "suppress",
            Unresolved,
        ),
        (
            "from contextlib import suppress\nfor a, suppress in rows:\n    pass\n",
            "suppress",
            Unresolved,
        ),
        (
            "from contextlib import suppress\nsuppress += 1\n",
            "suppress",
            Unresolved,
        ),
        // Comparisons and keyword arguments inside a call bind nothing.
        (
            "from contextlib import suppress\nok = f(suppress=True)\n",
            "suppress",
            Suppress,
        ),
        (
            "from contextlib import suppress\nif suppress != other:\n    pass\n",
            "suppress",
            Suppress,
        ),
        ("import contextlib\nx = 1\n", "x", NotSuppress),
    ] {
        assert_eq!(
            resolve(source, spelling),
            expected,
            "{spelling} in {source:?}"
        );
    }
}

#[test]
fn non_ascii_text_before_a_walrus_does_not_panic() {
    for source in [
        "# the “walrus” := form\nfrom contextlib import suppress\n",
        "x = \"→y := 1\"\n",
        "é:=1\n",
    ] {
        let _ = resolve(source, "suppress");
    }
    // The walrus target is recorded as a binding of its own name.
    assert_eq!(
        resolve(
            "from contextlib import suppress\n(suppress := 1)\n",
            "suppress"
        ),
        SuppressSpelling::Unresolved
    );
}

#[test]
fn second_review_aliases_and_rebinds_resolve_unresolved() {
    use SuppressSpelling::Unresolved;
    for (source, spelling) in [
        // Aliases a literal `suppress` search misses.
        ("from contextlib import suppress as s\nq = s\n", "q"),
        ("from contextlib import suppress\na = b = suppress\n", "b"),
        (
            "import contextlib\nignore = (\n    contextlib.suppress\n)\n",
            "ignore",
        ),
        // Rebinds of a real import.
        (
            "from contextlib import suppress\nif x: suppress = 1\n",
            "suppress",
        ),
        (
            "from contextlib import suppress\nx = 1; suppress = 2\n",
            "suppress",
        ),
        (
            "from contextlib import suppress\nwith a as (x, suppress):\n    pass\n",
            "suppress",
        ),
        (
            "from contextlib import suppress\nys = [1 for suppress in y]\n",
            "suppress",
        ),
        (
            "from contextlib import suppress\nsuppress >>= 1\n",
            "suppress",
        ),
        (
            "from contextlib import suppress\nf = lambda suppress: 1\n",
            "suppress",
        ),
    ] {
        assert_eq!(
            resolve(source, spelling),
            Unresolved,
            "{spelling} in {source:?}"
        );
    }
    // A `#` inside a string is not a comment.
    assert_eq!(
        resolve("x = \"#\"; from contextlib import suppress\n", "suppress"),
        SuppressSpelling::Suppress
    );
}
