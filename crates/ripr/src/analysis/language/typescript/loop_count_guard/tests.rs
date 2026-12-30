#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

#[test]
fn a_changed_bound_in_a_counted_header_is_a_loop_header_change() {
    assert!(ts_loop_header_changed(
        "  for (let i = 0; i < attempts; i++) {",
        "  for (let i = 0; i < attempts - 1; i++) {"
    ));
    assert!(ts_loop_header_changed(
        "for (let i = 0; i < n; i++) {",
        "for (let i = 1; i < n; i++) {"
    ));
}

#[test]
fn an_unchanged_header_or_a_non_counted_loop_is_not() {
    assert!(!ts_loop_header_changed(
        "for (let i = 0; i < n; i++) {",
        "for (let i = 0; i < n; i++) { // note"
    ));
    assert!(!ts_loop_header_changed(
        "for (const x of xs) {",
        "for (const y of ys) {"
    ));
    assert!(!ts_loop_header_changed(
        "if (i < attempts) {",
        "if (i < attempts - 1) {"
    ));
    assert!(!ts_loop_header_changed(
        "while (i < attempts) {",
        "while (i < attempts - 1) {"
    ));
}

#[test]
fn formatting_trivia_is_no_header_change_but_meaning_is() {
    assert!(!ts_loop_header_changed(
        "for (let i = 0; i<n; i++) {",
        "for (let i = 0; i < n; i++) {"
    ));
    // A different key, or a different incremented variable, is a change.
    assert!(ts_loop_header_changed(
        "for (let i = 0; i < counts[\"a b\"]; i++) {",
        "for (let i = 0; i < counts[\"ab\"]; i++) {"
    ));
    assert!(ts_loop_header_changed(
        "for (let i = 0; i < n + ++j; i++) {",
        "for (let i = 0; i < n++ + j; i++) {"
    ));
    assert!(ts_loop_header_changed(
        "for (let i = 0; i < n - 1; i++) {",
        "for (let i = 0; i < n -1; i++) {"
    ));
}

#[test]
fn a_header_holding_a_slash_is_compared_as_written() {
    // Regex literal bytes (spaces, brackets) change the iteration count.
    assert!(ts_loop_header_changed(
        "for (let i = 0; i < /a  b/.source.length; i++) {",
        "for (let i = 0; i < /a b/.source.length; i++) {"
    ));
    assert!(ts_loop_header_changed(
        "for (let i = 0; i < /a [b]/.source.length; i++) {",
        "for (let i = 0; i < /a[b]/.source.length; i++) {"
    ));
}

#[test]
fn counter_roots_are_the_receiver_roots_of_count_reads() {
    let roots = |text: &str| -> Vec<String> {
        let masked = ts_mask_literals_and_comments(text);
        counter_roots(&masked)
            .into_iter()
            .map(String::from)
            .collect()
    };
    assert_eq!(roots("fn.mock.callCount()"), ["fn"]);
    assert_eq!(roots("send.mock.calls.length"), ["send"]);
    assert_eq!(roots("(fn as any).mock.callCount()"), ["fn"]);
    assert_eq!(roots("fns[0].mock.callCount()"), ["fns"]);
    assert_eq!(roots("other.fn.mock.callCount()"), ["other"]);
    assert_eq!(roots("m.callCount()"), ["m"]);
    assert_eq!(roots("fn.callCount"), ["fn"]);
    assert_eq!(roots("fn.calledTwice"), ["fn"]);
    assert_eq!(roots("fn.getCalls().length"), ["fn"]);
    assert!(roots("syscalls.length").is_empty());
    assert!(roots("getCallCount()").is_empty());
    assert!(roots("// fn.mock.callCount()").is_empty());
}

fn passes(body: &str, names: &[&str], mock: &str) -> bool {
    hands_mock_to_owner(
        &ts_mask_literals_and_comments(body),
        names,
        Receivers::Bare,
        mock,
    )
}

