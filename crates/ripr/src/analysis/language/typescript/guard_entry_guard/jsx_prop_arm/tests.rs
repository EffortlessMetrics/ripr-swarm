use super::*;

const BTN: &str = "export const Btn = ({ loading }: { loading?: boolean }) => (\n  <button>{loading ? 'busy' : 'go'}</button>\n);";
const NEW: &str = "  <button>{loading ? 'busy' : 'go'}</button>";
const OLD: &str = "  <button>{loading ? 'wait' : 'go'}</button>";

fn tsx() -> SourceType {
    SourceType::tsx()
}

fn arm(owner: &str, new: &str, old: &str) -> Option<PropArm> {
    changed_prop_arm(owner, new, old, tsx())
}

fn values(body: &str) -> Option<Vec<Lit>> {
    rendered_prop_values(body, &["Btn"], &["render"], "loading", tsx())
        .map(|renders| renders.into_iter().map(|(_, value)| value).collect())
}

#[test]
fn reads_the_changed_consequent_of_a_prop_ternary() -> Result<(), &'static str> {
    let arm = arm(BTN, NEW, OLD).ok_or("one-arm JSX ternary edit over a destructured prop")?;
    assert_eq!(arm.prop, "loading");
    assert_eq!(arm.display(), "loading");
    assert!(
        arm.excluded_by(&Lit::Undef),
        "an absent prop leaves the consequent untaken"
    );
    assert!(arm.excluded_by(&Lit::Bool(false)));
    assert!(
        !arm.excluded_by(&Lit::Bool(true)),
        "`loading` selects the changed arm"
    );
    assert!(
        !arm.excluded_by(&Lit::Str("false".to_string())),
        "a non-empty string is truthy"
    );
    Ok(())
}

#[test]
fn reads_the_changed_alternate_and_a_negated_condition() -> Result<(), &'static str> {
    // The owner is the new source, so it holds the new line.
    let edited = BTN.replace("'busy' : 'go'", "'wait' : 'stop'");
    let alternate = arm(
        &edited,
        "  <button>{loading ? 'wait' : 'stop'}</button>",
        "  <button>{loading ? 'wait' : 'go'}</button>",
    )
    .ok_or("alternate edit")?;
    assert_eq!(alternate.display(), "!(loading)");
    assert!(alternate.excluded_by(&Lit::Bool(true)));
    assert!(!alternate.excluded_by(&Lit::Undef));
    let owner = BTN.replace("{loading ?", "{!loading ?");
    let negated = arm(
        &owner,
        "  <button>{!loading ? 'busy' : 'go'}</button>",
        "  <button>{!loading ? 'wait' : 'go'}</button>",
    )
    .ok_or("negated condition")?;
    assert_eq!(negated.display(), "!loading");
    assert!(negated.excluded_by(&Lit::Bool(true)));
    assert!(!negated.excluded_by(&Lit::Undef));
    Ok(())
}

#[test]
fn spaces_inside_a_literal_are_part_of_the_arm() {
    // Both arms change: `'a b'` -> `'ab'` is a real edit to the falsy arm.
    let owner = BTN.replace("'busy' : 'go'", "'busy' : 'ab'");
    assert_eq!(
        arm(
            &owner,
            "  <button>{loading ? 'busy' : 'ab'}</button>",
            "  <button>{loading ? 'wait' : 'a b'}</button>",
        ),
        None,
        "a space removed inside the other arm's string is an edit to that arm"
    );
    // Spaces between tokens are not an edit.
    assert!(
        arm(
            BTN,
            NEW,
            "  <button>{ loading  ?  'wait'  :  'go' }</button>"
        )
        .is_some(),
        "token spacing is not a second edit"
    );
    // JSX text keeps its spaces.
    let text_owner = BTN.replace("<button>{", "<button>Go now{");
    assert_eq!(
        arm(
            &text_owner,
            "  <button>Go now{loading ? 'busy' : 'go'}</button>",
            "  <button>Gonow{loading ? 'wait' : 'go'}</button>",
        ),
        None,
        "a change to JSX text outside the ternary is another edit"
    );
}

