use super::overload_stub_lines;
use std::ops::RangeInclusive;
use std::path::Path;

fn lines(source: &str) -> Vec<RangeInclusive<usize>> {
    overload_stub_lines(Path::new("pkg/api.py"), Some(source))
}

#[test]
fn stubs_before_their_implementation_are_read_whole() {
    let source = "\
from typing import overload

@overload
def read(path: str) -> str: ...
@overload
def read(
    path: bytes, mode: int = 1
) -> bytes:
    \"\"\"Bytes.\"\"\"  # text
def read(path, mode=1):
    return path

class Box:
    @overload
    @classmethod
    async def make(cls, a: int) -> int: pass
    @classmethod
    async def make(cls, a): return a
";
    assert_eq!(lines(source), [3..=4, 5..=9, 14..=16]);
}

#[test]
fn every_import_form_of_overload_counts() {
    for (import, decorator) in [
        ("import typing", "typing.overload"),
        ("import typing as t", "t.overload"),
        (
            "from typing_extensions import overload as ov  # overload",
            "ov",
        ),
        (
            "try:\n    from typing import overload\nexcept ImportError:\n    from typing_extensions import overload",
            "overload",
        ),
    ] {
        let source =
            format!("{import}\n@{decorator}\ndef f(a: int) -> int: ...\ndef f(a): return a\n");
        assert_eq!(lines(&source).len(), 1, "{source}");
    }
}

#[test]
fn a_stub_that_can_run_keeps_its_finding() {
    for (reason, source) in [
        (
            "another `overload`",
            "from numba import overload\n@overload\ndef f(a): ...\ndef f(a): return a\n",
        ),
        (
            "no implementation",
            "from typing import overload\n@overload\ndef f(a): ...\n",
        ),
        (
            "the implementation comes first",
            "from typing import overload\ndef f(a): return a\n@overload\ndef f(a): ...\n",
        ),
        (
            "the body runs",
            "from typing import overload\n@overload\ndef f(a): return 1\ndef f(a): return a\n",
        ),
        (
            "the default is a call",
            "from typing import overload\n@overload\ndef f(a=g()): ...\ndef f(a): return a\n",
        ),
        (
            "another decorator",
            "from typing import overload\n@register\n@overload\ndef f(a): ...\ndef f(a): return a\n",
        ),
        (
            "does not parse",
            "from typing import overload\n@overload\ndef f(a): ...\ndef f(a) return a\n",
        ),
    ] {
        assert_eq!(lines(source), [], "{reason}");
    }
}
