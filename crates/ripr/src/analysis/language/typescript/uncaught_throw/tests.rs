#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

#[test]
fn only_one_plain_function_without_a_catch_passes_its_error_on() {
    let owner = Path::new("src/f.ts");
    for source in [
        "export function f(a: number) { if (a < 0) { throw new Error('bad'); } return a; }",
        "export const f = (a: number) => { if (a < 0) throw new Error('bad'); return a; };",
    ] {
        assert!(owner_catches_nothing(owner, source), "{source}");
    }
    for source in [
        "function f() { try { throw new Error('bad'); } catch (e) { log(e); } }",
        "function f() { try { throw new Error('bad'); } finally { return 1; } }",
        "function f() { return Promise.reject(new Error('bad')).catch(handle); }",
        "function f() { return quiet(() => { throw new Error('bad'); }); }",
        "f(a: number) { throw new Error('bad'); }",
        "function f() {",
    ] {
        assert!(!owner_catches_nothing(owner, source), "{source}");
    }
}

#[test]
fn the_checked_callback_must_only_call_the_owner() {
    let test = Path::new("test/f.test.ts");
    for checked in [
        "() => f(1)",
        "() => { f(-1); }",
        "async () => { await f({ a: 1 }); }",
        "function () { return f(1); }",
        "f(1)",
    ] {
        assert!(only_calls(test, checked, "f"), "{checked}");
    }
    for checked in [
        "() => safe(1)",
        "() => safe(() => f(1))",
        "() => f(safe(1))",
        "() => f(() => 1)",
        "() => { try { f(1); } catch (e) { check(e); } }",
        "() => { safe(1); f(1); }",
        "() => {}",
        "() => api.f(1)",
        "f",
    ] {
        assert!(!only_calls(test, checked, "f"), "{checked}");
    }
}
