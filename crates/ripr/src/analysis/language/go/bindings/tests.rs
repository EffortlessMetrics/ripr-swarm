use super::*;

fn observe(source: &str) -> Result<Vec<Fact>, String> {
    let tree =
        super::super::parser::bounded_tree(source, || false).map_err(|e| format!("{e:?}"))?;
    let scopes = ScopeFacts::collect_from_tree(source, tree.root_node(), || false)
        .map_err(|e| format!("{e:?}"))?;
    collect(
        source,
        tree.root_node(),
        &scopes,
        |name| match name {
            "api" => Enclosing::Import {
                path: "example.test/left",
                declaration: 0..0,
            },
            "r" => Enclosing::Import {
                path: "reflect",
                declaration: 0..0,
            },
            "Sibling" => Enclosing::OtherFile {
                path: "other.go",
                declaration: 12..19,
            },
            "Gone" => Enclosing::Limited,
            _ => Enclosing::Absent,
        },
        |path, span| (path == "other.go" && *span == (12..19)).then_some(Kind::Function),
        || false,
    )
    .map_err(|e| format!("{e:?}"))
}

#[test]
fn retains_exact_forms_and_the_first_known_declaration() -> Result<(), String> {
    let src = r#"package p
type R struct{}
type I interface { X() }
func Helper[A any](a A){}
func TestCalls(v I, obj R, f func()){
    api.X(); {api := R{}; api.X()}; v.X(); obj.X(); R{}.X(); (&R{}).X()
    f(); Helper(1); Sibling(); r.ValueOf(v); Missing(); Gone()
    value := obj.X; value(); _ = obj.Count
    Helper[int](1); Helper[int](); Helper[int](a,b)
}"#;
    let facts = observe(src)?;
    let summaries: Vec<_> = facts
        .iter()
        .map(|f| (&src[f.expression.clone()], f.state))
        .collect();
    assert_eq!(
        summaries,
        [
            ("api.X()", State::PackageSelector),
            ("api.X()", State::LocalReceiver),
            ("v.X()", State::DynamicReceiver),
            ("obj.X()", State::LocalReceiver),
            ("R{}.X()", State::LocalReceiver),
            ("(&R{}).X()", State::LocalReceiver),
            ("f()", State::FunctionOrMethodValue),
            ("Helper(1)", State::SamePackageFunction),
            ("Sibling()", State::SamePackageFunction),
            ("r.ValueOf(v)", State::DynamicReceiver),
            ("Missing()", State::Unresolved),
            ("Gone()", State::Unresolved),
            ("obj.X", State::SelectorValue),
            ("value()", State::FunctionOrMethodValue),
            ("obj.Count", State::SelectorValue),
            ("Helper[int](1)", State::SamePackageFunction),
            ("Helper[int]()", State::SamePackageFunction),
            ("Helper[int](a,b)", State::SamePackageFunction),
        ]
    );
    let first = &facts[0];
    assert_eq!(&src[first.callee.clone()], "api.X");
    assert_eq!(
        first.receiver.as_ref().map(|r| &src[r.clone()]),
        Some("api")
    );
    assert_eq!(first.member.as_ref().map(|r| &src[r.clone()]), Some("X"));
    assert!(matches!(&first.origin,Some(Origin::Import{path,..}) if path == "example.test/left"));
    assert!(
        matches!(&facts[1].origin,Some(Origin::Declaration{file:None,span,kind:Kind::Short}) if &src[span.clone()]=="api")
    );
    assert!(
        matches!(&facts[8].origin,Some(Origin::Declaration{file:Some(file),span,kind:Kind::Function}) if file=="other.go" && span==&(12..19))
    );
    assert!(!facts[12].call_syntax);
    Ok(())
}

#[test]
fn bounds_the_number_of_observations_and_checks_cancellation() -> Result<(), String> {
    let source = format!(
        "package p\nfunc f(){{ {} }}\n",
        "f();".repeat(super::super::parser::MAX_REGIONS + 1)
    );
    let tree =
        super::super::parser::bounded_tree(&source, || false).map_err(|e| format!("{e:?}"))?;
    let scopes = ScopeFacts::collect_from_tree(&source, tree.root_node(), || false)
        .map_err(|e| format!("{e:?}"))?;
    for (cancelled, expected) in [(true, Limit::Cancelled), (false, Limit::Regions)] {
        assert_eq!(
            collect(
                &source,
                tree.root_node(),
                &scopes,
                |_| Enclosing::Absent,
                |_, _| None,
                || cancelled
            ),
            Err(expected)
        );
    }
    Ok(())
}
