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
    run_project(
        &[("src/C.tsx", component), ("src/C.test.tsx", test)],
        &[],
        &[],
        line,
    )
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
            "import { useId } from 'react';\nexport function C({ n }) { const v = useId(); return <b>{v}</b>; }",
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
        ("render(<C n={1} />, { hydrate: true });", "render options"),
        (
            "render(<C n={1} />);\nexpect(screen.getByText('1')).toMatchSnapshot();",
            "matcher",
        ),
        (
            "render(<C n={1} />);\nscreen.getByText('1').textContent = '2';",
            "write to a member",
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
    for (pattern, why) in [
        ("/a.c/", "regular expression syntax"),
        ("/a$b/", "regular expression syntax"),
        ("/(?:)/", "regular expression syntax"),
        ("/1/g", "regular expression flags"),
    ] {
        let body =
            format!("render(<C n={{1}} />);\nexpect(screen.getByText({pattern})).toBeTruthy();");
        assert_eq!(run(plain, &body), Err(why), "{pattern}");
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
    // The test renders the mock, which shows nothing.
    let mocked = "vi.mock('./C', () => ({ C: () => null }));";
    assert_eq!(run_file(component, &test(mocked), 5), Ok(false));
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
    // The file shares `S`, and the test file takes it.
    assert_eq!(run(&shared, HEAD, ""), Ok(true));
    assert_eq!(run(&shared, &head, ""), Ok(true));
    let write = "it('a', () => { S.n = 50; });\n";
    assert_eq!(run(&shared, &head, write), unknown);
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
        "window.s = S; window.s.n = 50;",
        "[S].reduce((out, one) => { out.n = 50; return one; }, {});",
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
    // Each file that it can reach is read, whatever name it goes by there.
    let quiet = "export const Kid = ({ o }) => <i>{o.n}</i>;\nexport const useKid = (o) => o.n;";
    let writes = "export const Kid = ({ o }) => { o.n = 50; return null; };\nexport const useKid = (o) => { o.n = 50; };";
    let next = "import { put } from './put';\nexport const Kid = put;\nexport const useKid = put;";
    for use_it in [
        "const D = () => <Kid o={S} />;",
        "const D = ({ o = S }) => <Kid {...o} />;",
        "const D = () => { const o = S; useKid(o); return null; };",
        "const Same = Kid; const D = () => <Same o={S} />;",
        "import { cloneElement } from 'react'; const D = () => cloneElement(<Kid />, { o: S });",
    ] {
        let component = format!("import {{ Kid, useKid }} from './kid';\n{own}\n{use_it}");
        let file = format!("{HEAD}{test}");
        let run = |kid: &str| {
            let files = [
                ("src/C.tsx", component.as_str()),
                ("src/C.test.tsx", file.as_str()),
                ("src/kid.tsx", kid),
                ("src/put.ts", "export const put = (o) => { o.n = 50; };"),
            ];
            let links = [
                ("src/C.tsx", "./kid", "src/kid.tsx"),
                ("src/kid.tsx", "./put", "src/put.ts"),
            ];
            run_project(&files, &[], &links, 4)
        };
        assert_eq!(run(quiet), Ok(true), "{use_it}");
        assert_eq!(run(writes), unknown, "{use_it}");
        assert_eq!(run(next), unknown, "{use_it}");
    }
    // Writes to values made on the spot change nothing else.
    for write in [
        "const out = []; out.push(1);",
        "const box = useRef(null); box.current = 1;",
        "[3, 1].sort();",
        "const less = (n) => n - S.n; [3, 1].map((n) => less(n) + S.n).join(', '); less(S);",
        "document.title = 'x';",
        "process.env.MODE = 'x';",
        "[1].reduce((out, n) => { out[n] = n; return out; }, {});",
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
            run_test(
                &component,
                &test,
                4,
                &Project::default(),
                &Allocator::default()
            ),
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

/// Runs `body` after `component` with the user-event and event imports.
fn run_events(component: &str, body: &str) -> Result<bool, &'static str> {
    let head = "import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';\nimport userEvent from '@testing-library/user-event';\nimport { expect, it, vi } from 'vitest';\nimport { C } from './C';\n";
    run_file(
        component,
        &format!("{head}it('works', async () => {{\n{body}\n}});\n"),
        5,
    )
}

#[test]
fn events_and_hooks_answer_like_react() {
    let counter = "import { useEffect, useState } from 'react';\nexport function C({ onDone }) {\n  const [n, setN] = useState(0);\n  const [name, setName] = useState('');\n  useEffect(() => { if (n === 2) onDone(n); }, [n]);\n  return <div><button onClick={() => { setN(n + 1); setN((held) => held + 1); }}>Go</button><input aria-label=\"Name\" value={name} onChange={(e) => setName(e.target.value)} /><p>{n}:{name}</p></div>;\n}";
    for (body, expected) in [
        (
            "render(<C onDone={() => {}} />);\nfireEvent.click(screen.getByText('Go'));\nexpect(screen.getByText('2:')).toBeVisible();",
            Ok(true),
        ),
        (
            "const done = vi.fn();\nrender(<C onDone={done} />);\nexpect(done).not.toHaveBeenCalled();\nawait userEvent.click(screen.getByRole('button'));\nexpect(done).toHaveBeenCalledWith(2);",
            Ok(true),
        ),
        (
            "render(<C onDone={() => {}} />);\nawait userEvent.type(screen.getByLabelText('Name'), 'Al');\nexpect(screen.getByLabelText('Name')).toHaveValue('Al');\nexpect(screen.getByText('0:A')).toBeVisible();",
            Ok(false),
        ),
        (
            "render(<C onDone={() => {}} />);\nuserEvent.click(screen.getByText('Go'));\nexpect(screen.getByText('0:')).toBeVisible();",
            Err("user action not awaited"),
        ),
        (
            "render(<C onDone={() => {}} />);\nact(() => { fireEvent.click(screen.getByText('Go')); });\nexpect(screen.getByText('2:')).toBeVisible();",
            Err("event inside act"),
        ),
    ] {
        assert_eq!(run_events(counter, body), expected, "{body}");
    }
}

#[test]
fn a_hook_called_by_the_test_updates_inside_act_only() {
    let hook = "import { useState } from 'react';\nexport function C(start) {\n  const [n, setN] = useState(start);\n  return { n, up: () => setN(n + 1) };\n}";
    let test = |step: &str| {
        run_events(
            hook,
            &format!(
                "const {{ result }} = renderHook(() => C(3));\n{step}\nexpect(result.current.n).toBe(4);"
            ),
        )
    };
    assert_eq!(test("act(() => result.current.up());"), Ok(true));
    assert_eq!(
        test("act(() => { result.current.up(); result.current.up(); });"),
        Ok(true)
    );
    assert_eq!(
        test("result.current.up();"),
        Err("state update outside act")
    );
}

/// How often React renders is not known, so a test that counts it stops the
/// run. A variable of the component itself is not such a count.
#[test]
fn a_write_from_a_render_to_a_variable_outside_it_stops_the_run() {
    let hook = "export function C(n) {\n  let label = 'few';\n  if (n > 2) { label = 'many'; }\n  return { label };\n}";
    assert_eq!(
        run_events(
            hook,
            "const { result } = renderHook(() => C(3));\nexpect(result.current.label).toBe('many');"
        ),
        Ok(true)
    );
    assert_eq!(
        run_events(
            hook,
            "let renders = 0;\nrenderHook(() => { renders++; return C(3); });\nexpect(renders).toBe(1);"
        ),
        Err("write that counts renders")
    );
}

/// The test file's answer when the project holds `files`, with `links` naming
/// the file each import of another file resolves to.
fn run_project(
    files: &[(&str, &str)],
    setup: &[&str],
    links: &[(&str, &str, &str)],
    line: usize,
) -> Result<bool, &'static str> {
    let given = |(file, source): &(&str, &str)| RunSource {
        file: PathBuf::from(file),
        source: source.to_string(),
    };
    let [component, test, others @ ..] = files else {
        return Err("no component and test");
    };
    let (component, test) = (given(component), given(test));
    let project = Project {
        files: others.iter().map(given).collect(),
        setup: setup.iter().map(PathBuf::from).collect(),
        links: links
            .iter()
            .map(|(importer, from, file)| {
                let file = (!file.is_empty()).then(|| PathBuf::from(file));
                ((PathBuf::from(importer), from.to_string()), file)
            })
            .collect(),
    };
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            run_test(&component, &test, line, &project, &Allocator::default())
                .map(|answer| answer == TestAnswer::Passes)
                .map_err(|(why, _)| why)
        })
        .map_err(|_error| "no thread")?
        .join()
        .unwrap_or(Err("panicked"))
}