#[test]
fn an_inline_receiver_names_the_class_it_ends_with() {
    for (receiver, class) in [
        ("new Svc()", Some("Svc")),
        ("await assert.rejects(new Svc(1, new Date())", Some("Svc")),
        ("new Svc(new Map())", Some("Svc")),
        ("(new Svc(new Map()))", Some("Svc")),
        ("await (new Svc())", Some("Svc")),
        ("new Svc<Map<string, number>>(1)", Some("Svc")),
        ("new Svc<() => void>(1)", Some("Svc")),
        ("(new Svc() as any)", Some("Svc")),
        ("(new Svc())!", Some("Svc")),
        ("wrap(new Svc())", None),
        ("new Other(new Svc()).inner()", None),
        ("make<T>(new Svc())", None),
        ("svc", None),
        ("new", None),
        ("é(", None),
    ] {
        assert_eq!(inline_constructed_class(receiver), class, "{receiver}");
    }
}

#[test]
fn the_owner_call_must_mention_the_mock_as_a_free_identifier() {
    let names = ["withRetry"];
    assert!(passes("await withRetry(fn, 2);", &names, "fn"));
    assert!(passes("await withRetry?.(fn, 2);", &names, "fn"));
    assert!(!passes(
        "withRetry(other, 2); console.log(fn);",
        &names,
        "fn"
    ));
    // An unknown callee may forward the mock anywhere: unresolved flow abstains.
    assert!(passes("withRetry(other, 2); log(fn);", &names, "fn"));
    assert!(!passes("withRetry(fnx, 2);", &names, "fn"));
    assert!(!passes(
        "const rewithRetry = (f, n) => n; rewithRetry(fn, 2);",
        &names,
        "fn"
    ));
    // Another value, another binding, and text that is not code.
    assert!(!passes("await withRetry(other.fn, 3);", &names, "fn"));
    assert!(!passes(
        "withRetry(real, 3); other.withRetry(fn, 2);",
        &names,
        "fn"
    ));
    assert!(!passes(
        "withRetry(real, 3); // withRetry(fn, 2)",
        &names,
        "fn"
    ));
    assert!(!passes(
        "withRetry(real, 3); log(\"withRetry(fn, 2)\");",
        &names,
        "fn"
    ));
    // Trivia between a member dot and its callee is still a member call.
    assert!(!passes("other.withRetry(fn, 2);", &names, "fn"));
    assert!(!passes("other. withRetry(fn, 2);", &names, "fn"));
    assert!(!passes("other.\nwithRetry(fn, 2);", &names, "fn"));
    assert!(!passes("other./* member */withRetry(fn, 2);", &names, "fn"));
    assert!(!passes("other?.withRetry(fn, 2);", &names, "fn"));
    // A renamed import is the owner under its local name.
    assert!(passes("await retry(fn, 2);", &["retry"], "fn"));
    // Under the canonical name alone `retry` is an unknown callee, so the
    // unresolved flow abstains.
    assert!(passes("await retry(fn, 2);", &names, "fn"));
}

