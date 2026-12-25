use super::{calls_itself, changes_a_returned_factor, zero_is_expected};

fn change(body: &str, at: usize, old: &str) -> bool {
    changes_a_returned_factor(body, at, old)
}

#[test]
fn a_literal_factor_of_the_returned_product_is_read() {
    for (new, old) in [
        ("self.n * 3", "self.n * 2"),
        ("3 * self.n", "2 * self.n"),
        ("self.n * self.k * 3", "self.n * self.k * 2"),
        ("return self.n * 3;", "return self.n * 2;"),
        ("self.n * 3", "self.n * 0"),
        ("self.n * 1.5", "self.n * 0.5"),
    ] {
        let body = format!("fn tw(&self) -> u32 {{\n    {new}\n}}");
        assert!(change(&body, 1, old), "{old} to {new}");
    }
    let branch = "fn tw(&self) -> u32 {\n    if self.k > 1 {\n        self.n * 3\n    } else {\n        self.n\n    }\n}";
    assert!(change(branch, 2, "self.n * 2"));
}

#[test]
fn any_other_change_is_left_alone() {
    for (new, old) in [
        ("self.n * 0", "self.n * 2"),
        ("self.n * self.k", "self.n * 2"),
        ("self.n * 3 + 1", "self.n * 2 + 1"),
        ("self.n / 3", "self.n / 2"),
        ("self.k * 3", "self.n * 2"),
        ("let a = self.n * 3; a", "let a = self.n * 2; a"),
    ] {
        let body = format!("fn tw(&self) -> u32 {{\n    {new}\n}}");
        assert!(!change(&body, 1, old), "{old} to {new}");
    }
    for body in [
        "fn tw(&self) -> u32 {\n    self.n * 3;\n    self.k\n}",
        "fn tw(&self) -> u32 {\n    let a = {\n        self.n * 3\n    };\n    a + 1\n}",
        "fn tw(&self) -> u32 {\n    let f = || {\n        return self.n * 3;\n    };\n    f() + 1\n}",
    ] {
        let at = body
            .lines()
            .position(|line| line.contains("* 3"))
            .unwrap_or_default();
        let old = body
            .lines()
            .nth(at)
            .unwrap_or_default()
            .replace("* 3", "* 2");
        assert!(!change(body, at, &old), "{body}");
    }
}

#[test]
fn a_function_that_calls_itself_is_seen() {
    for (body, expected) in [
        ("fn cut(n: u32) -> u32 {\n    3 * cut(n - 2)\n}", true),
        ("fn cut(&self) -> u32 {\n    3 * self.next.cut()\n}", true),
        (
            "fn cut(&self) -> u32 {\n    3 * Self::cut(self.next)\n}",
            true,
        ),
        ("fn cut(n: u32) -> u32 {\n    3 * other(n - 2)\n}", false),
        (
            "fn cut(cut: u32) -> u32 {\n    // cut(1)\n    3 * cut\n}",
            false,
        ),
    ] {
        assert_eq!(calls_itself(body), expected, "{body}");
    }
}

fn expects(lets: &str, assertion: &str) -> bool {
    let body = format!("fn t() {{\n    {lets}\n    {assertion}\n}}");
    zero_is_expected(&body, assertion, "tw").unwrap_or(false)
}

#[test]
fn zero_from_one_owner_call_is_expected() {
    for (lets, assertion) in [
        ("", "assert_eq!(Meter::new(0).tw(), 0);"),
        ("", "assert_eq!(0u32, tw(a), \"message\");"),
        ("", "assert!(m.tw() == 0);"),
        ("let got = m.tw();", "assert_eq!(got, 0);"),
        ("", "assert_eq!(m.tw(), 0.0);"),
    ] {
        assert!(expects(lets, assertion), "{lets} {assertion}");
    }
}

#[test]
fn another_value_or_an_owner_fed_input_is_left_alone() {
    for (lets, assertion) in [
        ("", "assert_eq!(m.tw(), 6);"),
        ("", "assert_eq!(m.tw() + 1, 0);"),
        ("", "assert_ne!(m.tw(), 0);"),
        ("", "assert!(m.tw() > 0);"),
        ("", "assert_eq!(tw(tw(1) - 3), 0);"),
        ("let a = tw(1) - 3;", "assert_eq!(tw(a), 0);"),
        ("a = tw(1) - 3;", "assert_eq!(tw(a), 0);"),
        ("", "assert_eq!(other(0), 0);"),
    ] {
        assert!(!expects(lets, assertion), "{lets} {assertion}");
    }
}
