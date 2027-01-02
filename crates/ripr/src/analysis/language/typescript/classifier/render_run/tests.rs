//! The render run answers like Vitest. Each component, edit and test below was
//! run under Vitest with jsdom and Testing Library.

use super::*;

const HEAD: &str = "import { render, screen } from '@testing-library/react';\nimport { expect, it } from 'vitest';\nimport { C } from './C';\n";

/// Whether the test passes with `component`, or what stopped the run.
fn run(component: &str, body: &str) -> Result<bool, &'static str> {
    run_file(
        component,
        &format!("{HEAD}it('works', async () => {{\n{body}\n}});\n"),
        4,
    )
}

fn run_file(component: &str, test: &str, line: usize) -> Result<bool, &'static str> {
    let given = |file: &str, source: &str| RunSource {
        file: PathBuf::from(file),
        source: source.to_string(),
    };
    let (component, test) = (given("src/C.tsx", component), given("src/C.test.tsx", test));
    // The product runs on the parse worker, whose stack is larger still.
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            run_test(&component, &test, line, &Allocator::default())
                .map(|answer| answer == TestAnswer::Passes)
        })
        .map_err(|_error| "no thread")?
        .join()
        .unwrap_or(Err("panicked"))
}

/// `component` holds one `<<old|new>>` edit.
fn before_and_after(component: &str, body: &str) -> [Result<bool, &'static str>; 2] {
    let version = |new: bool| -> Option<String> {
        let (head, rest) = component.split_once("<<")?;
        let (edit, tail) = rest.split_once(">>")?;
        let (old, after) = edit.split_once('~')?;
        Some(format!("{head}{}{tail}", if new { after } else { old }))
    };
    [false, true].map(|new| match version(new) {
        Some(source) => run(&source, body),
        None => Err("no edit"),
    })
}

/// Component with an edit, a test that catches it, and one that does not.
const CASES: &[(&str, &str, &str)] = &[
    (
        r#"export function C({ name }: { name: string }) {
  return <h1><<Hello~Goodbye>>, {name}</h1>;
}"#,
        r#"render(<C name="Ada" />);
expect(screen.getByText('Hello, Ada')).toBeInTheDocument();"#,
        r#"const { container } = render(<C name="Ada" />);
expect(container.querySelector('h1')).not.toBeNull();"#,
    ),
    (
        r#"export function C({ cents }: { cents: number }) {
  return <span data-testid="price">{(cents / <<100~1000>>).toFixed(2)}</span>;
}"#,
        r#"render(<C cents={250} />);
expect(screen.getByTestId('price').textContent).toBe('2.50');"#,
        r#"render(<C cents={0} />);
expect(screen.getByTestId('price').textContent).toBe('0.00');"#,
    ),
    (
        r#"function Badge({ tone, children }: { tone: string; children: React.ReactNode }) {
  return <em data-testid="badge" data-tone={tone}>{children}</em>;
}
export function C({ late }: { late: boolean }) {
  return <Badge tone={late ? <<'red'~'amber'>> : 'green'}>Order</Badge>;
}"#,
        r#"render(<C late />);
expect(screen.getByTestId('badge')).toHaveAttribute('data-tone', 'red');"#,
        r#"render(<C late />);
expect(screen.getByTestId('badge')).toBeInTheDocument();"#,
    ),
    (
        r#"export function C({ items }: { items: string[] }) {
  if (items.length === 0) {
    return <p><<No results~Nothing here>></p>;
  }
  return <p>{items.length} results</p>;
}"#,
        r#"render(<C items={[]} />);
expect(screen.getByText('No results')).toBeInTheDocument();"#,
        r#"render(<C items={['a']} />);
expect(screen.getByText('1 results')).toBeInTheDocument();"#,
    ),
    (
        r#"export function C({ error, touched }: { error?: string; touched: boolean }) {
  if (!error <<||~&&>> !touched) return null;
  return <p role="alert">{error}</p>;
}"#,
        r#"render(<C error="Required" touched={false} />);
