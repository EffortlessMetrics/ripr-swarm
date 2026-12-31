//! Objects that change (#21640).

use super::tests::versions;

const BOX: &str = "export class Box {
  items: number[] = [];
  seen = new Set<number>();
  total = 0;
  last?: number;
  constructor(public max = 5) {}
  add(n: number) {
    this.items.push(n);
    if (this.items.length >= this.max) {
      @@
      return;
    }
    this.total += n;
  }
  addAll(...all: number[]) { for (const n of all) this.add(n); return this; }
  mark(n: number) { this.seen.add(n); }
  take() { return this.items.shift(); }
  drop(n: number) { const at = this.items.indexOf(n); if (at >= 0) this.items.splice(at, 1); }
  async load(n: number) { await other(); this.add(n); }
  async later(n: number) { this.add(n); }
  get size() { return this.items.length; }
  flush() { this.items = []; this.total = 0; }
  count(n: number) { this.counts[n] = (this.counts[n] ?? 0) + 1; this.slots[0]++; }
  empty() { this.items.length = 0; }
  counts: Record<number, number> = {};
  slots = [0];
}
";

/// Whether no assertion sees `this.flush();` in `add`.
fn unseen(test: &str, observed: &[&str]) -> bool {
    let test = format!("import {{ Box }} from \"./m\";\n{test}\n");
    let edit = (BOX, "", "this.flush();");
    versions(Some(("Box", "add")), edit, &test, observed, |_, _| None).is_some()
}

/// The body of one test.
fn it(body: &str) -> String {
    format!("it(\"adds\", async () => {{\n{body}\n}});")
}

#[test]
fn the_calls_before_an_assertion_run_in_order() {
    // The block is not entered.
    for (body, observed) in [
        (
            "const box = new Box();\nbox.add(1);\nexpect(box.items).toEqual([1]);",
            "box.items",
        ),
        (
            "const box = new Box();\nbox.add(1);\nexpect(box.items.length).toBe(1);",
            "box.items.length",
        ),
        (
            "const box = new Box(3);\nbox.add(1);\nbox.add(2);\nexpect(box.size).toBe(2);",
            "box.size",
        ),
        (
            "const box = new Box(3);\nbox.addAll(1, 2);\nexpect(box.total).toBe(3);",
            "box.total",
        ),
        (
            "const box = new Box(2).addAll(1);\nexpect(box.total).toBe(1);",
            "box.total",
        ),
        (
            "const box = new Box(2);\nbox.add(1);\nbox.take();\nbox.add(2);\nexpect(box.items).toEqual([2]);",
            "box.items",
        ),
        (
            "const box = new Box(2);\nbox.add(1);\nbox.drop(1);\nbox.add(2);\nexpect(box.items).toEqual([2]);",
            "box.items",
        ),
        (
            "const box = new Box();\nbox.max = 9;\nbox.add(1);\nexpect(box.items).toEqual([1]);",
            "box.items",
        ),
        (
            "const box = new Box();\nfor (const n of [1, 2]) box.add(n);\nexpect(box.items).toEqual([1, 2]);",
            "box.items",
        ),
        (
            "const box = new Box();\nbox.mark(1);\nbox.add(1);\nexpect(box.seen.has(1)).toBe(true);",
            "box.seen.has(1)",
        ),
        (
            "const box = new Box();\nconst same = box;\nsame.add(1);\nexpect(box.size).toBe(1);",
            "box.size",
        ),
        (
            "const box = new Box();\nbox.count(3);\nbox.add(1);\nbox.count(3);\nexpect(box.counts[3] + box.slots[0]).toBe(4);",
            "box.counts[3] + box.slots[0]",
        ),
        (
            "const box = new Box(2);\nbox.add(1);\nbox.empty();\nbox.add(1);\nexpect(box.size).toBe(1);",
            "box.size",
        ),
        (
            "const box = new Box();\nawait box.later(1);\nexpect(box.size).toBe(1);",
            "box.size",
        ),
    ] {
        assert!(unseen(&it(body), &[observed]), "{body}");
    }
    // It is, and the assertion sees it.
    for (body, observed) in [
        (
            "const box = new Box(1);\nbox.add(1);\nexpect(box.items).toEqual([]);",
            "box.items",
        ),
        (
            "const box = new Box(2);\nbox.add(1);\nbox.add(2);\nexpect(box.size).toBe(0);",
            "box.size",
        ),
        (
            "const box = new Box(2);\nbox.addAll(1, 2);\nexpect(box.items.length).toBe(0);",
            "box.items.length",
        ),
        (
            "const box = new Box();\nbox.max = 1;\nbox.add(1);\nexpect(box.items).toEqual([]);",
            "box.items",
        ),
        (
            "const box = new Box(2);\nconst same = box;\nsame.add(1);\nbox.add(1);\nexpect(box.size).toBe(0);",
            "box.size",
        ),
        (
            "const box = new Box(2);\nfor (const n of [1, 2]) box.add(n);\nexpect(box.items).toEqual([]);",
            "box.items",
        ),
    ] {
        assert!(!unseen(&it(body), &[observed]), "{body}");
    }
}

