//! Classes: `expect(new Order(0).fee()).toBe(0)`.

use super::tests::versions;

/// The example of one edit of `C.<member>`, `None` when the edit is not read
/// as unseen. `@@` in `source` stands for `old`, then `new`.
fn unseen(
    (source, old, new): (&str, &str, &str),
    member: &str,
    test: &str,
    observed: &str,
) -> Option<Option<String>> {
    let test = format!("import {{ C }} from \"./m\";\n{test}\n");
    let owner = Some(("C", member));
    let unseen = versions(owner, (source, old, new), &test, &[observed], |_, _| None)?;
    Some(
        unseen
            .example
            .map(|example| format!("{}: {} / {}", example.call, example.before, example.after)),
    )
}

fn inline(observed: &str) -> String {
    format!("it(\"c\", () => {{ expect({observed}).toEqual(0); }});")
}

#[test]
fn a_method_runs_on_the_object_the_test_makes() -> Result<(), String> {
    let method = "  fee() {\n    return @@;\n  }\n}\n";
    let cases = [
        // How the constructor fills the object in.
        (
            "constructor(private readonly n: number) {}",
            "this.n * 2",
            "this.n * 3",
        ),
        (
            "n;\n  constructor(n) { this.n = n; }",
            "this.n * 2",
            "this.n * 3",
        ),
        (
            "#n: number;\n  constructor(n: number) { this.#n = n; }",
            "this.#n * 2",
            "this.#n * 3",
        ),
        (
            "rate = 2;\n  constructor(public n: number) {}",
            "this.n * this.rate",
            "this.n + this.n",
        ),
        (
            "constructor(public n: number) {}\n  get twice() { return this.n * 2; }",
            "this.twice",
            "this.twice * 2",
        ),
        (
            "constructor(public n: number) {}\n  private twice(by: number) { return this.n * by; }",
            "this.twice(2)",
            "this.twice(4)",
        ),
        (
            "constructor(public n: number) {}\n  #twice() { return this.n * 2; }",
            "this.#twice()",
            "-this.#twice() * -2",
        ),
        (
            "constructor(public n: number) {}\n  static by = 1;\n  static twice(n: number) { return n * 2; }",
            "C.twice(this.n)",
            "C.twice(this.n) * 2",
        ),
        (
            "double = () => this.n * 2;\n  constructor(public n: number) {}",
            "this.double()",
            "this.double() * 2",
        ),
    ];
    for (head, old, new) in cases {
        // Equal on both versions for every number: not an unseen edit.
        let differs = !new.contains("+");
        let source = format!("export class C {{\n  {head}\n{method}");
        let edit = (source.as_str(), old, new);
        for test in [
            inline("new C(0).fee()"),
            "it(\"c\", () => {\n  const c = new C(0);\n  expect(c.fee()).toBe(0);\n});".to_string(),
        ] {
            let observed = if test.contains("const c") {
                "c.fee()"
            } else {
                "new C(0).fee()"
            };
            let read = unseen(edit, "fee", &test, observed);
            if read.is_some() != differs {
                return Err(format!(
                    "{head}: {old} to {new} on {observed} reads {read:?}"
                ));
            }
        }
        // This object tells the versions apart.
        let far = unseen(edit, "fee", &inline("new C(3).fee()"), "new C(3).fee()");
        assert_eq!(far, None, "{head}");
    }
    Ok(())
}

#[test]
fn the_example_is_written_as_the_test_would_write_it() {
    let read = |source: &str, member: &str, observed: &str| {
        unseen(
            (source, "n * 2", "n * 3"),
            member,
            &inline(observed),
            observed,
        )
        .flatten()
    };
    assert_eq!(
        read("export class C {\n  constructor(private n: number) {}\n  fee(of: number) {\n    return of + this.@@;\n  }\n}\n", "fee", "new C(0).fee(1)").as_deref(),
        Some("new C(2).fee(1): 5 / 7")
    );
    assert_eq!(
        read("export class C {\n  constructor(private n: number) {}\n  get fee() {\n    return this.@@;\n  }\n}\n", "fee", "new C(0).fee").as_deref(),
        Some("new C(2).fee: 4 / 6")
    );
    assert_eq!(
        read(
            "export class C {\n  static fee(n: number) {\n    return @@;\n  }\n}\n",
            "fee",
            "C.fee(0)"
        )
        .as_deref(),
        Some("C.fee(2): 4 / 6")
    );
}

#[test]
fn a_line_of_the_constructor_shows_in_what_the_object_gives() {
    let source = "export class C {\n  total: number;\n  constructor(n: number) {\n    this.total = @@;\n  }\n  fee() { return this.total; }\n}\n";
    let edit = (source, "n * 2", "n * 3");
    let read = |observed: &str| unseen(edit, "constructor", &inline(observed), observed).is_some();
    assert!(read("new C(0).fee()"));
    assert!(read("new C(0)"));
    assert!(!read("new C(1).fee()"));
    assert!(!read("new C(1)"));
}