const ORDERS: &str = r#"import classNames from 'classnames';
import { useTranslation } from 'i18n';
import Row from './Row';
import useOrders from '../api/orders';
export function C({ dense }) {
  const { t } = useTranslation();
  const { data, error } = useOrders();
  if (error) return <p>{t('orders.error')}</p>;
  const rows = [];
  for (const order of data) rows.push(<Row key={order.id} {...order} />);
  return <ul className={classNames('orders', { dense })}>{rows}</ul>;
}"#;
const ROW: &str = "const Row = ({ name, children, ...rest }) => <li {...rest}>{name}{children}</li>;\nRow.displayName = 'Row';\nexport default Row;\n";
const SETUP: &str = "import { vi } from 'vitest';\nvi.mock('i18n', () => ({ useTranslation: () => ({ t: (key) => key }) }));\n";

fn orders(component: &str, setup: &str, head: &str, body: &str) -> Result<bool, &'static str> {
    let test = format!(
        "import {{ render, screen }} from '@testing-library/react';\nimport {{ beforeEach, expect, it, vi }} from 'vitest';\nimport {{ C }} from './C';\n{head}\nit('shows orders', () => {{\n{body}\n}});\n"
    );
    let line = test
        .lines()
        .position(|line| line.starts_with("it("))
        .map_or(0, |at| at + 1);
    run_project(
        &[
            ("src/C.tsx", component),
            ("src/C.test.tsx", &test),
            ("src/Row.tsx", ROW),
            ("setup.ts", setup),
            (
                "src/prime.ts",
                "import useOrders from '../api/orders';\nexport const prime = () => useOrders.mockReturnValue({ data: [] });",
            ),
            (
                "api/orders.ts",
                "export default function useOrders() { return { data: [] }; }",
            ),
        ],
        &["setup.ts"],
        &[
            ("src/C.tsx", "./Row", "src/Row.tsx"),
            ("src/C.tsx", "../api/orders", "api/orders.ts"),
            ("src/C.test.tsx", "../api/orders", "api/orders.ts"),
            ("src/C.test.tsx", "./prime", "src/prime.ts"),
            ("src/prime.ts", "../api/orders", "api/orders.ts"),
            ("src/C.tsx", "i18n", ""),
            ("setup.ts", "i18n", ""),
        ],
        line,
    )
}

