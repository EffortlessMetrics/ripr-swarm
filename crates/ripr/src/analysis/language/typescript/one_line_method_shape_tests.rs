#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #22315: one-line method shapes that share the multi-line relational reading.

use super::probe_shape::{classify_probe_shape, one_line_function_first_statement};
use crate::domain::{DeltaKind, ProbeFamily};

fn reads_returned_predicate(line: &str) -> bool {
    matches!(
        classify_probe_shape(line),
        (ProbeFamily::Predicate, DeltaKind::Control)
    )
}

#[test]
fn relational_one_line_methods_read_like_multi_line_equivalents() {
    for (multi, one_line) in [
        (
            "  ok(n: number) {\n    return n <= -1;\n  }",
            "  ok(n: number) { return n <= -1; }",
        ),
        (
            "  ok(n: number, max: number) {\n    return n <= max;\n  }",
            "  ok(n: number, max: number) { return (n <= max); }",
        ),
        (
            "  ok(a: number, b: number) {\n    return a <= b;\n  }",
            "  ok(a: number, b: number) { return a <= b; };",
        ),
        (
            "  ok(a: number, b: number) {\n    return a <= b;\n  }",
            "  ok(a: number, b: number) { return a <= b; } // note",
        ),
        (
            "  ok(a: number): { ok: boolean } {\n    return a <= b;\n  }",
            "  ok(a: number): { ok: boolean } { return a <= b; }",
        ),
        (
            "  ok<T = (x: number) => void>(a: number, b: number) {\n    return a <= b;\n  }",
            "  ok<T = (x: number) => void>(a: number, b: number) { return a <= b; }",
        ),
        (
            "  @audited ok(a: number) {\n    return a <= b;\n  }",
            "  @audited ok(a: number) { return a <= b; }",
        ),
        (
            "  ok(a: number, b: number) {\n    return a <= b;\n  }",
            "  ok(a: number, b: number) { return a<=b; }",
        ),
        (
            "  @audit.log() ok(a: number, b: number) {\n    return a <= b;\n  }",
            "  @audit.log() ok(a: number, b: number) { return a <= b; }",
        ),
        (
            "  ok(a: number): ReturnType<() => boolean> {\n    return a <= b;\n  }",
            "  ok(a: number): ReturnType<() => boolean> { return a <= b; }",
        ),
        (
            "  ok(a: number): (x: number) => boolean {\n    return a <= b;\n  }",
            "  ok(a: number): (x: number) => boolean { return a <= b; }",
        ),
    ] {
        assert!(
            reads_returned_predicate(one_line),
            "one-line should be a predicate boundary: {one_line}"
        );
        let multi_boundary = super::probe_shape::typescript_boundary_discriminator(multi);
        let one_boundary = super::probe_shape::typescript_boundary_discriminator(one_line);
        assert_eq!(
            one_boundary, multi_boundary,
            "multi: {multi}\none: {one_line}"
        );
        assert!(one_boundary.is_some());
    }
}

#[test]
fn non_relational_one_line_methods_keep_their_parsed_shape() {
    for line in [
        "  ok(a: number) { if (a >= 3) { return 3; } return a; }",
        "  ok(a: number) { return a >= 3 ? 1 : 0; }",
        "  add(a: number) { do { this.n++ } while (this.n < a) }",
        "  add(a: number) { a >= 3 && this.log.push(a); }",
        "  ok(a: number) { try { return a + 1 } catch { return 0 } }",
    ] {
        assert_eq!(
            one_line_function_first_statement(line).trim(),
            line.trim(),
            "{line}"
        );
    }
}