expect(screen.queryByText('Required')).toBeNull();"#,
        r#"render(<C error="Required" touched />);
expect(screen.getByText('Required')).toHaveTextContent('Required');"#,
    ),
    (
        r#"export function C({ tasks }: { tasks: { id: number; title: string; done: boolean }[] }) {
  return (
    <ul>
      {tasks.filter((task) => <<!task.done~task.done>>).map((task) => (
        <li key={task.id}>{task.title}</li>
      ))}
    </ul>
  );
}"#,
        r#"render(<C tasks={[{ id: 1, title: 'Wash', done: false }, { id: 2, title: 'Cook', done: true }]} />);
expect(screen.getByText('Wash')).toBeInTheDocument();
expect(screen.queryByText('Cook')).not.toBeInTheDocument();"#,
        r#"const { container } = render(<C tasks={[{ id: 1, title: 'Wash', done: false }, { id: 2, title: 'Cook', done: true }]} />);
expect(container.querySelectorAll('li')).toHaveLength(1);"#,
    ),
    (
        r#"function initials(name: string) {
  return name.split(' ').map((part) => part[0]).join(<<''~'.'>>);
}
export function C({ name }: { name: string }) {
  return <abbr data-testid="who">{initials(name)}</abbr>;
}"#,
        r#"render(<C name="Ada Byron" />);
expect(screen.getByTestId('who').textContent).toBe('AB');"#,
        r#"render(<C name="Ada" />);
expect(screen.getByTestId('who').textContent).toBe('A');"#,
    ),
    (
        r#"export function C({ n }: { n: number }) {
  return <table><tbody><tr><td data-testid="cell" colSpan={n > 1 ? <<undefined~2>> : 1}>x</td></tr></tbody></table>;
}"#,
        r#"render(<C n={3} />);
expect(screen.getByTestId('cell').getAttribute('colspan')).toBe(null);"#,
        r#"render(<C n={1} />);
expect(screen.getByTestId('cell').getAttribute('colspan')).toBe('1');"#,
    ),
    (
        r#"export function C({ note }: { note: string }) {
  return <form data-testid="form"><textarea defaultValue={<<note~note + 'q'>>} /> end</form>;
}"#,
        r#"render(<C note="" />);
expect(screen.getByTestId('form').textContent).toBe(' end');"#,
        r#"const { container } = render(<C note="a" />);
expect(container.querySelectorAll('textarea')).toHaveLength(1);"#,
    ),
    (
        r#"export function C({ n }: { n: number }) {
  return <>{n > 1 ? <<'many'~'lots'>> : 'one'}</>;
}"#,
        r#"render(<C n={2} />);
expect(screen.queryByText('many')).toBeInTheDocument();"#,
        r#"render(<C n={1} />);
expect(screen.getByText('one').textContent).toBe('one');"#,
    ),
];

#[test]
fn a_test_is_answered_on_both_versions_of_the_edit() {
    for (component, catches, misses) in CASES {
        assert_eq!(
            before_and_after(component, catches),
            [Ok(true), Ok(false)],
            "{component}\n{catches}"
        );
        assert_eq!(
            before_and_after(component, misses),
            [Ok(true), Ok(true)],
            "{component}\n{misses}"
        );
    }
}

