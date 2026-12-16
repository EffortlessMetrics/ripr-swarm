#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::instance_assign_writes;

#[test]
fn an_object_literal_source_names_the_members_it_writes() {
    for src in [
        "Object.assign(service, { getHello: () => 'x' });",
        "Object.assign(service, { 'getHello': () => 'x' });",
        "Object.assign(service, { getHello() { return 'x'; } });",
        "Object.assign(service, { other: 1 }, { getHello });",
        "Object?.assign(service, { getHello });",
        "_.assign(service, { getHello });",
        "assign(service, { getHello });",
        "Object.assign(this.service, { getHello });",
    ] {
        let writes = instance_assign_writes(src);
        assert!(writes.named.iter().any(|name| name == "getHello"), "{src}");
        assert!(!writes.dynamic, "{src}");
    }
}

#[test]
fn a_source_that_names_no_member_may_write_any() {
    for src in [
        "Object.assign(service, stubs);",
        "Object.assign(service, { ...stubs });",
        "Object.assign(service, { [name]: () => 'x' });",
        "Object.assign(service, { getHello: () => 'x' } /* don't */, stubs /* it's */);",
        "Object.assign(service, { getHello: () => 'x' }, // stubs below\n stubs);",
        "Object.assign(service, makeStubs());",
        "Object.assign(service, { a: 1 }, stubs);",
        "const put = Object.assign; put(service, stubs);",
        "Object.assign(service, { getHello: () => 'x' }",
    ] {
        assert!(instance_assign_writes(src).dynamic, "{src}");
    }
}

#[test]
fn a_fresh_target_or_another_assign_writes_nothing_held() {
    for src in [
        "const merged = Object.assign({}, defaults, { getHello });",
        "const list = Object.assign([], items);",
        "user.assign(task, role);",
        "helpers.Object.assign(service, stubs);",
        "it('assigns a role', () => {});",
        "const reassigned = assignment;",
    ] {
        let writes = instance_assign_writes(src);
        assert!(!writes.dynamic, "{src}");
        assert!(writes.named.is_empty(), "{src}");
    }
}