#[test]
fn any_way_of_handing_the_mock_over_counts() {
    let names = ["withRetry"];
    for call in [
        "withRetry(() => fn(), 2);",
        "withRetry(fn.bind(null), 2);",
        "withRetry(fn as any, 2);",
        "withRetry((fn), 2);",
        "withRetry(c ? fn : g, 2);",
        "withRetry(...[fn, 2]);",
        "const task =\n  fn;\nwithRetry(task, 2);",
        "const task = async () =>\n  fn();\nwithRetry(task, 2);",
        "const task = true\n  ? fn\n  : null;\nwithRetry(task as any, 2);",
        "let t: any; t ??= fn; withRetry(t, 2);",
        "const o: any = {}; o.task = fn; withRetry(o.task, 2);",
        "const arr: any[] = []; arr.push(fn); withRetry(arr[0], 2);",
        "function go(f: { x?: number } | any) {\n  return withRetry(f, 2);\n}\ngo(fn);",
        "const go = once(withRetry); go(fn, 2);",
        "let go: any; go = (f) => withRetry(f, 2); go(fn);",
        "const h = { go(f) { return withRetry(f, 2); } }; h.go(fn);",
        "class H { go(f) { return withRetry(f, 2); } }\nnew H().go(fn);",
        "withRetry((f = fn) => f(), 2);",
        "let task = real; task = fn; withRetry(task, 2);",
        "const task: () => Promise<string> = fn; withRetry(task, 2);",
        "const task = fn; withRetry(task, 2);",
        "const run = () => fn(); const again = run; withRetry(again, 2);",
        "const args = [fn, 2] as const; withRetry(...args);",
        "const { run } = { run: fn }; withRetry(run, 2);",
        "const [t] = [fn]; withRetry(t, 2);",
        "const h = { fn }; withRetry(h.fn, 2);",
        "const opts = { task: fn }; withRetry(opts.task, 2);",
        "let t; t = fn; withRetry(t, 2);",
        "withRetry<number>(fn, 2);",
        "withRetry!(fn, 2);",
        "(withRetry)(fn, 2);",
        "(0, withRetry)(fn, 2);",
        "withRetry.call(null, fn, 2);",
        "withRetry.apply(null, [fn, 2]);",
        "withRetry.bind(null, fn, 2)();",
        "const r = withRetry; r(fn, 2);",
        "const go = (f) => withRetry(f, 2); go(fn);",
        "function go(f) {\n  return withRetry(f, 2);\n}\ngo(fn);",
        "withRetry(\n  fn,\n  2,\n);",
    ] {
        assert!(passes(call, &names, "fn"), "{call}");
    }
    // A local that does not carry the mock, or a member value, does not.
    for call in [
        "withRetry(async (fn = async () => 1) => fn(), 3);",
        "withRetry(async function (fn) { return fn(); }, 3);",
        "const cb = (fn) => fn(); withRetry(cb, 3);",
        "const task = other; withRetry(task, 2);",
        "const task = other.fn; withRetry(task, 2);",
        "withRetry(() => other.fn(), 2);",
        "const other = { fn: g }; withRetry(other.fn, 2);",
        "const n = fn.mock.callCount(); withRetry(real, n);",
        "const go = (f) => withRetry(f, 2); go(real); console.log(fn);",
        "withRetry(real, 3, { fn: 1 });",
        "const cfg = make({ fn: 1 }); console.log(cfg);",
        "const local = (f, n) => n; local(fn, 2);",
    ] {
        assert!(!passes(call, &names, "fn"), "{call}");
    }
}

fn wrapped(body: &str, mock: &str) -> bool {
    let text = format!("it(\"x\", async () => {{\n{body}\n}});");
    hands_mock_to_owner(
        &ts_mask_literals_and_comments(&text),
        &["withRetry"],
        Receivers::Bare,
        mock,
    )
}

#[test]
fn unresolved_flow_abstains_and_unrelated_use_does_not() {
    for body in [
        "const h: any[] = [];\nconst n = h.push(fn);\nawait withRetry(h[0], 2);",
        "const outer = vi.fn();\nouter.mockImplementation(fn);\nawait withRetry(outer, 2);",
        "const reg: any = { list: [] as any[], register(f: any) { this.list.push(f); } };\nreg.register(fn);\nawait withRetry(reg.list[0], 2);",
        "await Promise.all([fn].map(async (f) => {\n  await withRetry(f, 2);\n}));",
        "await Promise.resolve(fn).then(async (f) => {\n  await withRetry(f, 2);\n});",
        "h.use(fn);",
        "emitter.on('x', fn);",
        "mock.method(deps, 'load', () => fn());\nawait withRetry(() => deps.load(), 2);",
        "stash.push(() => fn());\nawait withRetry(stash[0], 2);",
        "cbs.a = () => fn();\nawait withRetry(cbs.a, 2);",
        "Object.assign(deps, { load: () => fn() });",
        "reg.fns.push(async () => { await fn(); });",
        "const run = makeRunner();\nawait run(fn);",
        "const { run } = makeRunner();\nawait run(fn);",
        "const { withRetry: r } = await import('../src/retry');\nawait r(fn, 2);",
        "t.mock.method(obj, 'x', fn);",
    ] {
        assert!(wrapped(body, "fn"), "{body}");
    }
    for body in [
        "const lg = vi.fn();\nlg('x');",
        "const lg = vi.fn();\nawait lg();",
        "const lg = vi.fn();\nlg.mockReturnValue(1);\nlg.mockClear();",
        "const lg = vi.fn();\nsetTimeout(lg, 0);",
        "const lg = vi.fn();\nassert(lg);\nt.assert.ok(lg);",
        "const lg = vi.fn();\nconst helper = (x) => x;\nhelper(lg);",
        "const lg = vi.fn();\nconsole.log(lg);\nassert.ok(lg);",
        "const lg = vi.fn();\nother.withRetry(lg, 2);",
    ] {
        assert!(
            !wrapped(&format!("{body}\nawait withRetry(real, 3);"), "lg"),
            "{body}"
        );
    }
}