#[test]
fn anything_outside_the_subset_stops_the_run() {
    let shows = "render(<C n={1} />);\nexpect(screen.getByText('1').textContent).toBe('1');";
    let plain = "export function C({ n }) { return <b>{n}</b>; }";
    assert_eq!(run(plain, shows), Ok(true));
    for (component, why) in [
        (
            "import { Icon } from './Icon';\nexport function C({ n }) { return <b><Icon />{n}</b>; }",
            "import of another file",
        ),
        (
            "import { useState } from 'react';\nexport function C({ n }) { const [v] = useState(n); return <b>{v}</b>; }",
            "package import",
        ),
        (
            "register();\nexport function C({ n }) { return <b>{n}</b>; }",
            "module with top-level effects",
        ),
        (
            "export class C { render() { return null; } }",
            "missing export",
        ),
        (
            "let base = 0;\nexport function C({ n }) { return <b>{n + base}</b>; }",
            "module variable",
        ),
        (
            "export function C({ n }) { return <b>{Date.now() ? n : 0}</b>; }",
            "unresolved name",
        ),
        (
            "export function C({ n }) { return <C n={n} />; }",
            "call depth",
        ),
        (
            "export function C({ n }) { return <b ref={n}>{n}</b>; }",
            "ref or raw HTML",
        ),
        (
            "export function C({ n }) { return [<i key='a'>x</i>, <b key='a'>{n}</b>]; }",
            "two children with one key",
        ),
        (
            "export function C({ n }) { return <p><textarea value='a' defaultValue='b' /><b>{n}</b></p>; }",
            "textarea value",
        ),
        (
            "export function C({ n }) { return <b>&nbsp;{n}</b>; }",
            "character reference",
        ),
    ] {
        assert_eq!(run(component, shows), Err(why), "{component}");
    }
    for (body, why) in [
        ("render(<C n={1} />, { wrapper: C });", "library call"),
        (
            "render(<C n={1} />);\nexpect(screen.getByText('1')).toMatchSnapshot();",
            "matcher",
        ),
        (
            "render(<C n={1} />);\nscreen.getByText('1').textContent = '2';",
            "expression",
        ),
        ("render(<C n={1} />);", "no assertion ran"),
        (
            "render(<C n={1} />);\nexpect(screen.getByText('1').getAttribute('className')).toBeNull();",
            "attribute name",
        ),
        (
            "render(<C n={1} />);\nexpect(screen.findByText('9')).toBeTruthy();",
            "query not awaited",
        ),
        (
            "render(<C n={1} />);\nexpect(screen.queryByRole('banner')).toBeNull();",
            "role",
        ),
        (
            "render(<C n={1} />);\nexpect(1.005.toFixed(2)).toBe('1.00');\nexpect((2.5).toFixed(0)).toBe('3');",
            "toFixed tie",
        ),
    ] {
        assert_eq!(run(plain, body), Err(why), "{body}");
    }
    for (text, passes) in [("1", true), ("9", false)] {
        let body = format!(
            "render(<C n={{1}} />);\nexpect(await screen.findByText('{text}')).toBeTruthy();"
        );
        assert_eq!(run(plain, &body), Ok(passes), "{text}");
    }
}

#[test]
fn a_test_file_that_changes_its_environment_is_not_read() {
    let component = "export function C({ n }) { return <b>{n}</b>; }";
    let test = |setup: &str| {
        format!(
            "{HEAD}{setup}\nit('works', () => {{\nrender(<C n={{1}} />);\nexpect(screen.getByText('1').textContent).toBe('1');\n}});\n"
        )
    };
    for setup in [
        "const unused = 1;",
        "describe('x', () => { const n = 1; it('y', () => {}); });",
        "const rows = [{ n: 1, pick: vi.fn() }, { n: String(2), pick: () => patch() }];",
        "const row = (n) => ({ n });\nconst rows = [row(1)];",
        "import '@testing-library/jest-dom'; const URL = 'x'; const rows = [URL, String(1)];",
        "describe('x', () => { const pick = vi.fn(); it.each([1, 2])('y %s', () => { patch(); }); });",
    ] {
        let line = 5 + setup.matches('\n').count();
        assert_eq!(run_file(component, &test(setup), line), Ok(true), "{setup}");
    }
    for setup in [
        "vi.mock('./C', () => ({ C: () => null }));",
        "vi.spyOn(Math, 'round');",
        "beforeEach(() => { document.body.innerHTML = ''; });",
        "install();",
        "import './patch';",
        "describe('x', () => { patch(); });",
        "describe.skip('x', () => { const made = patch(); });",
        "describe('x', () => { const rows = [patch()]; it('y', () => {}); });",
        "describe('x', () => { const rows = { a: [...patch()] }; it('y', () => {}); });",
        "describe('x', () => { it('y', patch()); });",
        "describe('x', () => { it.each([patch()])('y', () => {}); });",
        "describe(patch(), () => {});",
        "it.each(patch())('y', () => {});",
        "it.each`${patch()}`('y', () => {});",
        "it('y', patch());",
        "patch();",
        "const rows = [patch()];",
        "const rows = Array.from([1], patch);",
        "const rows = { a: n => n, b: `${patch()}` };",
        "export const { rows } = patch();",
        "const view = render(<C n={2} />);",
        "beforeAll(() => { render(<C n={2} />); });",
        "const hoisted = vi.hoisted(() => patch());",
        "if (patch) { patch(); }",
        "class Rows { static all = patch(); }",
        "import 'lib/patch';",
        "const Math = { random: () => patch() }; const rows = [Math.random()];",
        "describe('x', () => { const rows = [String(1)]; it('y', () => {}); }); function String() { patch(); }",
        "import { Map } from './map'; describe('x', () => { const rows = [new Map()]; });",
        "import { describe } from './suite'; describe('x', () => {});",
        "import { test } from 'lib/test'; test('x', () => {});",
        "const vi = { fn: () => patch() }; const rows = [vi.fn()];",
    ] {
        assert!(run_file(component, &test(setup), 5).is_err(), "{setup}");
    }
}

