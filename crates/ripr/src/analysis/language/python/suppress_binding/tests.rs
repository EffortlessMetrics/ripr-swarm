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
