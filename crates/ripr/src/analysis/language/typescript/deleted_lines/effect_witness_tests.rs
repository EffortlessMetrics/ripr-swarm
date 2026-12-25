use super::effect_witness::reads_the_effect;

fn reads(body: &str, observed: &str) -> bool {
    reads_the_effect("scan", body, observed)
}

#[test]
fn the_result_of_the_owner_is_not_the_effect() {
    assert!(!reads("expect(scan(10, [])).toBe(11);", "scan(10, [])"));
    assert!(!reads("expect(scan(10).size).toBe(11);", "scan(10).size"));
    // A test helper that calls the owner returns its result.
    assert!(!reads("expect(both(10)).toEqual([1, 2]);", "both(10)"));
    let local = "const info = scan(10);\nexpect(info.parts).toEqual([]);";
    assert!(!reads(local, "info.parts"));
    let taken_apart = "const { base, glob } = scan(10);\nexpect(glob).toBe(1);";
    assert!(!reads(taken_apart, "glob"));
    assert!(!reads("expect([info.a]).toEqual([1]);", "[info.a]"));
}

#[test]
fn a_value_passed_in_or_kept_outside_the_test_is_the_effect() {
    let passed = "const seen: string[] = [];\nscan(99, seen);\nexpect(seen).toEqual([1]);";
    assert!(reads(passed, "seen"));
    let nested =
        "const log = { rows: [] };\nscan(max(1, 2), { log });\nexpect(log.rows).toEqual([1]);";
    assert!(reads(nested, "log.rows"));
    assert!(reads(
        "scan(99);\nexpect(store.count).toBe(1);",
        "store.count"
    ));
}
