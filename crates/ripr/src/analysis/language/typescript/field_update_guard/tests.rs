#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn change() -> FieldUpdateChange {
    FieldUpdateChange {
        field: "hits".to_string(),
        class_name: "Stats".to_string(),
    }
}

fn through_loops(body: &str) -> Option<String> {
    let read = body.rfind("stats.hits").unwrap_or(0);
    ts_field_update_precedes_read_through_loops(&change(), "recordHit", body, read)
}

fn precedes(body: &str) -> Option<String> {
    let read = body.rfind("stats.hits").unwrap_or(0);
    ts_field_update_precedes_read(&change(), "recordHit", body, read)
}

fn method(source: &str) -> TypeScriptOwner {
    TypeScriptOwner {
        name: "recordHit".to_string(),
        file: std::path::PathBuf::from("src/stats.ts"),
        start_line: 1,
        end_line: 1,
        owner_kind: OwnerKind::Method,
        class_name: Some("Stats".to_string()),
        decorated: false,
        exported_as_default: false,
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        module_entries: Vec::new(),
        params: Vec::new(),
        arity: Some(0),
        source_text: Some(source.to_string()),
    }
}

fn changed(source: &str, new: &str, old: &str) -> Option<FieldUpdateChange> {
    ts_field_update_change(&method(source), new, Some(old))
}

#[test]
fn accessor_for_the_field_in_the_same_class_is_detected() {
    let change = change();
    let owner = method("");
    let accessor = |name: &str, kind: TypeScriptMethodKind, class: &str| TypeScriptOwner {
        name: name.to_string(),
        class_name: Some(class.to_string()),
        method_kind: kind,
        ..method("")
    };
    let has = |owners: &[TypeScriptOwner]| ts_field_has_accessor(&change, &owner, owners);
    assert!(has(&[accessor(
        "hits",
        TypeScriptMethodKind::Getter,
        "Stats"
    )]));
    assert!(has(&[accessor(
        "hits",
        TypeScriptMethodKind::Setter,
        "Stats"
    )]));
    assert!(!has(&[accessor(
        "hits",
        TypeScriptMethodKind::Ordinary,
        "Stats"
    )]));
    assert!(!has(&[accessor(
        "misses",
        TypeScriptMethodKind::Getter,
        "Stats"
    )]));
    assert!(!has(&[accessor(
        "hits",
        TypeScriptMethodKind::Getter,
        "Other"
    )]));
    assert!(!has(&[]));
}

#[test]
fn change_requires_one_straight_line_write_of_the_same_field() {
    let new = "this.hits += 1;";
    let old = "this.hits = this.hits + 1;";
    let plain = "recordHit() {\n  this.hits += 1;\n}";
    assert_eq!(
        changed(plain, new, old).map(|c| c.field).as_deref(),
        Some("hits")
    );
    let branch = "recordHit() {\n  if (this.on) {\n    this.hits += 1;\n  }\n}";
    assert_eq!(changed(branch, new, old), None);
    let twice = "recordHit() {\n  this.hits += 1;\n  this.hits += 1;\n}";
    assert_eq!(changed(twice, new, old), None);
    let early_return = "recordHit() {\n  if (this.on) return;\n  this.hits += 1;\n}";
    assert_eq!(changed(early_return, new, old), None);
    let early_throw = "recordHit() {\n  if (this.on) throw new Error('x');\n  this.hits += 1;\n}";
    assert_eq!(changed(early_throw, new, old), None);
    let callback = "recordHit() {\n  this.hits += 1;\n  items.forEach((i) => i);\n}";
    assert_eq!(changed(callback, new, old), None);
    let computed = "recordHit() {\n  this.hits += 1;\n  this['hits'] = 0;\n}";
    assert_eq!(changed(computed, new, old), None);
    let escaped = "recordHit() {\n  this.hits += 1;\n  Object.assign(this, { hits: 0 });\n}";
    assert_eq!(changed(escaped, new, old), None);
    assert_eq!(changed(plain, new, "this.misses = this.misses + 1;"), None);
    assert_eq!(changed(plain, "this.hits = other;", old), None);
}

#[test]
fn updated_field_reads_compound_and_respelled_forms() {
    assert_eq!(updated_field("this.hits += 1;").as_deref(), Some("hits"));
    assert_eq!(
        updated_field("this.hits = this.hits + 1;").as_deref(),
        Some("hits")
    );
    assert_eq!(updated_field("this.hits = this.hitsX + 1;"), None);
    assert_eq!(updated_field("this.hits = other.hits + 1;"), None);
    assert_eq!(updated_field("this.hits == 1;"), None);
    assert_eq!(updated_field("hits += 1;"), None);
}