/// `C` compares with `S.n`, which other code may change before the test runs.
#[test]
fn an_object_that_outlives_a_test_is_known_only_when_nothing_changes_it() {
    let own =
        "const S = { n: 9 };\nexport function C({ n }) { return <b>{n > S.n ? '9+' : n}</b>; }";
    let shared = format!("export {own}");
    let head = HEAD.replace("{ C }", "{ C, S }");
    let test = "it('works', () => { render(<C n={10} />); expect(screen.getByText('9+')).toBeTruthy(); });\n";
    let run = |component: &str, head: &str, before: &str| {
        let line = 4 + before.matches('\n').count();
        run_file(component, &format!("{head}{before}{test}"), line)
    };
    let unknown = Err("object that other code may change");
    for before in [
        "",
        "const patch = () => { let n = 1; n += 1; };\n",
        "const row = { n: 1 };\nit('a', () => { render(<C {...row} />); });\n",
    ] {
        assert_eq!(run(own, HEAD, before), Ok(true), "{before}");
    }
    // Another file of the project may be handed `S` by the component.
    assert_eq!(run(own, HEAD, "import { row } from './rows';\n"), unknown);
    // The file shares `S`, and the test file or a helper takes it.
    assert_eq!(run(&shared, HEAD, ""), Ok(true));
    assert_eq!(run(&shared, &head, ""), unknown);
    assert_eq!(
        run(&shared, HEAD, "import { patch } from './patch';\n"),
        unknown
    );
    assert_eq!(
        run(
            &shared,
            HEAD,
            "import '@testing-library/jest-dom/vitest';\n"
        ),
        Ok(true)
    );
    let star = HEAD.replace("{ C }", "* as file");
    assert_eq!(
        run(&shared, &star, "const C = file.C;\n"),
        Err("missing export")
    );
    // The component's file writes to it.
    for write in [
        "S.n = 50;",
        "S['n'] = 50;",
        "S.n++;",
        "delete S.n;",
        "Object.assign(S, { n: 50 });",
        "const same = S; same.n = 50;",
        "for (const one of [S]) one.n = 50;",
        "let one = {}; one = S; one.n = 50;",
        "let one = {}; if (S) one = S; one.n = 50;",
        "let one = {}; for (one of [S]) one.n = 50;",
        "try { throw S; } catch (one) { one.n = 50; }",
        "for (S.n of [50]) {}",
        "for ([S.n] of [[50]]) {}",
        "for ({ n: S.n } of [{ n: 50 }]) {}",
        "for (S.n in { a: 1 }) {}",
        "Object.assign.call(null, S, { n: 50 });",
        "const { assign } = Object; assign(S, { n: 50 });",
        "const put = Object.assign; put(S, { n: 50 });",
        "Array.prototype.push.call(S, 50);",
        "const add = [].push.bind(S); add(50);",
        "Reflect.set(S, 'n', 50);",
    ] {
        let component = format!("{own}\nexport function Other() {{ {write} return null; }}");
        assert_eq!(run(&component, HEAD, ""), unknown, "{write}");
    }
    let given =
        format!("import {{ patch }} from './patch';\n{own}\nexport const D = () => patch(S);");
    assert_eq!(run(&given, HEAD, ""), unknown);
    // Code that is not read may be handed it under another name.
    for (more, answer) in [
        ("const D = () => <Kid o={S} />;", unknown),
        ("const D = ({ o = S }) => <Kid {...o} />;", unknown),
        ("const D = () => <Kid>{S.n}</Kid>;", unknown),
        ("const D = () => { const o = S; useKid(o); };", unknown),
        (
            "const D = () => { const put = useKid(); const o = S; put(o); };",
            unknown,
        ),
        ("const Same = Kid; const D = () => <Same o={S} />;", unknown),
        (
            "const D = () => React.cloneElement(<Kid />, { o: S });",
            unknown,
        ),
        ("const D = () => <Kid size=\"2\"><b>go</b></Kid>;", Ok(true)),
        ("const D = (p: Kid) => <b>{p.n}</b>;", Ok(true)),
    ] {
        let component = format!("import {{ Kid, useKid }} from './kid';\n{own}\n{more}");
        assert_eq!(run(&component, HEAD, ""), answer, "{more}");
    }
    // Writes to values made on the spot change nothing else.
    for write in [
        "const out = []; out.push(1);",
        "const box = useRef(null); box.current = 1;",
        "[3, 1].sort();",
        "const less = (n) => n - S.n; [3, 1].map((n) => less(n) + S.n).join(', '); less(S);",
        "document.title = 'x';",
    ] {
        let component = format!("{own}\nexport function Other() {{ {write} return null; }}");
        assert_eq!(run(&component, HEAD, ""), Ok(true), "{write}");
    }
    // An object of the test file, changed by an earlier test.
    let plain = "export function C({ row }) { return <b>{row.n}</b>; }";
    for (earlier, answer) in [
        ("", Ok(true)),
        ("it('a', () => { row.n = 2; });\n", unknown),
    ] {
        for suite in [false, true] {
            let (open, close) = if suite {
                ("describe('s', () => {\n", "});\n")
            } else {
                ("", "")
            };
            let before = format!("{HEAD}{open}const row = {{ n: 1 }};\n{earlier}");
            let line = 1 + before.matches('\n').count();
            let file = format!(
                "{before}it('works', () => {{ render(<C row={{row}} />); expect(screen.getByText('1')).toBeTruthy(); }});\n{close}"
            );
            assert_eq!(run_file(plain, &file, line), answer, "{earlier} {suite}");
        }
    }
    // The component changes the object it is given.
    let sorting = "export function C({ row }) { return <b>{row.n}</b>; }\nexport const Other = ({ rows }) => rows.sort();";
    let file = format!(
        "{HEAD}const row = {{ n: 1 }};\nit('works', () => {{ render(<C row={{row}} />); expect(screen.getByText('1')).toBeTruthy(); }});\n"
    );
    assert_eq!(run_file(sorting, &file, 5), unknown);
}

