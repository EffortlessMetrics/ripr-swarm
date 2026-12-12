//! #18375 review: the replacement guard reads every assignment-target form
//! from the parsed body and fails closed on a body that does not parse.
use super::*;

#[test]
fn replacement_guard_reads_every_assignment_target_form() {
    for body in [
        "p._strip = lambda parts: ['x']\n",
        "p._strip: object = lambda parts: ['x']\n",
        "p._strip, unused = (lambda parts: ['x']), 1\n",
        "[p._strip, unused] = (lambda parts: ['x']), 1\n",
        "first, *p._strip = (1, 2)\n",
        "p._strip += 1\n",
        "del p._strip\n",
        "for p._strip in [len]:\n    pass\n",
        "with ctx() as p._strip:\n    pass\n",
        "if ready:\n    p._strip = len\n",
    ] {
        assert!(replaces_owner_name(body, "_strip"), "{body}");
    }
}

#[test]
fn replacement_guard_keeps_reads_and_unrelated_targets() {
    for body in [
        "assert p.parse('x') == ['x']  # reaches _strip\n",
        "value = p._strip\n",
        "p._strip_extra = 1\n",
        "p.other, unused = 1, 2  # _strip\n",
        "assert p._strip == other\n",
    ] {
        assert!(!replaces_owner_name(body, "_strip"), "{body}");
    }
}

#[test]
fn replacement_guard_fails_closed_on_an_unparsable_body() {
    assert!(replaces_owner_name("x = (_strip\n", "_strip"));
    // A body that never names the method stays unreplaced without a parse.
    assert!(!replaces_owner_name("x = (\n", "_strip"));
}