const MOCKED: &str = "const { useOrders } = vi.hoisted(() => ({ useOrders: vi.fn() }));\nvi.mock('../api/orders', () => ({ default: useOrders }));\nbeforeEach(() => { vi.clearAllMocks(); });";
const TWO: &str = "useOrders.mockReturnValue({ data: [{ id: 1, name: 'Tea' }, { id: 2, name: 'Milk' }] });\nconst { container } = render(<C dense />);\n";

#[test]
fn a_component_is_followed_through_files_and_mocked_modules() {
    let body = format!(
        "{TWO}expect(container.querySelectorAll('li')).toHaveLength(2);\nexpect(screen.getByText('Milk')).toBeInTheDocument();\nexpect(container.querySelector('.dense')).toHaveClass('orders');"
    );
    assert_eq!(orders(ORDERS, SETUP, MOCKED, &body), Ok(true));
    let failing = "useOrders.mockReturnValue({ error: 1 });\nrender(<C />);\nexpect(screen.getByText('orders.error')).toBeInTheDocument();";
    assert_eq!(orders(ORDERS, SETUP, MOCKED, failing), Ok(true));
    let changed = ORDERS.replace("orders.error", "orders.failed");
    assert_eq!(orders(&changed, SETUP, MOCKED, failing), Ok(false));
    // The component's name is part of the name the test destructures.
    let named = MOCKED.replace("useOrders", "useC");
    let body = "useC.mockReturnValue({ error: 1 });\nrender(<C />);\nexpect(screen.getByText('orders.error')).toBeInTheDocument();";
    assert_eq!(orders(ORDERS, SETUP, &named, body), Ok(true));
    // Without the mock the component reads the project's own file.
    let empty = "const { container } = render(<C />);\nexpect(container.querySelectorAll('li')).toHaveLength(0);";
    assert_eq!(orders(ORDERS, SETUP, "", empty), Ok(true));
}