#[test]
fn what_the_component_file_runs_when_it_loads_is_read() {
    let body = "render(<C n={1} />);\nexpect(screen.getByText('1').textContent).toBe('1');";
    let file =
        |more: &str| format!("{more}\nexport function C({{ n }}) {{ return <b>{{n}}</b>; }}");
    for more in [
        "import { cva } from 'class-variance-authority';\nconst box = cva('p-2');",
        "const twice = (n) => n * 2;\nconst four = twice(2);",
    ] {
        assert_eq!(run(&file(more), body), Ok(true), "{more}");
    }
    for more in [
        "import { patch } from './patch';\nconst rows = [patch()];",
        "import { patch } from '@/patch';\nconst rows = patch();",
        "for (const key of ['a']) { document.title = key; }",
    ] {
        assert!(run(&file(more), body).is_err(), "{more}");
    }
}

#[test]
fn hooks_and_suite_constants_around_the_test_are_read() {
    let component = "export function C({ n }) { return <b>{n}</b>; }";
    let test = format!(
        "{HEAD}describe('C', () => {{\n  const n = 2;\n  beforeEach(() => {{ render(<C n={{n}} />); }});\n  it('one', () => {{ expect(screen.getByText('9')).toBeTruthy(); }});\n  it('two', () => {{ expect(screen.getByText('2').textContent).toBe('2'); }});\n}});\n"
    );
    assert_eq!(run_file(component, &test, 7), Ok(false));
    assert_eq!(run_file(component, &test, 8), Ok(true));
}