#[test]
fn refuses_a_defaulted_renamed_or_reused_prop() {
    let defaulted = BTN.replace("({ loading }", "({ loading = true }");
    assert_eq!(
        arm(&defaulted, NEW, OLD),
        None,
        "a default changes the absent value"
    );
    let children = "export const Box = ({ children }: { children?: string }) => (\n  <div>{children ? 'busy' : 'go'}</div>\n);";
    assert_eq!(
        arm(
            children,
            "  <div>{children ? 'busy' : 'go'}</div>",
            "  <div>{children ? 'wait' : 'go'}</div>",
        ),
        None,
        "`children` comes from the element body, not an attribute"
    );
    // #18821: React keeps `key` (and `ref` before React 19) out of props, so
    // `<Owner key="x" />` must not make a `{key ? ...}` ternary readable.
    for (reserved, line_new, line_old) in [
        (
            "key",
            "  <span>{key ? 'a' : 'b'}</span>",
            "  <span>{key ? 'wait' : 'b'}</span>",
        ),
        (
            "ref",
            "  <span>{ref ? 'a' : 'b'}</span>",
            "  <span>{ref ? 'wait' : 'b'}</span>",
        ),
    ] {
        let owner = format!(
            "export const Owner = ({{ {reserved} }}: {{ {reserved}?: string }}) => (\n{line_new}\n);"
        );
        assert_eq!(
            arm(&owner, line_new, line_old),
            None,
            format!("`{reserved}` is kept by React, not passed as a destructured prop")
        );
    }
    let renamed = BTN.replace("({ loading }", "({ busy: loading }");
    assert_eq!(arm(&renamed, NEW, OLD), None, "a rename is not read");
    let whole_default = BTN.replace(
        "{ loading?: boolean })",
        "{ loading?: boolean } = { loading: true })",
    );
    assert_eq!(
        arm(&whole_default, NEW, OLD),
        None,
        "a whole-parameter default is refused"
    );
    let reused = "export function Btn({ loading }: Props) {\n  const shown = !loading;\n  return <button>{loading ? 'busy' : 'go'}</button>;\n}";
    assert_eq!(
        arm(
            reused,
            "  return <button>{loading ? 'busy' : 'go'}</button>;",
            "  return <button>{loading ? 'wait' : 'go'}</button>;",
        ),
        None,
        "a second use of the prop may rebind or shadow it"
    );
    let two_params = BTN.replace(
        "({ loading }: { loading?: boolean })",
        "({ loading }: P, ref: R)",
    );
    assert_eq!(arm(&two_params, NEW, OLD), None);
}

#[test]
fn reserved_jsx_attributes_do_not_feed_an_unrelated_destructured_prop() {
    assert_eq!(
        values("() => render(<Btn loading />)"),
        Some(vec![Lit::Bool(true)]),
        "ordinary literal props still read"
    );
    assert_eq!(
        values("() => render(<Btn key=\"x\" />)"),
        Some(vec![Lit::Undef]),
        "a `key` attribute does not populate another destructured prop"
    );
}

#[test]
fn refuses_an_edit_outside_one_arm_or_an_unreadable_condition() {
    // Each owner is the new source, so it holds the new line: the refusal
    // is the edit's shape, not a line missing from the owner.
    let both = BTN.replace("'busy' : 'go'", "'busy' : 'stop'");
    assert_eq!(
        arm(&both, "  <button>{loading ? 'busy' : 'stop'}</button>", OLD),
        None,
        "both arms changed"
    );
    let span = BTN.replace("button>", "span>");
    assert_eq!(
        arm(&span, "  <span>{loading ? 'busy' : 'go'}</span>", OLD),
        None,
        "text outside the ternary changed"
    );
    assert_eq!(
        arm(BTN, "  <button>{loading ? 'busy' : 'stop'}</button>", OLD),
        None,
        "a changed line the owner does not hold"
    );
    let member = BTN.replace("{loading ?", "{props.loading ?");
    assert_eq!(
        arm(
            &member,
            "  <button>{props.loading ? 'busy' : 'go'}</button>",
            "  <button>{props.loading ? 'wait' : 'go'}</button>",
        ),
        None
    );
}

#[test]
fn reads_literal_attributes_and_an_absent_prop() {
    assert_eq!(
        values("test('t', () => { expect(render(<Btn />).container.textContent).toBe('go'); })"),
        Some(vec![Lit::Undef])
    );
    assert_eq!(
        values("() => { render(<Btn loading />); render(<Btn loading={false} id=\"x\" />); }"),
        Some(vec![Lit::Bool(true), Lit::Bool(false)])
    );
    assert_eq!(
        values("() => render(<Btn loading=\"\" />)"),
        Some(vec![Lit::Str(String::new())])
    );
}

#[test]
fn refuses_spread_non_literal_repeated_or_non_jsx_references() {
    assert_eq!(
        values("() => render(<Btn {...props} />)"),
        None,
        "spread props"
    );
    assert_eq!(
        values("() => render(<Btn loading={flag} />)"),
        None,
        "non-literal value"
    );
    assert_eq!(
        values("() => render(<Btn loading loading={false} />)"),
        None,
        "repeated prop"
    );
    assert_eq!(
        values("() => render(Btn({ loading: true }))"),
        None,
        "a direct call"
    );
    assert_eq!(
        values("() => { const C = Btn; render(<C loading />); }"),
        None,
        "an alias"
    );
    assert_eq!(
        values("() => render(cloneElement(<Btn />, { loading: true }))"),
        None,
        "props injected without naming the owner"
    );
}