#[test]
fn a_mock_that_cannot_be_worked_out_stops_the_run() {
    let shown = format!("{TWO}expect(screen.getByText('Milk')).toBeInTheDocument();");
    assert_eq!(orders(ORDERS, SETUP, MOCKED, &shown), Ok(true));
    // Another test of the file may have left its result behind.
    let left = "render(<C />);\nexpect(screen.getByText('Milk')).toBeInTheDocument();";
    let earlier = format!(
        "{MOCKED}\ntest('earlier', () => {{ useOrders.mockReturnValue({{ data: [] }}); }});"
    );
    assert_eq!(
        orders(ORDERS, SETUP, &earlier, left),
        Err("mock result set by another test")
    );
    // `clearAllMocks` keeps a queued result, and a helper may set one.
    let queued = format!(
        "{MOCKED}\ntest('earlier', () => {{ useOrders.mockReturnValueOnce({{ data: [] }}); }});"
    );
    assert_eq!(
        orders(ORDERS, SETUP, &queued, &shown),
        Err("mock result used once")
    );
    let helped =
        format!("import {{ prime }} from './prime';\n{MOCKED}\ntest('earlier', () => prime());");
    assert_eq!(
        orders(ORDERS, SETUP, &helped, &shown),
        Err("mock result set by another file")
    );
    // React may render more often than the run does.
    let counted = format!("{TWO}expect(useOrders).toHaveBeenCalledTimes(1);");
    assert_eq!(
        orders(ORDERS, SETUP, MOCKED, &counted),
        Err("number of renders")
    );
    for (setup, head, why) in [
        ("", MOCKED, "package import"),
        (SETUP, "vi.mock('../api/orders');", "automatic module mock"),
        (
            SETUP,
            "vi.mock('../api/orders', () => ({ orders: vi.fn() }));",
            "export missing from a mock",
        ),
        (
            SETUP,
            "vi.mock('react/jsx-runtime', () => ({}));",
            "mock of the test runtime",
        ),
        (
            SETUP,
            "beforeEach(() => { vi.mock('../api/orders', () => ({ default: vi.fn() })); });",
            "module mock inside a function",
        ),
    ] {
        let body = "render(<C />);\nexpect(screen.getByText('Milk')).toBeInTheDocument();";
        assert_eq!(orders(ORDERS, setup, head, body), Err(why), "{head}");
    }
}

#[test]
fn context_wrappers_and_number_matchers_are_read() {
    let component = "import { createContext, memo, useContext } from 'react';\nconst Unit = createContext('g');\nexport const C = memo(({ n }) => <b data-testid='b'>{n} {useContext(Unit)}</b>);\nexport const Kilo = ({ children }) => <Unit.Provider value='kg'>{children}</Unit.Provider>;";
    let test = |options: &str, unit: &str| {
        format!(
            "import {{ render, screen }} from '@testing-library/react';\nimport {{ expect, it }} from 'vitest';\nimport {{ C, Kilo }} from './C';\nit('works', () => {{\nrender(<C n={{2}} />{options});\nexpect(screen.getAllByTestId('b').length).toBeGreaterThan(0);\nexpect(screen.getByTestId('b')).toHaveTextContent('2 {unit}');\n}});\n"
        )
    };
    assert_eq!(run_file(component, &test("", "g"), 4), Ok(true));
    assert_eq!(
        run_file(component, &test(", { wrapper: Kilo }", "kg"), 4),
        Ok(true)
    );
    assert_eq!(
        run_file(component, &test(", { wrapper: Kilo }", "g"), 4),
        // `2 kg` does not hold `2 g`.
        Ok(false)
    );
    assert_eq!(
        run_file(component, &test(", { hydrate: true }", "g"), 4),
        Err("render options")
    );
}