#[test]
fn work_is_bounded() {
    let many = "const xs = [1,2,3,4,5,6,7,8,9,10];\nexport function C({ n }) { return <b>{xs.map((a) => xs.map((b) => xs.map((c) => xs.map((d) => a + b + c + d))))}{n}</b>; }";
    assert_eq!(
        run(
            many,
            "render(<C n={1} />);\nexpect(screen.getByText('1')).toBeTruthy();"
        ),
        Err("work limit")
    );
}

#[test]
fn an_attribute_under_another_name_is_not_read_as_absent() {
    let component = "export function C() { return <b data-testid='b' acceptCharset='utf-8' strokeWidth={2} href=''>x</b>; }";
    for (name, why) in [
        ("accept-charset", "attribute under another name"),
        ("stroke-width", "attribute under another name"),
        ("href", "attribute React leaves out"),
    ] {
        let body = format!(
            "render(<C />);\nexpect(screen.getByTestId('b').getAttribute('{name}')).toBeNull();"
        );
        assert_eq!(run(component, &body), Err(why), "{name}");
    }
    let body = "render(<C />);\nexpect(screen.getByTestId('b').getAttribute('id')).toBeNull();\nexpect((-0).toFixed(2)).toBe('0.00');";
    assert_eq!(run(component, body), Ok(true));
}

#[test]
fn a_failing_test_names_the_statement_that_fails() {
    let source = |file: &str, source: String| RunSource {
        file: PathBuf::from(file),
        source,
    };
    let component = source(
        "src/C.tsx",
        "export function C({ n }) { return <b>{n}</b>; }".to_string(),
    );
    for (body, lines) in [
        (
            "render(<C n={1} />);\nexpect(screen.getByText('1')).toBeTruthy();\nexpect(\n  screen.getByText('2'),\n).toBeInTheDocument();",
            (7, 9),
        ),
        (
            "render(<C n={1} />);\n{\n  screen.getByText('2');\n}",
            (7, 7),
        ),
    ] {
        let test = source(
            "src/C.test.tsx",
            format!("{HEAD}it('works', () => {{\n{body}\n}});\n"),
        );
        assert_eq!(
            run_test(&component, &test, 4, &Allocator::default()),
            Ok(TestAnswer::FailsAt(lines.0, lines.1)),
            "{body}"
        );
    }
}

#[test]
fn a_text_query_reads_the_value_of_an_input_button() {
    let component = "export function C({ n }) { return <form><input type=\"submit\" value={`Send ${n}`} /><input /></form>; }";
    for (text, passes) in [("Send 1", true), ("Send", false)] {
        let body = format!(
            "render(<C n={{1}} />);\nexpect(screen.queryByText('{text}')).toBeInTheDocument();"
        );
        assert_eq!(run(component, &body), Ok(passes), "{text}");
    }
}

/// A form whose parts are read by role, label, name and pattern.
const FORM: &str = r#"export function C({ n }: { n: number }) {
  return (
    <main>
      <h2>Order <em>two</em></h2>
      <p role="status">{n} items</p>
      <a href="/cart">Cart</a>
      <a>Not a link</a>
      <img src="a.png" alt="Logo" />
      <img src="b.png" alt="" />
      <label htmlFor="mail">E-mail</label>
      <input id="mail" type="email" />
      <label>Paid <input type="checkbox" disabled={n > 1} /></label>
      <button aria-label="Close dialog">x</button>
      <button disabled={n > 1}><span>Pay now</span></button>
    </main>
  );
}"#;

