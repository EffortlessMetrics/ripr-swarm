use super::annotation_only_header_lines;
use std::path::Path;

fn lines(old: &str, new: &str) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let (new, old) = annotation_only_header_lines(Path::new("w.py"), Some(new), Some(old));
    let pairs = |ranges: Vec<std::ops::RangeInclusive<usize>>| {
        ranges
            .iter()
            .map(|range| (*range.start(), *range.end()))
            .collect()
    };
    (pairs(new), pairs(old))
}

const OLD: &str = "class Writer:\n    def _write(\n        self, chunk: \"bytes | bytearray\"\n    ) -> None:\n        self.size = len(chunk)\n";

#[test]
fn a_joined_header_with_a_new_annotation_is_quiet_on_both_sides() {
    // aiohttp #14896.
    let new = "class Writer:\n    def _write(self, chunk: Byteish) -> None:\n        self.size = len(chunk)\n";
    assert_eq!(lines(OLD, new), (vec![(2, 2)], vec![(2, 4)]));
    // The other way round, and with an inert decorator above the header.
    assert_eq!(lines(new, OLD), (vec![(2, 4)], vec![(2, 2)]));
    let decorated =
        |text: &str| text.replace("    def _write", "    @abstractmethod\n    def _write");
    assert_eq!(
        lines(&decorated(OLD), &decorated(new)),
        (vec![(3, 3)], vec![(3, 5)])
    );
}

#[test]
fn a_header_edit_that_can_act_at_run_time_is_not_quiet() {
    let header =
        |header: &str| format!("class Writer:\n    {header}\n        self.size = len(chunk)\n");
    for (name, new) in [
        (
            "a default",
            header("def _write(self, chunk: B = b\"\") -> None:"),
        ),
        (
            "a new parameter",
            header("def _write(self, chunk: B, n: int) -> None:"),
        ),
        (
            "a renamed parameter",
            header("def _write(self, data: B) -> None:"),
        ),
        ("a marker", header("def _write(self, *, chunk: B) -> None:")),
        ("async", header("async def _write(self, chunk: B) -> None:")),
        (
            "a renamed function",
            header("def _send(self, chunk: B) -> None:"),
        ),
    ] {
        assert_eq!(lines(OLD, &new), (vec![], vec![]), "{name}");
    }
}

#[test]
fn a_decorator_that_may_read_annotations_keeps_the_header() {
    for decorator in ["@app.get('/')", "@validate_call", "@register"] {
        let source = |annotation: &str| {
            format!("{decorator}\ndef read(\n    item: {annotation}\n):\n    return item\n")
        };
        assert_eq!(
            lines(&source("int"), &source("str")),
            (vec![], vec![]),
            "{decorator}"
        );
    }
}

#[test]
fn a_name_defined_twice_and_a_body_on_the_header_line_are_left_out() {
    let twice = |annotation: &str| {
        format!(
            "if FAST:\n    def f(\n        a: {annotation}\n    ):\n        return a\nelse:\n    def f(a):\n        return a + 1\n"
        )
    };
    assert_eq!(lines(&twice("int"), &twice("str")), (vec![], vec![]));
    let inline = |annotation: &str| format!("def f(\n    a: {annotation},\n    b): return a + b\n");
    assert_eq!(
        lines(&inline("int"), &inline("str")),
        (vec![(1, 2)], vec![(1, 2)])
    );
    let one_line = |annotation: &str| format!("def f(a: {annotation}): return a\n");
    assert_eq!(lines(&one_line("int"), &one_line("str")), (vec![], vec![]));
}

#[test]
fn a_decorated_first_body_statement_is_not_part_of_the_header() {
    let source = |annotation: &str, decorator: &str| {
        format!(
            "def f(\n    a: {annotation}\n):\n    @{decorator}\n    def inner():\n        return a\n    return inner\n"
        )
    };
    assert_eq!(
        lines(&source("int", "cache"), &source("str", "lru_cache")),
        (vec![(1, 3)], vec![(1, 3)])
    );
}

#[test]
fn a_comment_below_the_header_is_not_a_header_edit() {
    let old = "def f(x):\n    x = min(x, CAP)\n    return max(x, 0)\n";
    let new = "def f(x):\n    # one clamp\n    return max(min(x, CAP), 0)\n";
    assert_eq!(lines(old, new), (vec![], vec![]));
}

#[test]
fn overload_stubs_do_not_hide_the_implementation_header() {
    let source = |annotation: &str| {
        format!(
            "from typing import overload\n@overload\ndef f(a: int) -> int: ...\n@overload\ndef f(a: str) -> str: ...\ndef f(\n    a: {annotation}\n):\n    return a\n"
        )
    };
    assert_eq!(
        lines(&source("object"), &source("int | str")),
        (vec![(6, 8)], vec![(6, 8)])
    );
}