#[test]
fn an_earlier_assertion_changes_the_object_too() {
    let body = |max: u32| {
        it(&format!(
            "const box = new Box({max});\nbox.add(1);\nexpect(box.take()).toBe(1);\nbox.add(2);\nbox.add(3);\nexpect(box.items).toEqual([2, 3]);"
        ))
    };
    assert!(unseen(&body(3), &["box.take()", "box.items"]));
    assert!(!unseen(&body(2), &["box.take()", "box.items"]));
    let body = |max: u32| {
        it(&format!(
            "const box = new Box({max});\nexpect(() => box.add(1)).not.toThrow();\nexpect(box.items).toEqual([1]);"
        ))
    };
    assert!(unseen(&body(3), &["() => box.add(1)", "box.items"]));
    assert!(!unseen(&body(1), &["() => box.add(1)", "box.items"]));
}

#[test]
fn each_test_gets_the_object_its_setup_makes() {
    let test = |setup: &str, max: u32| {
        let setup = setup.replace("MAX", &max.to_string());
        format!(
            "describe(\"box\", () => {{\n{setup}\nit(\"a\", () => {{ box.add(1); expect(box.items).toEqual([1]); }});\nit(\"b\", () => {{ box.add(2); expect(box.size).toBe(1); }});\n}});"
        )
    };
    for setup in [
        "let box: Box;\nbeforeEach(() => { box = new Box(MAX); });",
        "let box: Box;\nbeforeEach(() => { box = new Box(MAX); });\nafterEach(() => { cleanup(); });",
        "let box = new Box(1);\nbeforeEach(() => { box = new Box(9); box.max = MAX; });",
    ] {
        assert!(
            unseen(&test(setup, 2), &["box.items", "box.size"]),
            "{setup}"
        );
        assert!(
            !unseen(&test(setup, 1), &["box.items", "box.size"]),
            "{setup}"
        );
    }
    // One object for all tests holds what each of them left there.
    for setup in [
        "const box = new Box(MAX);",
        "let box: Box;\nbeforeAll(() => { box = new Box(MAX); });",
        "const make = () => new Box(MAX);\nconst box = make();",
        "let box: Box;\nbeforeEach(() => { box ??= new Box(MAX); });",
        "let box: Box;\nbeforeEach(() => { box = new Box(MAX); prepare(box); });",
        "let box: Box;\nbeforeEach((context) => { box = new Box(MAX); });",
    ] {
        assert!(
            !unseen(&test(setup, 2), &["box.items", "box.size"]),
            "{setup}"
        );
    }
}