#[test]
fn roles_labels_names_and_patterns_answer_like_testing_library() {
    for (check, passes) in [
        (
            "expect(screen.getByRole('status')).toHaveTextContent('2 items');",
            true,
        ),
        (
            "expect(screen.getByRole('status')).toHaveTextContent(/^2 ITEMS$/i);",
            true,
        ),
        ("expect(screen.getByText(/items/)).toBeVisible();", true),
        ("expect(screen.getByText(/item$/)).toBeVisible();", false),
        (
            "expect(screen.getByRole('link', { name: 'Cart' })).toBeInTheDocument();",
            true,
        ),
        ("expect(screen.getAllByRole('link')).toHaveLength(1);", true),
        (
            "expect(screen.getByRole('img', { name: /logo/i })).toBeInTheDocument();",
            true,
        ),
        ("expect(screen.getAllByRole('img')).toHaveLength(2);", false),
        (
            "expect(screen.getByRole('textbox', { name: 'E-mail' })).toBeEnabled();",
            true,
        ),
        (
            "expect(screen.getByLabelText('Paid')).toBeDisabled();",
            true,
        ),
        (
            "expect(screen.getByRole('checkbox', { name: 'Paid' })).toBeEnabled();",
            false,
        ),
        (
            "expect(screen.getByRole('button', { name: 'x' })).toBeInTheDocument();",
            false,
        ),
        (
            "expect(screen.getByRole('button', { name: 'Close dialog' })).toBeEnabled();",
            true,
        ),
        (
            "expect(screen.getByRole('button', { name: 'Pay now' })).toBeDisabled();",
            true,
        ),
        (
            "expect(screen.queryByRole('heading', { name: 'Nope' })).toBeNull();",
            false,
        ),
    ] {
        let expected = match check.contains("'heading'") {
            true => Err("name from nested elements"),
            false => Ok(passes),
        };
        assert_eq!(
            run(FORM, &format!("render(<C n={{2}} />);\n{check}")),
            expected,
            "{check}"
        );
    }
}

/// The name an input gets from its label is more than the label's text: names
/// inside it count, blocks add spaces, and a button shows its own value.
#[test]
fn an_input_is_named_by_a_label_of_plain_text_only() {
    let nested = Err("name from nested elements");
    let own = Err("name of an input");
    let value = Err("name of an input button");
    for (label, input, name, named) in [
        ("<label htmlFor=\"m\">Mail</label>", "", "Mail", Ok(true)),
        (
            "<label htmlFor=\"m\"><b>Mail</b></label>",
            "",
            "Mail",
            Ok(true),
        ),
        ("<label>Mail <input /></label>", "none", "Mail", Ok(true)),
        (
            "<label><input /><span>Mail</span></label>",
            "none",
            "Mail",
            Ok(true),
        ),
        (
            "<label><span>Mail <input /></span></label>",
            "none",
            "Post",
            Ok(false),
        ),
        (
            "<label htmlFor=\"m\">Mail <span aria-label=\"required\">*</span></label>",
            "",
            "Mail *",
            nested,
        ),
        (
            "<label htmlFor=\"m\"><img alt=\"Mail\" /></label>",
            "",
            "Mail",
            nested,
        ),
        (
            "<label htmlFor=\"m\"><div>First</div><div>Name</div></label>",
            "",
            "First Name",
            nested,
        ),
        (
            "<label>First<input />Name</label>",
            "none",
            "FirstName",
            nested,
        ),
        (
            "<label htmlFor=\"m\">Mail <input type=\"hidden\" /></label>",
            "",
            "Mail",
            Err("control inside a label for another"),
        ),
        (
            "<label htmlFor=\"m\" aria-label=\"Mail\">Post</label>",
            "",
            "Post",
            own,
        ),
        (
            "<label htmlFor=\"m\" title=\"Mail\">Post</label>",
            "",
            "Post",
            own,
        ),
        (
            "<label htmlFor=\"m\">Send</label>",
            "type=\"submit\"",
            "Send",
            value,
        ),
    ] {
        let input = match input {
            "none" => String::new(),
            more => format!("<input id=\"m\" {more} />"),
        };
        let source = format!("export function C() {{\n  return <main>{label}{input}</main>;\n}}");
        let role = match input.contains("submit") {
            true => "button",
            false => "textbox",
        };
        let check =
            format!("expect(screen.getByRole('{role}', {{ name: '{name}' }})).toBeEnabled();");
        assert_eq!(
            run(&source, &format!("render(<C />);\n{check}")),
            named,
            "{source} {check}"
        );
    }
    // `getByLabelText` reads the text alone.
    let source = "export function C() {\n  return <main><label htmlFor=\"m\">Mail <span aria-label=\"required\">*</span></label><input id=\"m\" /></main>;\n}";
    let check = "render(<C />);\nexpect(screen.getByLabelText('Mail *')).toBeEnabled();";
    assert_eq!(run(source, check), Ok(true));
}