#[test]
fn a_default_string_holding_a_comma_does_not_hide_the_prop() {
    // The comma inside the default's string splits nothing: the pattern
    // binds `caption` with a default and `loading` plainly.
    let owner = "export const Btn = ({ caption = 'x, loading', loading }: P) => (\n  <button>{loading ? 'busy' : 'go'}</button>\n);";
    assert!(arm(owner, NEW, OLD).is_some());
    // The prop named only inside the default's string is not bound.
    let only_in_string = "export const Btn = ({ caption = 'x, loading' }: P) => (\n  <button>{loading ? 'busy' : 'go'}</button>\n);";
    assert_eq!(arm(only_in_string, NEW, OLD), None);
}

#[test]
fn a_line_inside_a_template_literal_is_not_jsx() {
    let owner = "export const Btn = ({ loading }: P) => html`\n  <button>{loading ? 'busy' : 'go'}</button>\n`;";
    assert_eq!(arm(owner, NEW, OLD), None);
}

#[test]
fn a_line_that_occurs_twice_in_the_owner_is_refused() {
    let owner = "export const Btn = ({ loading }: P) => (\n  <div>\n  <button>{loading ? 'busy' : 'go'}</button>\n  <button>{loading ? 'busy' : 'go'}</button>\n  </div>\n);";
    assert_eq!(arm(owner, NEW, OLD), None);
}

#[test]
fn an_element_read_for_its_type_is_refused() {
    assert_eq!(
        values("() => { const C = (<Btn />).type; render(<C loading />); }"),
        None,
        "member read"
    );
    assert_eq!(
        values("() => { const el = <Btn />; const C = el['type']; render(<C loading />); }"),
        None,
        "string-keyed read"
    );
    // Calling the element's type renders the owner with other props.
    assert_eq!(
        values("() => render((<Btn /> as any).type({ loading: true }))"),
        None,
        "a call of the element's type"
    );
    assert_eq!(
        values("() => { const el = <Btn />; render(el.type({ loading: true })); }"),
        None,
        "a call of a bound element's type"
    );
    assert_eq!(
        values("() => { const user = <Btn />; render(user.type({ loading: true })); }"),
        None,
        "a receiver not bound by userEvent.setup()"
    );
    assert_eq!(
        values(
            "() => { const { userEvent } = { userEvent: <Btn /> as any }; render(userEvent.type({ loading: true })); }"
        ),
        None,
        "a destructured userEvent holding an element"
    );
    assert_eq!(
        values("() => { const C = (<Btn /> as any)['ty' + 'pe']; render(<C loading />); }"),
        None,
        "a computed key read"
    );
    // A user-event call beside a direct render reads on: no element escapes
    // the render call.
    assert_eq!(
        values("() => { const user = userEvent.setup(); render(<Btn />); user.type(box, 'x'); }"),
        Some(vec![Lit::Undef])
    );
}

#[test]
fn reads_only_an_element_that_is_the_whole_render_argument() {
    assert_eq!(values("() => render(<Btn />)"), Some(vec![Lit::Undef]));
    for (body, why) in [
        ("() => customRender(<Btn />)", "another callee"),
        ("() => harness.render(<Btn />)", "a member callee"),
        ("() => render(<Btn />, { wrapper: W })", "a second argument"),
        ("() => render(<Btn>hi</Btn>)", "children"),
        ("() => render(<div><Btn /></div>)", "a nested element"),
        (
            "() => { const el = <Btn />; render(el); }",
            "a bound element",
        ),
    ] {
        assert_eq!(values(body), None, "{why}");
    }
    // An aliased import of `render` reads under its local name.
    assert_eq!(
        rendered_prop_values("() => r(<Btn />)", &["Btn"], &["r"], "loading", tsx())
            .map(|renders| renders.len()),
        Some(1)
    );
}

#[test]
fn an_element_selecting_the_arm_vetoes_in_either_order() -> Result<(), &'static str> {
    let arm = arm(BTN, NEW, OLD).ok_or("arm")?;
    for body in [
        "() => { render(<Btn />); render(<Btn loading />); }",
        "() => { render(<Btn loading />); render(<Btn />); }",
    ] {
        assert_eq!(
            renders_leaving_arm_untaken(body, &["Btn"], &["render"], &arm, tsx()),
            None,
            "{body}"
        );
    }
    assert!(
        renders_leaving_arm_untaken("() => render(<Btn />)", &["Btn"], &["render"], &arm, tsx())
            .is_some()
    );
    Ok(())
}

#[test]
fn an_escape_or_type_argument_in_the_owner_is_refused() {
    // An escape spells the prop the count cannot see.
    let escaped = "export const Btn = ({ loading }: P) => {\n  load\\u0069ng = true;\n  return (\n  <button>{loading ? 'busy' : 'go'}</button>\n  );\n};";
    assert_eq!(arm(escaped, NEW, OLD), None, "an escaped write");
    let plain = escaped.replace("  load\\u0069ng = true;\n", "");
    assert!(arm(&plain, NEW, OLD).is_some(), "the same owner without it");
    // A type argument's commas are not pattern items.
    let typed = "export const Btn = ({ caption = make<string, loading, boolean>() }: P) => (\n  <button>{loading ? 'busy' : 'go'}</button>\n);";
    assert_eq!(arm(typed, NEW, OLD), None, "a type argument");
}
