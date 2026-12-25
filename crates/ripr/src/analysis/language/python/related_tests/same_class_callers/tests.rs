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

// #18946 review: a patch helper imported under another name leaves no writer
// spelling in the body, a mocked intermediate or entry method is named as a
// quoted target, and the entry caller is withheld only by a parsed
// replacement or such a quoted patch target.
#[test]
fn quoted_patch_target_reads_plain_and_dotted_names() {
    assert!(names_quoted_target("patch.object(Gauge, 'show')", "show"));
    assert!(names_quoted_target("patch(\"pkg.Gauge.show\")", "show"));
    assert!(!names_quoted_target("Gauge().show(9)", "show"));
    assert!(!names_quoted_target("patch(\"pkg.Gauge.shown\")", "show"));
}

#[test]
fn parsed_replacement_ignores_a_patch_word_and_reads_assignments() {
    assert!(!parsed_replaces_name(
        "with patch('os.getcwd'):\n    g.show(9)\n",
        "show"
    ));
    assert!(parsed_replaces_name("g.show = lambda v: 6\n", "show"));
    assert!(parsed_replaces_name("x = (show\n", "show"));
}

#[test]
fn class_writer_with_an_unread_name_is_seen() {
    // #18946 review: a dynamic or indirect name on a writer aimed at the
    // class may replace any route method.
    for body in [
        "patch.object(Gauge, name)",
        "mocker.patch.object( Gauge , NAME)",
        "monkeypatch.setattr(Gauge, \"_\" + \"clamp\", stub)",
        "setattr(Gauge, attr, None)",
        "vars(Gauge)[key] = 1",
        "Gauge.__dict__",
        "mocker.patch(\"src.gauge.Gauge.\" + n)",
        "patch('Gauge.' + n)",
        "patch.object(pkg.Gauge, name)",
        "setattr(mod.Gauge, n, v)",
        "vars(mod.Gauge)[k] = 1",
    ] {
        assert!(writes_into_class(body, "Gauge"), "{body}");
    }
    for body in [
        "patch(\"os.getcwd\")",
        "Gauge().show()",
        "patch.object(Other, name)",
        "GaugeFactory.__dict__",
    ] {
        assert!(!writes_into_class(body, "Gauge"), "{body}");
    }
    assert!(!writes_into_class("patch.object(Gauge, n)", ""));
}