#[test]
fn malformed_text_never_panics() {
    for text in [
        "}}} )) ]] withRetry(fn",
        "function",
        "function (",
        "function f(a) {",
        "=> => fn",
        "(fn) =>",
        "const = fn; let x; var",
        "withRetry(fn, \u{e9}\u{4e2d}) => { fn",
        "{ { fn withRetry } ",
        ".mock.calls .callCount( toHaveBeenCalledTimes(",
    ] {
        let masked = ts_mask_literals_and_comments(text);
        let _ = counter_roots(&masked);
        let _ = hands_mock_to_owner(&masked, &["withRetry"], Receivers::Bare, "fn");
    }
}

#[test]
fn a_labelled_or_quoted_header_is_still_a_counted_header() {
    assert!(ts_loop_header_changed(
        "outer: for (let i = 0; i < attempts; i++) {",
        "outer: for (let i = 0; i < attempts - 1; i++) {"
    ));
    assert_eq!(
        for_header_clauses("for (let i = 0; i < \"a;b)\".length; i++) {"),
        Some(["let i = 0", "i < \"a;b)\".length", "i++"])
    );
    assert!(ts_loop_header_changed(
        "for (let i = 0; i < \"a;b\".length; i++) {",
        "for (let i = 0; i < \"a;bc\".length; i++) {"
    ));
}

#[test]
fn member_calls_count_only_where_the_owner_is_called_through_a_receiver() {
    let svc = ["svc".to_string()];
    let call = |receivers| {
        hands_mock_to_owner(
            "svc.retry(fn, 2); ns.retry(fn, 2);",
            &["retry"],
            receivers,
            "fn",
        )
    };
    assert!(call(Receivers::Namespaces(&svc)));
    assert!(!call(Receivers::Bare));
    assert!(hands_mock_to_owner(
        "ns.retry(fn, 2);",
        &["retry"],
        Receivers::Namespaces(&["ns".to_string()]),
        "fn"
    ));
    assert!(!hands_mock_to_owner(
        "other.retry(fn, 2);",
        &["retry"],
        Receivers::Namespaces(&["ns".to_string()]),
        "fn"
    ));
}

#[test]
fn a_method_owner_is_called_bare_only_through_a_name_bound_to_it() {
    let svc = ["svc".to_string()];
    let members = Receivers::Members(&svc, "retry");
    assert!(hands_mock_to_owner(
        "svc.retry(fn, 2);",
        &["retry"],
        members,
        "fn"
    ));
    // A same-named local function is not the method.
    assert!(!hands_mock_to_owner(
        "const retry = (f) => f();\nretry(fn);",
        &["retry"],
        members,
        "fn"
    ));
    // A name bound to the method is.
    assert!(hands_mock_to_owner(
        "const retry = svc.retry.bind(svc);\nretry(fn, 2);",
        &["retry"],
        members,
        "fn"
    ));
    assert!(hands_mock_to_owner(
        "const go = (f) => svc.retry(f);\ngo(fn);",
        &["retry"],
        members,
        "fn"
    ));
}

/// #18389: a method called straight on a factory call the relation resolved
/// (listed as `makeSvc()`) runs the owner, as a factory-built local does; a
/// member, longer or constructed callee does not.
#[test]
fn a_method_called_on_an_inline_factory_call_runs_the_owner() {
    let names = ["makeSvc()".to_string(), "shop.makeSvc()".to_string()];
    let members = Receivers::Members(&names, "retry");
    for call in [
        "makeSvc().retry(fn, 2);",
        "makeSvc<number>(1)\n  .retry(fn, 2);",
        "makeSvc<() => void>(1).retry(fn, 2);",
        "makeSvc()?.retry(fn, 2);",
        "makeSvc<Map<string, () => number>>(1).retry(fn, 2);",
        "expect(makeSvc(opts).retry(fn, 2));",
        "shop.makeSvc().retry(fn, 2);",
    ] {
        assert!(
            hands_mock_to_owner(call, &["retry"], members, "fn"),
            "{call}"
        );
    }
    for call in [
        "xmakeSvc().retry(fn, 2);",
        "obj.makeSvc().retry(fn, 2);",
        "obj. makeSvc().retry(fn, 2);",
        "new makeSvc().retry(fn, 2);",
        "makeSvc().other().retry(fn, 2);",
    ] {
        assert!(
            !hands_mock_to_owner(call, &["retry"], members, "fn"),
            "{call}"
        );
    }
    // Control: without the `callee()` entry the inline call names no receiver.
    let bound_only = ["svc".to_string()];
    assert!(!hands_mock_to_owner(
        "makeSvc().retry(fn, 2);",
        &["retry"],
        Receivers::Members(&bound_only, "retry"),
        "fn"
    ));
}