/// `let c; beforeEach(() => { c = new C(0); });`
#[test]
fn an_object_a_setup_hook_makes_is_read() {
    let source =
        "export class C {\n  constructor(public n: number) {}\n  fee() {\n    return @@;\n  }\n}\n";
    let read = |setup: &str| {
        let test =
            format!("let c: C;\n{setup}\nit(\"c\", () => {{\n  expect(c.fee()).toBe(0);\n}});");
        unseen(
            (source, "this.n * 2", "this.n * 3"),
            "fee",
            &test,
            "c.fee()",
        )
        .is_some()
    };
    assert!(read("beforeEach(() => { c = new C(0); });"));
    assert!(read("beforeAll(async () => { log(1); c = new C(0); });"));
    for setup in [
        "beforeEach(() => { c = new C(1); });",
        "beforeEach(() => { c = new C(0); c.n = 1; });",
        "beforeEach(() => { c = new C(0); });\nbeforeEach(() => { c = new C(1); });",
        "beforeEach(() => { const n = 1; c = new C(n); });",
        "beforeEach(() => { if (slow) { c = new C(0); } });",
        "afterEach(() => { c = new C(0); });",
    ] {
        assert!(!read(setup), "{setup}");
    }
}

/// No input near an empty list is known, and none is needed.
#[test]
fn a_line_the_tested_calls_skip_needs_no_example() {
    let source = "export class C {\n  constructor(private readonly xs: { n: number }[]) {}\n  fee() {\n    let sum = 0;\n    for (const x of this.xs) {\n      sum += @@;\n    }\n    return sum;\n  }\n}\n";
    let read = |new: &str, observed: &str| {
        unseen((source, "x.n * 2", new), "fee", &inline(observed), observed)
    };
    assert_eq!(read("x.n * 3", "new C([]).fee()"), Some(None));
    assert_eq!(read("x.n * 3", "new C([{ n: 1 }]).fee()"), None);
    // Nothing tells these two apart, and the test does run the line.
    assert_eq!(read("2 * x.n", "new C([{ n: 1 }]).fee()"), None);
}

#[test]
fn an_object_something_may_change_is_not_read() {
    let method = "  fee() {\n    return @@;\n  }\n}\n";
    let edit = |head: &str| format!("export class C {{\n  {head}\n{method}");
    let test = inline("new C(0).fee()");
    // The object may change, but this test does nothing that changes it.
    for head in [
        "constructor(public n: number) {}\n  add(by: number) { this.n += by; }",
        "constructor(public n: number) {}\n  add() { this.n++; }",
        "xs: number[] = [];\n  constructor(public n: number) {}\n  add(x: number) { this.xs.push(x); }",
        "xs: number[] = [];\n  constructor(public n: number) {}\n  add(x: number) { const all = this.xs; all.push(x); }",
        "add = () => { this.n = 4; };\n  constructor(public n: number) {}",
        "constructor(public n: number) {}\n  same() { return this; }",
    ] {
        let source = edit(head);
        let edit = (source.as_str(), "this.n * 2", "this.n * 3");
        assert!(
            unseen(edit, "fee", &test, "new C(0).fee()").is_some(),
            "{head}"
        );
    }
    for head in [
        "constructor(public n: number) {}\n  set size(n: number) { this.n = n; }",
        "constructor(public n: number) { later(() => { this.n = 4; }); }",
        // Other code holds the object.
        "constructor(public n: number) { all.push(this); }",
        "constructor(public n: number) {}\n  @cached() other() { return 1; }",
        "static { register(C); }\n  constructor(public n: number) {}",
    ] {
        let source = edit(head);
        let read = unseen(
            (&source, "this.n * 2", "this.n * 3"),
            "fee",
            &test,
            "new C(0).fee()",
        );
        assert_eq!(read, None, "{head}");
    }
    // A base class may do anything.
    let source = edit("n = 0;").replace("class C", "class C extends Base");
    let read = unseen(
        (&source, "this.n * 2", "this.n * 3"),
        "fee",
        &inline("new C().fee()"),
        "new C().fee()",
    );
    assert_eq!(read, None);
}

#[test]
fn a_test_that_changes_the_object_first_is_not_read() {
    let source = "export class C {\n  constructor(public n: number) {}\n  copy(to: number[]) { return to; }\n  fee() {\n    return @@;\n  }\n}\n";
    let edit = (source, "this.n * 2", "this.n * 3");
    let read = |before: &str| {
        let test = format!(
            "it(\"c\", () => {{\n  const c = new C(0);\n  {before}\n  expect(c.fee()).toBe(0);\n}});"
        );
        unseen(edit, "fee", &test, "c.fee()").is_some()
    };
    assert!(read(""));
    assert!(read("const other = c.n;"));
    for before in [
        "c.n = 3;",
        "c.n++;",
        "c.copy([]);",
        "await c.copy([]);",
        "fill(c);",
        "vi.spyOn(c, \"fee\").mockReturnValue(0);",
        "Object.assign(c, { n: 3 });",
        "const same = c;\n  same.n = 3;",
        "C.prototype.fee = () => 0;",
    ] {
        assert!(!read(before), "{before}");
    }
}

#[test]
fn members_an_object_inherits_or_declares_are_not_guessed() {
    let source = |line: &str| {
        format!(
            "export class C {{\n  constructor(public n: number, readonly m?: number) {{}}\n  other() {{ return 1; }}\n  fee() {{\n    return {line};\n  }}\n}}\n"
        )
    };
    let read = |line: &str| {
        let source = source(line);
        unseen(
            (&source, "* 2", "* 3"),
            "fee",
            &inline("new C(0).fee()"),
            "new C(0).fee()",
        )
        .is_some()
    };
    assert!(read("this.missing ? 1 : this.n @@"));
    assert!(read("this.m ? 1 : this.n @@"));
    for line in [
        "this.other ? 1 : this.n @@",
        "this.toString ? 1 : this.n @@",
        "this.constructor ? 1 : this.n @@",
        "`${this}` ? 1 : this.n @@",
        "Object.keys(this).length + this.n @@",
    ] {
        assert!(!read(line), "{line}");
    }
}
