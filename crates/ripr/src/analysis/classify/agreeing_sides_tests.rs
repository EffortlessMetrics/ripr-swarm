use super::sides_agree_at_the_limit;

fn agrees(body: &str, comparison: &str) -> bool {
    sides_agree_at_the_limit(body, comparison)
}

#[test]
fn every_spelling_of_a_clamp_agrees_at_its_limit() {
    for body in [
        "fn f(min: usize) -> usize {\n    if min > 20 {\n        return 20;\n    }\n    min\n}",
        "fn f(min: usize) -> usize { if min > 20 { return 20; } return min; }",
        "fn f(min: usize) -> usize { if min > 20 { 20 } else { min } }",
        "fn f(min: usize) -> usize { let kept = if min > 20 { 20 } else { min }; kept * 2 }",
        "fn f(mut min: usize) -> usize { if min > 20 { min = 20; } min * 3 }",
        "fn f(min: usize) -> Option<usize> { if min > 20 { return Some(20); } Some(min) }",
        "fn f(min: usize) -> usize { if (min > 20) { return 20 * 2; } min * 2 }",
    ] {
        assert!(agrees(body, "min > 20"), "{body}");
        assert!(agrees(body, "if min > 20 {"), "{body}");
    }
    let field = "fn f(&self, n: u8) -> u8 { if n >= self.max { return self.max; } n }";
    assert!(agrees(field, "n >= self.max"));
    let floor = "fn f(n: i32) -> i32 { if n < -1 { return -1; } n }";
    assert!(agrees(floor, "n < -1"));
}

/// Controls: a test at the limit does check each of these comparisons.
#[test]
fn a_comparison_whose_sides_differ_at_the_limit_keeps_its_reading() {
    for body in [
        "fn f(min: usize) -> usize { if min > 20 { return 7; } min }",
        "fn f(min: usize) -> usize { if min > 20 { return 20; } min + 1 }",
        // Something runs on one side only.
        "fn f(min: usize) -> usize { if min > 20 { log(); return 20; } min }",
        // The next statement is not what the function returns.
        "fn f(mut min: usize) -> usize { if min > 20 { return 20; } min += 1; min }",
        // A call may answer differently each time.
        "fn f(min: usize) -> usize { if min > 20 { return next(20); } next(min) }",
        "fn f(min: usize) -> usize { if min > 20 { 20 } else if min > 3 { 9 } else { min } }",
        // One side leaves the function, the other stays in it.
        "fn f(min: usize) -> usize { let a = if min > 20 { return 20 } else { min }; a }",
        "fn f(min: usize) -> usize { for _ in 0..2 { if min > 20 { return 20; } min } 0 }",
        "fn f(mut min: usize) -> usize { if min > 20 { min = 19; } min }",
        // Another field of the operand is another value.
        "fn f(min: P) -> usize { if min > 20 { return 20; } min.0 }",
        "fn f(min: usize) -> bool { min > 20 }",
        // A second branch on the same comparison does differ.
        "fn f(min: usize) -> usize { if min > 20 { log(); } if min > 20 { return 20; } min }",
    ] {
        assert!(!agrees(body, "min > 20"), "{body}");
    }
    let compound = "fn f(min: usize, on: bool) -> usize { if min > 20 && on { return 20; } min }";
    assert!(!agrees(compound, "min > 20"));
    let equality = "fn f(min: usize) -> usize { if min == 20 { return 20; } min }";
    assert!(!agrees(equality, "min == 20"));
}

/// The changed line may be any of the places that spell the comparison, so
/// one more of them ends the reading.
#[test]
fn an_owner_that_spells_the_comparison_elsewhere_keeps_its_reading() {
    for body in [
        "fn f(n: u32) -> (u32, bool) { let over = n >= 20; let mut n = n; if n >= 20 { n = 20; } (n, over) }",
        "fn f(n: u32) -> u32 { note(n >= 20); if n >= 20 { return 20; } n }",
        "fn f(n: u32) -> u32 { trace!(\"{}\", n >= 20); if n >= 20 { return 20; } n }",
        "fn f(n: u32) -> R { let r = R { over: n >= 20 }; let n = if n >= 20 { 20 } else { n }; r.with(n) }",
    ] {
        assert!(!agrees(body, "n >= 20"), "{body}");
    }
    // Controls: every place is the clamp, or the text only looks alike.
    for body in [
        "fn f(a: &A, n: u32) -> u32 { note(a.n >= 20); if n >= 20 { return 20; } n }",
        "fn f(n: u32) -> u32 { note(n >= 200); if n >= 20 { return 20; } n }",
        "fn f(n: u32) -> u32 { /* n >= 20 */ if n >= 20 { return 20; } n }",
    ] {
        assert!(agrees(body, "n >= 20"), "{body}");
    }
}

/// The parse of an owner past the nesting budget would overflow the stack.
#[test]
fn an_owner_past_the_nesting_budget_is_not_read() {
    let deep = 100_000;
    let owner = format!(
        "fn f(n: u32) -> u32 {{ if n > 20 {{ return 20; }} {}n{} }}",
        "(".repeat(deep),
        ")".repeat(deep)
    );
    assert!(!agrees(&owner, "n > 20"));
}