#[test]
fn a_mock_declared_inside_a_subtest_callback_is_the_counted_mock() {
    let subtest = "await t.test('sub', async () => {\n  const fn = mock.fn();\n  await assert.rejects(withRetry(fn, 2), /down/);\n});";
    assert!(hands_mock_to_owner(
        subtest,
        &["withRetry"],
        Receivers::Bare,
        "fn"
    ));
    // A callback that redeclares a mock declared outside it shadows it.
    let shadow = "const fn = mock.fn();\nawait withRetry(async () => { const fn = () => 0; return fn(); }, 2);";
    assert!(!hands_mock_to_owner(
        shadow,
        &["withRetry"],
        Receivers::Bare,
        "fn"
    ));
}

#[test]
fn a_declaration_scan_reads_every_declarator_and_only_the_functions_own_block() {
    assert_eq!(declarator_names(" a = 1, fn = f(x, y);\nz"), ["a", "fn"]);
    assert_eq!(declarator_names(" { a, b } = o, c = 2"), ["a", "b", "c"]);
    assert!(declares_local("() => { const a = 1, fn = 2; }", "fn"));
    assert!(!declares_local(
        "x => x ? fn : () => { const fn = 1; }",
        "fn"
    ));
    assert!(!declares_local("() => fn(() => { const fn = 1; })", "fn"));
    assert!(declares_local(
        "function (a) { const fn = 1; return a; }",
        "fn"
    ));
    assert!(declares_local(
        "function (a) { a.map(b => b); const fn = 1; }",
        "fn"
    ));
}

#[test]
fn a_cast_receiver_is_still_the_receiver() {
    let svc = ["svc".to_string()];
    for call in [
        "(svc as any).retry(fn, 2);",
        "svc!.retry(fn, 2);",
        "(svc as unknown as Svc)!.retry(fn, 2);",
    ] {
        assert!(
            hands_mock_to_owner(call, &["retry"], Receivers::Members(&svc, "retry"), "fn"),
            "{call}"
        );
    }
    assert!(!hands_mock_to_owner(
        "(other as any).retry(fn, 2);",
        &["retry"],
        Receivers::Members(&svc, "retry"),
        "fn"
    ));
    // A constructor's or callee's argument list is not a cast group.
    assert_eq!(
        without_receiver_casts("new Svc(opts as any)"),
        "new Svc(opts as any)"
    );
    assert_eq!(
        without_receiver_casts("other (svc as any)"),
        "other (svc as any)"
    );
    assert_eq!(without_receiver_casts("(svc as any)"), "svc");
    assert_eq!(without_receiver_casts("await (svc as any)"), "await svc");
    for group in [
        "=> (svc as any)",
        "if (a) (svc as any)",
        "while (a) (svc as any)",
        "yield (svc as any)",
        "throw (svc as any)",
        "else (svc as any)",
        "do (svc as any)",
        "x in (svc as any)",
        "delete (svc as any)",
        "export default (svc as any)",
        "return(svc as any)",
        "await(svc as any)",
        "throw(svc as any)",
        "a > (svc as any)",
        "a >> (svc as any)",
        "if(a)(svc as any)",
        "while(a)(svc as any)",
        "(((svc as any) as Svc))",
        "(svc  as  any)",
        "(svc\nas any)",
        "(<Svc>svc)",
        "(svc satisfies Svc)",
        "(svc!)",
        "await (await (svc as any))",
        "(svc as unknown as (() => void))",
    ] {
        let reduced = without_receiver_casts(group);
        assert!(
            reduced.ends_with("svc") && !reduced.contains("as "),
            "{group} -> {reduced}"
        );
    }
    for call in [
        "f(svc as any)",
        "a[0](svc as any)",
        "a()(svc as any)",
        "f<T>(svc as any)",
        "new Svc (opts as any)",
    ] {
        assert_eq!(without_receiver_casts(call), call, "{call}");
    }
    for stmt in [
        "const go = () => (svc as any).retry(fn, 2);",
        "if (a) (svc as any).retry(fn, 2);",
        "yield (svc as any).retry(fn, 2);",
        "else (svc as any).retry(fn, 2);",
        "return(svc as any).retry(fn, 2);",
        "if(a)(svc as any).retry(fn, 2);",
        "(((svc as any) as Svc)).retry(fn, 2);",
        "await (await (svc as any)).retry(fn, 2);",
        "(<Svc>svc).retry(fn, 2);",
        "(svc satisfies Svc).retry(fn, 2);",
        "(svc!).retry(fn, 2);",
        "(a, svc as any).retry(fn, 2);",
        "(0, svc).retry(fn, 2);",
        "(a as any, svc).retry(fn, 2);",
        "(a, svc as Map<A, B>).retry(fn, 2);",
        "(a, svc as Map<A, B>, svc).retry(fn, 2);",
    ] {
        assert!(
            hands_mock_to_owner(stmt, &["retry"], Receivers::Members(&svc, "retry"), "fn"),
            "{stmt}"
        );
    }
    for stmt in [
        "other (svc as any).retry(fn, 2);",
        "(a, other as any).retry(fn, 2);",
        "obj.return(svc as any).retry(fn, 2);",
        "obj.if(a)(svc as any).retry(fn, 2);",
        "f<T> (svc as any).retry(fn, 2);",
        "wrap(svc as any).retry(fn, 2);",
        "f(a)(svc as any).retry(fn, 2);",
    ] {
        assert!(
            !hands_mock_to_owner(stmt, &["retry"], Receivers::Members(&svc, "retry"), "fn"),
            "{stmt}"
        );
    }
    for text in ["{", "[", "const {", "const [é", "{ é"] {
        let _ = declares_local(&format!("() => {{ {text}"), "fn");
        let _ = binding_names(text);
    }
}