#[test]
fn a_table_runs_the_test_once_for_each_row() {
    let test = |rows: &str| {
        format!(
            "it.each({rows})(\"%s\", (max, size) => {{\n  const box = new Box(max);\n  box.add(1);\n  expect(box.size).toBe(size);\n}});"
        )
    };
    assert!(unseen(&test("[[2, 1], [3, 1]]"), &["box.size"]));
    assert!(!unseen(&test("[[2, 1], [1, 0]]"), &["box.size"]));
}

#[test]
fn a_statement_that_is_not_read_ends_the_reading() {
    for body in [
        "const box = new Box();\nfill(box);\nexpect(box.size).toBe(0);",
        "const box = new Box();\nbox.add(1);\nvi.advanceTimersByTime(9);\nexpect(box.size).toBe(1);",
        "const box = new Box();\nvi.spyOn(box, \"flush\");\nbox.add(1);\nexpect(box.size).toBe(1);",
        // The rest of `load` runs after the assertion.
        "const box = new Box();\nbox.load(1);\nexpect(box.size).toBe(0);",
        "const box = new Box();\nif (process.env.CI) box.add(1);\nexpect(box.size).toBe(0);",
        "const box = new Box();\nif (box.size === 0) { expect(box.size).toBe(0); }",
        "const box = new Box();\n[1].forEach(() => { expect(box.size).toBe(0); });",
        "const box = new Box();\nbox.items = shared;\nbox.add(1);\nexpect(box.size).toBe(1);",
    ] {
        assert!(!unseen(&it(body), &["box.size"]), "{body}");
    }
}

#[test]
fn two_names_for_one_array_are_not_followed_through_a_write() {
    for body in [
        "const box = new Box();\nconst items = box.items;\nbox.add(1);\nexpect(items).toEqual([1]);",
        "const box = new Box();\nconst items = [0];\nbox.items = items;\nbox.add(1);\nexpect(items).toEqual([0, 1]);",
    ] {
        assert!(!unseen(&it(body), &["items"]), "{body}");
    }
}

#[test]
fn a_change_of_the_object_that_no_assertion_reads_is_named() {
    let moved = |max: u32| {
        let test = it(&format!(
            "const box = new Box({max});\nbox.add(1);\nexpect(box.total).toBe(1);"
        ));
        let edit = (BOX, "", "this.last = n;");
        let test =
            format!("import {{ Box }} from \"./m\";\n{test}\n").replace("toBe(1)", "toBe(0)");
        versions(Some(("Box", "add")), edit, &test, &["box.total"], |_, _| {
            None
        })
        .map(|unseen| unseen.moved)
    };
    assert_eq!(moved(1), Some(Some(true)));
    assert_eq!(moved(2), Some(Some(false)));
}

#[test]
fn the_oldest_entry_of_a_map_leaves_first() {
    let source = "export class Lru {\n  private map = new Map<string, number>();\n  set(k: string, v: number) {\n    this.map.set(k, v);\n    if (this.map.size > 2) {\n      @@\n    }\n  }\n  evict() { this.map.delete(this.map.keys().next().value); }\n  last() { const at = this.map.keys(); at.next(); return at.next().value; }\n  names() { return [...this.map.keys()]; }\n}\n";
    let read = |old: &str, calls: &str, observed: &str| {
        let test = format!(
            "import {{ Lru }} from \"./m\";\nit(\"a\", () => {{ const c = new Lru(); {calls} expect({observed}).toEqual(0); }});\n"
        );
        let edit = (source, old, "this.evict();");
        versions(Some(("Lru", "set")), edit, &test, &[observed], |_, _| None).is_some()
    };
    let three = "c.set('a', 1); c.set('b', 2); c.set('c', 3);";
    assert!(read("", "c.set('a', 1);", "c.names()"));
    assert!(!read("", three, "c.names()"));
    assert!(!read("this.map.delete('b');", three, "c.names()"));
    // An iterator a name holds has gone on by its earlier calls.
    assert!(!read("", "c.set('a', 1);", "c.last()"));
}

