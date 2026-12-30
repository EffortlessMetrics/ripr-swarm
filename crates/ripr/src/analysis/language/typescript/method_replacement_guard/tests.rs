#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{bracket_assigns_member_named, replacement_call_names_member};

#[test]
fn a_bracket_write_names_the_member_by_its_literal_key() {
    for body in [
        "c['apply'] = () => 90;",
        "Cart.prototype[\"apply\"] ||= fake;",
        "c[`apply`]= fake;",
    ] {
        assert!(bracket_assigns_member_named(body, "apply"), "{body}");
    }
    for body in [
        // A read, a comparison, another key, a computed key.
        "const f = c['apply'];",
        "if (c['apply'] === fake) {}",
        "c['total'] = fake;",
        "c[apply] = fake;",
    ] {
        assert!(!bracket_assigns_member_named(body, "apply"), "{body}");
    }
}

#[test]
fn a_replacement_call_must_name_the_member_as_its_second_argument() {
    for body in [
        "vi.spyOn(Cart.prototype, 'apply').mockReturnValue(1);",
        "sinon.stub(c, \"apply\").returns(1);",
        "sandbox.replace(c, 'apply', fake);",
        "mock.method(c, 'apply', () => 1);",
        "t.mock.method (c, `apply`);",
        "jest.replaceProperty(c, 'apply', fake);",
    ] {
        assert!(
            replacement_call_names_member(body, "apply", false),
            "{body}"
        );
    }
    for body in [
        // Another member, the name as the object, a non-literal member.
        "vi.spyOn(c, 'total');",
        "vi.spyOn(apply, 'call');",
        "sinon.stub(c, name);",
        // Not one of the calls.
        "restub(c, 'apply');",
        "text.replace('apply', 'x');",
        "c.apply(1, 2);",
    ] {
        assert!(
            !replacement_call_names_member(body, "apply", false),
            "{body}"
        );
    }
}