#[test]
fn binding_names_skip_defaults_and_keys() {
    assert_eq!(binding_names(" a = fn;"), ["a"]);
    assert_eq!(binding_names(" { a = fn, b: c, d } = o"), ["a", "c", "d"]);
    assert_eq!(binding_names(" [a = fn, b] = o"), ["a", "b"]);
    assert_eq!(binding_names(" r: ReturnType<typeof fn> = x"), ["r"]);
    // Bound the work, not the time (#10483, #20279): the reduction counts the
    // bytes each pass rescans. The budget caps the passes, so on a fixed shape
    // the work grows with the length of the input; a budget that grew with the
    // input would make it quadratic.
    for (unit, closer) in [
        ("(", ")"),
        ("(a, (", "))"),
        ("(<T>", ")"),
        ("(", "!)"),
        ("(x, ", ")"),
        // Unbalanced: the reduction stops at the first unmatched `)`.
        ("(", "))"),
        ("!)(", "!)"),
    ] {
        let mut shallower = None;
        for depth in [500, 1_000, 2_000] {
            let nested = format!("{}svc as any{}", unit.repeat(depth), closer.repeat(depth));
            take_reduction_work();
            let _ = without_receiver_casts(&nested);
            let work = take_reduction_work();
            // Each of the `REDUCTION_BUDGET` calls loops at most 8 times, and
            // one loop counts at most the input twice.
            assert!(
                work > 0 && work <= 2 * 8 * REDUCTION_BUDGET * nested.len(),
                "{unit:?} at {depth}: {work} bytes rescanned for {} input bytes",
                nested.len()
            );
            if let Some(shallower) = shallower {
                assert!(
                    work < 3 * shallower,
                    "{unit:?} at {depth}: work grew from {shallower} to {work} on doubling"
                );
            }
            shallower = Some(work);
        }
    }
    let deep = format!("{}new Svc(){}", "(".repeat(5000), ")".repeat(5000));
    assert_eq!(inline_constructed_class(&deep), None);
}

#[test]
fn nested_parentheses_in_the_test_clause_do_not_end_the_header() {
    assert_eq!(
        for_header_clauses("for (let i = 0; i < f(a, (b)); i++) {"),
        Some(["let i = 0", "i < f(a, (b))", "i++"])
    );
}