#[test]
fn read_after_an_unconditional_call_on_a_fresh_instance_is_witnessed() {
    let body = "{ const stats = new Stats(); stats.recordHit(); expect(stats.hits).toBe(1); }";
    assert_eq!(precedes(body).as_deref(), Some("stats"));
    let looped = "{ const stats = new Stats(); for (let i = 0; i < 3; i++) { stats.recordHit(); expect(stats.hits).toBe(i + 1); } }";
    assert_eq!(precedes(looped).as_deref(), Some("stats"));
    let nested = "{ const stats = new Stats(); for (let i = 0; i < 3; i++) { stats.recordHit(); } expect(stats.hits).toBe(3); }";
    assert_eq!(precedes(nested), None);
    assert_eq!(through_loops(nested).as_deref(), Some("stats"));
    let skipped = "{ const stats = new Stats(); for (let i = 0; i < 0; i++) { stats.recordHit(); } expect(stats.hits).toBe(1); }";
    assert_eq!(precedes(skipped), None);
    let braceless =
        "{ const stats = new Stats(); if (ready) stats.recordHit(); expect(stats.hits).toBe(1); }";
    assert_eq!(precedes(braceless), None);
    let computed = "{ const stats = new Stats(); stats.recordHit(); stats[\"hits\"] = 9; expect(stats.hits).toBe(9); }";
    assert_eq!(precedes(computed), None);
    let aliased = "{ const stats = new Stats(); stats.recordHit(); const alias = stats; alias.hits = 9; expect(stats.hits).toBe(9); }";
    assert_eq!(precedes(aliased), None);
    let escaped = "{ const stats = new Stats(); stats.recordHit(); Object.assign(stats, { hits: 9 }); expect(stats.hits).toBe(9); }";
    assert_eq!(precedes(escaped), None);
    let direct = "{ const stats = new Stats(); stats.recordHit(); stats.hits = 9; expect(stats.hits).toBe(9); }";
    assert_eq!(precedes(direct), None);
    let reassigned = "{ let stats = new Stats(); stats.recordHit(); stats = new Stats(); expect(stats.hits).toBe(1); }";
    assert_eq!(precedes(reassigned), None);
}

const TABLE: &str = "{ const rows: Array<[number, number]> = [[0, 0], [1, 1], [3, 3]];\n  for (const [calls, want] of rows) {\n    const stats = new Stats();\n    for (let i = 0; i < calls; i++) {\n      stats.recordHit();\n    }\n    assert.equal(stats.hits, want);\n  }\n}";

fn table(body: &str, expected: &str) -> bool {
    let read = body.rfind("stats.hits").unwrap_or(0);
    ts_table_expected_witnessed("recordHit", "stats", body, expected, read)
}

#[test]
fn table_expected_side_needs_a_row_that_calls_and_expects_nonzero() {
    assert!(table(TABLE, "want"));
    assert!(!table(TABLE, "other"));
    let zero_rows = TABLE.replace("[[0, 0], [1, 1], [3, 3]]", "[[0, 0], [2, 0]]");
    assert!(!table(&zero_rows, "want"));
    let no_calls = TABLE.replace("[[0, 0], [1, 1], [3, 3]]", "[[0, 1], [0, 2]]");
    assert!(!table(&no_calls, "want"));
    let mixed = TABLE.replace("[[0, 0], [1, 1], [3, 3]]", "[[0, 5], [2, 0]]");
    assert!(!table(&mixed, "want"));
    let ragged = TABLE.replace("[3, 3]", "[3]");
    assert!(!table(&ragged, "want"));
    let rebound = TABLE.replace("stats.hits, want", "stats.hits, want = 4");
    assert!(!table(&rebound, "want"));
    let branch = TABLE.replace("for (let i = 0; i < calls; i++)", "if (calls)");
    assert!(!table(&branch, "want"));
    let computed = TABLE.replace("i < calls", "i < size(calls)");
    assert!(!table(&computed, "want"));
}

#[test]
fn expected_identifier_reads_both_matcher_spellings() {
    assert_eq!(ts_expected_identifier(", want);"), Some("want"));
    assert_eq!(ts_expected_identifier(").toBe(want);"), Some("want"));
    assert_eq!(ts_expected_identifier(").toBe(2);"), None);
    assert_eq!(ts_expected_identifier(", rows[i]);"), None);
    assert_eq!(ts_expected_identifier(").toBe(f(want));"), None);
}

#[test]
fn other_writers_and_neutral_arguments_are_not_witnessed() {
    let reset = "{ const stats = new Stats(); stats.reset(); stats.recordHit(); expect(stats.hits).toBe(7); }";
    assert_eq!(precedes(reset), None);
    let assigned = "{ const stats = new Stats(); stats.hits = 7; stats.recordHit(); expect(stats.hits).toBe(7); }";
    assert_eq!(precedes(assigned), None);
    let neutral = "{ const stats = new Stats(); stats.recordHit(0); expect(stats.hits).toBe(0); }";
    assert_eq!(precedes(neutral), None);
    let empty =
        "{ const stats = new Stats(); stats.recordHit(\"\"); expect(stats.hits).toBe(\"\"); }";
    assert_eq!(precedes(empty), None);
    let real = "{ const stats = new Stats(); stats.recordHit(2); expect(stats.hits).toBe(2); }";
    assert_eq!(precedes(real).as_deref(), Some("stats"));
}

#[test]
fn read_without_a_guaranteed_prior_call_is_not_witnessed() {
    let before = "{ const stats = new Stats(); expect(stats.hits).toBe(0); stats.recordHit(); }";
    assert_eq!(precedes(before), None);
    let branch = "{ const stats = new Stats(); if (ready) { stats.recordHit(); } expect(stats.hits).toBe(1); }";
    assert_eq!(precedes(branch), None);
    let other_class =
        "{ const stats = makeStats(); stats.recordHit(); expect(stats.hits).toBe(1); }";
    assert_eq!(precedes(other_class), None);
    let rebound = "{ let stats = new Stats(); stats.recordHit(); let stats = new Stats(); expect(stats.hits).toBe(1); }";
    assert_eq!(precedes(rebound), None);
    let other_field =
        "{ const stats = new Stats(); stats.recordHit(); expect(stats.hitsTotal).toBe(1); }";
    assert_eq!(precedes(other_field), None);
}