#[test]
fn an_edit_that_changes_nothing_is_not_called_unseen() {
    let source = "export class Box {\n  total = 0;\n  double = (n: number) => n * 2;\n  add(n: number) {\n    this.total += @@;\n  }\n}\n";
    let test = "import { Box } from \"./m\";\nit(\"a\", () => { const box = new Box(); box.add(0); expect(box.total).toBe(0); });\n";
    let read = |old: &str, new: &str| {
        let edit = (source, old, new);
        versions(Some(("Box", "add")), edit, test, &["box.total"], |_, _| {
            None
        })
        .is_some()
    };
    assert!(read("n * 2", "n * 3"));
    assert!(!read("n * 2", "this.double(n)"));
}

#[test]
fn a_class_may_name_its_own_push() {
    const STACK: &str = "export class Stack {
  items: number[] = [];
  constructor(public max = 3) {}
  push(n: number) {
    if (this.items.length >= this.max) {
      @@
      return;
    }
    this.items.push(n);
  }
  drop() { this.items.shift(); }
}
";
    let unseen = |calls: &str| {
        let test = format!(
            "import {{ Stack }} from \"./m\";\n{}\n",
            it(&format!(
                "const s = new Stack();\n{calls}\nexpect(s.items).toEqual([1]);"
            ))
        );
        let edit = (STACK, "", "this.drop();");
        versions(
            Some(("Stack", "push")),
            edit,
            &test,
            &["s.items"],
            |_, _| None,
        )
        .is_some()
    };
    assert!(unseen("s.push(1);"));
    assert!(!unseen("s.push(1);\ns.push(2);\ns.push(3);\ns.push(4);"));
}

#[test]
fn a_check_that_is_not_read_keeps_the_credit() {
    let made = "let box: Box;\nbeforeEach(() => { box = new Box(); });\n";
    let read = |around: &str, before: &str, after: &str| {
        let body = format!("{before}\nbox.add(1);\nexpect(box.size).toBe(1);\n{after}");
        unseen(&format!("{made}{around}\n{}", it(&body)), &["box.size"])
    };
    assert!(read("", "", ""));
    for (around, before, after) in [
        (
            "afterEach(() => { expect(box.items).toEqual([1]); });",
            "",
            "",
        ),
        ("afterEach(() => { verify(box); });", "", ""),
        (
            "const check = () => { expect(box.items).toEqual([1]); };",
            "",
            "check();",
        ),
        (
            "",
            "const check = () => { expect(box.items).toEqual([1]); };",
            "check();",
        ),
        ("", "", "verify(box);"),
        ("import * as u from './u';", "", "u.verify(box);"),
        ("import { u } from './u';", "", "u.verify(box);"),
        ("", "", "if (box.items[0] !== 1) throw new Error('first');"),
        ("", "", "if (box.size) { expect(box.items).toEqual([1]); }"),
    ] {
        assert!(!read(around, before, after), "{around}{before}{after}");
    }
    // Neither sees what the call left behind.
    for around in [
        "afterEach(() => { cleanup(); vi.restoreAllMocks(); });",
        "import * as u from './u';\nafterEach(() => { u.cleanup(); });",
        "it(\"is empty\", () => { expect(new Box().items).toEqual([]); });",
    ] {
        assert!(read(around, "", "box.empty();"), "{around}");
    }
    // The setup runs the member for every test.
    let setup = "let box: Box;\nbeforeEach(() => { box = new Box(); box.add(1); });\n";
    let other = "it(\"b\", () => { expect(box.items).toEqual([1]); });";
    let test = format!("{setup}{}\n{other}", it("expect(box.size).toBe(1);"));
    assert!(!unseen(&test, &["box.size"]));
    assert!(unseen(&test, &["box.size", "box.items"]));
}
