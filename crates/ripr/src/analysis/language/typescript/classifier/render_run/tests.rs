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
        ("render(<C n={1} />, { wrapper: C });", "library call"),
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
    ] {
        assert_eq!(run_file(component, &test(setup), 5), Ok(true), "{setup}");
    }
    for setup in [
        "vi.mock('./C', () => ({ C: () => null }));",
        "vi.spyOn(Math, 'round');",
        "beforeEach(() => { document.body.innerHTML = ''; });",
        "install();",
        "import './patch';",
        "describe('x', () => { patch(); });",
        "describe.skip('x', () => { const made = patch(); });",
    ] {
        assert!(run_file(component, &test(setup), 5).is_err(), "{setup}");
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
