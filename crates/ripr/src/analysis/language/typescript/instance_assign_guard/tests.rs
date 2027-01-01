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

#[test]
fn a_fresh_object_of_another_kind_writes_nothing_held() {
    for src in [
        "import { EventEmitter } from \"node:events\";\nObject.assign(new EventEmitter(), makeStore());",
        "import EventEmitter from 'events';\nObject.assign(new EventEmitter(), makeStore());",
        "Object.assign(new Error('x'), extra); expect(f).toThrow(Error);",
        "if (e instanceof Error) { Object.assign(new Error('x'), extra); }",
        "const seen: Map<string, number> = new Map();\nObject.assign(new Map(), extra);",
        "Object.assign(vi.fn(), extra);",
        "Object.assign(jest.fn(() => 1), extra);",
        "Object.assign(async (id: string) => load(id), extra);",
    ] {
        let writes = instance_assign_writes(src);
        assert!(!writes.dynamic, "{src}");
        assert!(writes.named.is_empty(), "{src}");
    }
}

#[test]
fn a_new_object_that_may_be_the_class_under_test_keeps_the_limit() {
    for src in [
        "Object.assign(new Service(), stubs);",
        "Object.assign(new EventEmitter(), stubs);",
        "import { EventEmitter } from '../src/emitter';\nObject.assign(new EventEmitter(), stubs);",
        "import { EventEmitter } from 'events';\nclass EventEmitter {}\nObject.assign(new EventEmitter(), stubs);",
        "import { Map } from '../src/map';\nObject.assign(new Map(), stubs);",
        "import { Cart as Map } from '../src/cart';\nObject.assign(new Map(), stubs);",
        "const Map = Cart;\nObject.assign(new Map(), stubs);",
        "const { Map, x } = lib;\nObject.assign(new Map(), stubs);",
        "globalThis.Map = Cart;\nObject.assign(new Map(), stubs);",
        "run((Map) => Object.assign(new Map(), stubs));",
        "Object.assign(new Map() && service, stubs);",
        "Object.assign(new Map().get(key), stubs);",
        "Object.assign(vi.fn(() => service)(), stubs);",
        "Object.assign((() => service)(), stubs);",
        "Object.assign((service), stubs);",
    ] {
        assert!(instance_assign_writes(src).dynamic, "{src}");
    }
}