/// Each expression of `C` and the text React renders for it.
#[test]
fn sets_and_maps_hold_what_javascript_holds() {
    for (made, shown) in [
        ("new Set([1, 1, 2]).size", "2"),
        ("[...new Set(['b', 'a', 'b'])].join('-')", "b-a"),
        ("Array.from(new Set([3, 1])).join('-')", "3-1"),
        ("String(new Set([NaN]).has(NaN))", "true"),
        ("String(new Set([0]).has(-0))", "true"),
        ("String(new Set().add('x').has('x'))", "true"),
        ("String(new Set(['x']).delete('y'))", "false"),
        ("new Map([['a', 1], ['b', 2], ['a', 3]]).get('a')", "3"),
        (
            "[...new Map([['a', 1], ['b', 2], ['a', 3]])].map(([k, v]) => k + v).join()",
            "a3,b2",
        ),
        ("new Map().set('k', 'v').get('k')", "v"),
        ("String(new Map([['a', 1]]).get('b'))", "undefined"),
        ("typeof new Map()", "object"),
    ] {
        let component = format!("export function C() {{\n  return <i>{{{made}}}</i>;\n}}");
        let body = |text: &str| {
            format!(
                "const {{ container }} = render(<C />);\nexpect(container.textContent).toBe('{text}');"
            )
        };
        assert_eq!(run(&component, &body(shown)), Ok(true), "{made}");
        assert_eq!(run(&component, &body("?")), Ok(false), "{made}");
    }
    for (made, stop) in [
        ("new WeakMap().size", "unresolved name"),
        ("new Date(0).getTime()", "unresolved name"),
        ("new Set('aab').size", "entries of a collection"),
        ("[...new Set([1]).values()].length", "collection member"),
        ("new Set([1]).length", "collection member"),
    ] {
        let component = format!("export function C() {{\n  return <i>{{{made}}}</i>;\n}}");
        let result = run(&component, "render(<C />);\nexpect(1).toBe(1);");
        assert_eq!(result, Err(stop), "{made}");
    }
}

/// `log` lives as long as the file, so another test may have changed it.
#[test]
fn a_set_or_map_that_outlives_a_test_is_known_only_when_nothing_changes_it() {
    let changed = Err("object that other code may change");
    for (made, used, answer) in [
        ("new Set(['a'])", "{log.size}", Ok(true)),
        ("new Map([['a', 1]])", "{log.get('a')}", Ok(true)),
        ("new Set()", "{log.add('a').size}", changed),
        ("new Map()", "{log.set('a', 1).size}", changed),
        ("new Set(['a'])", "{log.size}{fill(log)}", changed),
    ] {
        let component = format!(
            "const log = {made};\nconst fill = (one) => {{ one.clear(); return null; }};\nexport function C() {{\n  return <i>{used}</i>;\n}}"
        );
        let component = match used.contains("fill") {
            true => component,
            false => component.replace("one.clear(); ", ""),
        };
        let check =
            "const { container } = render(<C />);\nexpect(container.textContent).toBe('1');";
        assert_eq!(run(&component, check), answer, "{made} {used}");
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
fn a_label_outside_the_searched_part_still_counts() {
    for part in [
        "<label htmlFor=\"m\">Mail</label><p data-testid=\"b\"><input id=\"m\" /></p>",
        "<label data-testid=\"b\">Mail <input /></label>",
    ] {
        for query in ["LabelText('Mail')", "Role('textbox', { name: 'Mail' })"] {
            let source = format!("export function C() {{\n  return <main>{part}</main>;\n}}");
            let test = format!(
                "import {{ render, screen, within }} from '@testing-library/react';\nimport {{ expect, it }} from 'vitest';\nimport {{ C }} from './C';\nit('works', () => {{\nrender(<C />);\nexpect(within(screen.getByTestId('b')).queryBy{query}).toBeNull();\n}});\n"
            );
            assert_eq!(run_file(&source, &test, 4), Ok(false), "{part} {query}");
        }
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