#[test]
fn text_that_react_keeps_off_the_page_stops_the_run() {
    for (part, answer) in [
        (
            "<noscript>Mail</noscript>",
            Err("element that is not on the page"),
        ),
        (
            "<title>Mail</title>",
            Err("element that is not on the page"),
        ),
        ("<svg><title>Mail</title></svg>", Ok(true)),
    ] {
        let source = format!("export function C() {{\n  return <main>{part}</main>;\n}}");
        let check = "render(<C />);\nexpect(screen.getByText('Mail')).toBeInTheDocument();";
        assert_eq!(run(&source, check), answer, "{part}");
    }
}

#[test]
fn a_label_leads_to_the_control_the_page_gives_it() {
    let another = Err("control inside a label for another");
    for (part, count, answer) in [
        (
            "<label htmlFor=\"m\">Mail <input id=\"m\" /></label>",
            1,
            Ok(true),
        ),
        (
            "<label htmlFor=\"m\">Mail</label><input id=\"m\" type=\"hidden\" />",
            0,
            Ok(true),
        ),
        (
            "<label htmlFor=\"z\">Mail <input /></label><input id=\"z\" />",
            2,
            another,
        ),
        ("<label htmlFor=\"z\">Mail <input /></label>", 0, another),
        (
            "<label>Mail<output>a</output><input /></label>",
            1,
            Err("control inside a label"),
        ),
        (
            "<label htmlFor=\"m\">Mail</label><input id=\"m\" /><input id=\"m\" />",
            1,
            Err("id used twice"),
        ),
    ] {
        let source = format!("export function C() {{\n  return <main>{part}</main>;\n}}");
        let check = format!(
            "render(<C />);\nexpect(screen.queryAllByLabelText('Mail')).toHaveLength({count});"
        );
        assert_eq!(run(&source, &check), answer, "{part}");
    }
}

#[test]
fn a_label_or_a_role_may_name_a_button_or_heading_another_way() {
    let labelled = Err("name of a button with a label");
    for (part, role, answer) in [
        (
            "<label>Help <button>B</button></label>",
            "button",
            Err("control inside a label"),
        ),
        (
            "<label htmlFor=\"b\">Help</label><button id=\"b\">B</button>",
            "button",
            labelled,
        ),
        (
            "<label htmlFor=\"c\">Help</label><button id=\"b\">B</button>",
            "button",
            Ok(false),
        ),
        (
            "<h2 role=\"alert\">B</h2>",
            "alert",
            Err("name of an element with this role"),
        ),
        ("<button role=\"tab\">B</button>", "tab", Ok(false)),
    ] {
        let source = format!("export function C() {{\n  return <main>{part}</main>;\n}}");
        let check = format!(
            "render(<C />);\nexpect(screen.queryAllByRole('{role}', {{ name: 'B' }})).toHaveLength(0);"
        );
        assert_eq!(run(&source, &check), answer, "{part}");
    }
}
