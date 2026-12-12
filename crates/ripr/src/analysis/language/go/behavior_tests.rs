use super::*;
use ProbeFamily::{ErrorPath, MatchArm, Predicate, ReturnValue};
use SourceCurrentness::{BaseDeleted, CandidateCurrent};

const MODULE: &str = "module example.test/policy\n\ngo 1.22\n";
const PATH: &str = "policy.go";
const RESOLVE: &str = "package policy\n\nimport \"errors\"\n\nvar ErrLimit = errors.New(\"limit\")\n\nfunc Resolve(code int) (value *int, err error) {\n\tswitch code {\n\tcase 0:\n\t\treturn nil, nil\n\tcase 1:\n\t\treturn nil, ErrLimit\n\tdefault:\n\t\treturn &code, nil\n\t}\n}\n";

fn files(source: &str) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("go.mod".into(), MODULE.as_bytes().to_vec()),
        (PATH.into(), source.as_bytes().to_vec()),
    ])
}
fn at(source: &str, text: &str) -> Result<Bytes, String> {
    let start = source
        .rfind(text)
        .ok_or_else(|| format!("missing edit {text}"))?;
    Ok(start..start + text.len())
}
fn scan(source: &str, edit: &str) -> Result<Report, String> {
    inspect(
        &files(source),
        None,
        PATH,
        CandidateCurrent,
        &[at(source, edit)?],
    )
    .map_err(|e| format!("{e:?}"))
}
fn texts<'s>(source: &'s str, report: &Report) -> Vec<(ProbeFamily, &'s str)> {
    report
        .facts
        .iter()
        .map(|fact| {
            let site = &fact.coordinate.site;
            (site.family.clone(), &source[site.bytes.clone()])
        })
        .collect()
}

#[test]
fn changed_error_in_one_case_preserves_its_named_result_and_only_that_arm() -> Result<(), String> {
    let selected = scan(RESOLVE, "ErrLimit")?;
    assert_eq!(texts(RESOLVE, &selected), [(ErrorPath, "ErrLimit")]);
    let fact = &selected.facts[0];
    assert_eq!(
        fact.coordinate.owner.0,
        "go:example.test/policy::policy::Resolve"
    );
    assert_eq!(fact.coordinate.site.bytes, 183..191);
    let Observation::CheckError {
        slot,
        nil_spelling: false,
    } = &fact.required
    else {
        return Err("error observation".into());
    };
    assert_eq!(slot.index, 1);
    assert_eq!(slot.declaration, 105..114);
    assert_eq!(slot.name.as_ref().map(|r| &RESOLVE[r.clone()]), Some("err"));
    let [
        Branch::Case {
            clause,
            label,
            type_switch: false,
            ..
        },
    ] = fact.prerequisites.as_slice()
    else {
        return Err("missing case".into());
    };
    assert_eq!(*clause, 161..168);
    assert_eq!(&RESOLVE[label.clone()], "1");
    let other = scan(RESOLVE, "return nil, nil")?;
    assert_eq!(
        texts(RESOLVE, &other),
        [(ReturnValue, "nil"), (ErrorPath, "nil")]
    );
    assert_eq!(other.facts[0].coordinate.site.bytes, 151..154);
    assert_eq!(other.facts[1].coordinate.site.bytes, 156..159);
    assert!(
        matches!(&other.facts[0].required,Observation::CompareResult(Slot{index:0,declaration,..}) if *declaration==(93..103))
    );
    assert!(matches!(
        &other.facts[1].required,
        Observation::CheckError {
            slot: Slot { index: 1, .. },
            nil_spelling: true
        }
    ));
    assert_ne!(fact.prerequisites, other.facts[1].prerequisites);
    let old = RESOLVE.replace("return nil, ErrLimit", "return nil, nil");
    let base = inspect(
        &files(&old),
        None,
        PATH,
        BaseDeleted,
        std::slice::from_ref(&(183..186)),
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(texts(&old, &base), [(ErrorPath, "nil")]);
    assert!(!base.key.side.permits_candidate_action());
    assert_ne!(base.facts[0].coordinate.id, fact.coordinate.id);
    Ok(())
}

#[test]
fn explicit_slots_are_positional_and_direct_named_assignment_uses_the_declaration()
-> Result<(), String> {
    let source = "package p\nfunc Pair()(a,b int, err error){return 7,7,nil}\nfunc Result()(a int, err error){err,a = nil,9; return}\n";
    let explicit = scan(source, "7,7,nil")?;
    assert_eq!(
        texts(source, &explicit),
        [(ReturnValue, "7"), (ReturnValue, "7"), (ErrorPath, "nil")]
    );
    assert_ne!(
        explicit.facts[0].coordinate.id,
        explicit.facts[1].coordinate.id
    );
    for (i, name) in ["a", "b"].into_iter().enumerate() {
        let Observation::CompareResult(slot) = &explicit.facts[i].required else {
            return Err("grouped result".into());
        };
        assert_eq!(slot.index, i);
        assert_eq!(slot.name.as_ref().map(|r| &source[r.clone()]), Some(name));
    }
    let named = scan(source, "nil,9")?;
    assert_eq!(
        texts(source, &named),
        [(ErrorPath, "nil"), (ReturnValue, "9")]
    );
    assert!(matches!(
        &named.facts[0].required,
        Observation::CheckError {
            slot: Slot { index: 1, .. },
            ..
        }
    ));
    assert!(matches!(
        &named.facts[1].required,
        Observation::CompareResult(Slot { index: 0, .. })
    ));
    Ok(())
}

#[test]
fn shadowed_or_unresolved_error_is_not_the_predeclared_type() -> Result<(), String> {
    for source in [
        "package p\ntype error int\nfunc F() error{return 0}\n",
        "package p\nfunc F[error any](x error) error{return x}\n",
        "package p\nimport error \"example.org/opaque\"\nfunc F() error{return nil}\n",
        "package p\ntype E = error\nfunc F() E{return nil}\n",
    ] {
        let report = scan(source, source)?;
        assert!(report.facts.is_empty(), "{report:?}");
        assert!(matches!(
            report.limited.as_slice(),
            [(_, Reason::ResultType)]
        ));
    }
    let source = "package p\nfunc F() error{return nil}\n";
    for peer in [
        "package p\ntype error int\n",
        "// Code generated by gen DO NOT EDIT.\npackage p\ntype error int\n",
    ] {
        let mut project = files(source);
        project.insert("peer.go".into(), peer.as_bytes().to_vec());
        let report = inspect(
            &project,
            None,
            PATH,
            CandidateCurrent,
            &[at(source, "nil")?],
        )
        .map_err(|e| format!("{e:?}"))?;
        assert!(report.facts.is_empty(), "{report:?}");
        assert!(matches!(
            report.limited.as_slice(),
            [(_, Reason::ResultType)]
        ));
    }
    let positive =
        "package p\nimport \"errors\"\nfunc F() error{return errors.New(\"negative\")}\n";
    assert_eq!(
        texts(positive, &scan(positive, "negative")?),
        [(ErrorPath, "errors.New(\"negative\")")]
    );
    Ok(())
}

#[test]
fn uncertain_tuples_closures_and_bare_returns_remain_limited() -> Result<(), String> {
    for (source, edit) in [
        ("package p\nfunc F()(int,error){return pair()}\n", "pair()"),
        (
            "package p\nfunc F()(a int,e error){a,e=pair();return}\n",
            "return",
        ),
        ("package p\nfunc F()(a int){return}\n", "return"),
        (
            "package p\nfunc F()int{return func()int{return 123}()}\n",
            "123",
        ),
        (
            "package p\nfunc F()int{f:=func()error{return nil};return 2}\n",
            "nil",
        ),
    ] {
        let report = scan(source, edit)?;
        assert!(report.facts.is_empty(), "{report:?}");
        assert!(!report.limited.is_empty(), "{report:?}");
    }
    Ok(())
}

#[test]
fn comparisons_logical_connectives_and_loop_conditions_keep_distinct_boundaries()
-> Result<(), String> {
    let source = "package p\nfunc F(âge int)int{if âge >= 18 && âge <= 65 {return 1};for i:=0;i<3;i++{};for âge>9{âge--};return 0}\n";
    let report = scan(source, ">= 18 && âge <=")?;
    assert_eq!(
        texts(source, &report),
        [
            (Predicate, "âge >= 18"),
            (Predicate, "âge >= 18 && âge <= 65"),
            (Predicate, "âge <= 65")
        ]
    );
    let left = scan(source, ">=")?;
    assert_eq!(texts(source, &left), [(Predicate, "âge >= 18")]);
    let Observation::DistinguishPredicate {
        operator: Some(op),
        literal: Some(bound),
    } = &left.facts[0].required
    else {
        return Err("comparison metadata".into());
    };
    assert_eq!(&source[op.clone()], ">=");
    assert_eq!(&source[bound.clone()], "18");
    assert_ne!(report.facts[0].coordinate.id, report.facts[2].coordinate.id);
    assert_eq!(
        texts(source, &scan(source, "&&")?),
        [(Predicate, "âge >= 18 && âge <= 65")]
    );
    for condition in ["i<3", "âge>9"] {
        assert_eq!(
            texts(source, &scan(source, condition)?),
            [(Predicate, condition)]
        );
    }
    let branch = scan(source, "return 1")?;
    assert!(matches!(
        branch.facts[0].prerequisites.as_slice(),
        [Branch::Conditional { positive: true, .. }]
    ));
    Ok(())
}

#[test]
fn expression_and_type_labels_are_exact_only_for_bounded_cases() -> Result<(), String> {
    let label = scan(RESOLVE, "case 1:")?;
    assert_eq!(texts(RESOLVE, &label), [(MatchArm, "1")]);
    let source = "package p\nfunc F(x any)int{switch x.(type){case int:return 1;case *T:return 2;case bool,string:return 3;default:return 4}}\n";
    let arm = scan(source, "*T")?;
    assert_eq!(texts(source, &arm), [(MatchArm, "*T")]);
    let ret = scan(source, "return 2")?;
    assert_eq!(texts(source, &ret), [(ReturnValue, "2")]);
    assert_eq!(arm.facts[0].prerequisites, ret.facts[0].prerequisites);
    assert!(matches!(
        ret.facts[0].prerequisites.as_slice(),
        [Branch::Case {
            type_switch: true,
            ..
        }]
    ));
    for text in ["bool,string", "return 3", "return 4"] {
        let limited = scan(source, text)?;
        assert!(limited.facts.is_empty(), "{limited:?}");
        assert!(matches!(
            limited.limited.as_slice(),
            [(_, Reason::SwitchArm)]
        ));
    }
    let fall = "package p\nfunc F(x int)int{switch x{case 0:fallthrough;case 1:return 8;default:return 9}}\n";
    for text in ["case 0", "case 1", "return 8", "return 9"] {
        let limited = scan(fall, text)?;
        assert!(limited.facts.is_empty(), "{limited:?}");
        assert!(!limited.limited.is_empty());
    }
    Ok(())
}

#[test]
fn inert_text_and_types_do_not_emit_behavior_probes() -> Result<(), String> {
    let source = "package p\ntype X struct{err error}\n// if x<2 {return 3}\nfunc F()int{const s=\"case 1: return 4\";return 7}\n";
    for text in ["err error", "x<2", "return 4"] {
        let report = scan(source, text)?;
        assert!(report.facts.is_empty(), "{report:?}");
    }
    assert_eq!(texts(source, &scan(source, "7")?), [(ReturnValue, "7")]);
    Ok(())
}

#[test]
fn an_edit_entirely_inside_a_comment_is_not_changed_code() -> Result<(), String> {
    let source =
        "package p\nfunc F(x int)int{if x /*boundary*/ >= 10 {return x /*value*/ + 1};return 0}\n";
    for edit in ["boundary", "value", " /*value*/ "] {
        let report = scan(source, edit)?;
        assert!(report.facts.is_empty(), "comment-only {edit}: {report:?}");
    }
    assert_eq!(
        texts(source, &scan(source, ">=")?),
        [(Predicate, "x /*boundary*/ >= 10")]
    );
    Ok(())
}

#[test]
fn ambiguous_named_result_assignment_marks_the_rhs_limited() -> Result<(), String> {
    let source = "package p\nfunc F()(a int,e error){a,e=pair();return}\n";
    let report = scan(source, "pair()")?;
    assert!(report.facts.is_empty());
    assert!(
        matches!(report.limited.as_slice(), [(_, Reason::ResultShape)]),
        "{report:?}"
    );
    Ok(())
}

#[test]
fn short_circuit_and_shadowed_nil_are_only_syntax_evidence() -> Result<(), String> {
    let source =
        "package p\nfunc F(a,b bool, e error) error { nil:=e; if a || b {return nil}; return e }\n";
    let right = scan(source, "b {")?;
    assert_eq!(texts(source, &right), [(Predicate, "b")]);
    assert!(
        matches!(right.facts[0].prerequisites.as_slice(),[Branch::Conditional{guard,positive:false}] if &source[guard.clone()]=="a")
    );
    let shadow = scan(source, "return nil")?;
    let ordinary = scan(source, "return e")?;
    assert_eq!(texts(source, &shadow), [(ErrorPath, "nil")]);
    assert!(matches!(
        shadow.facts[0].required,
        Observation::CheckError {
            nil_spelling: true,
            ..
        }
    ));
    assert!(matches!(
        ordinary.facts[0].required,
        Observation::CheckError {
            nil_spelling: false,
            ..
        }
    ));
    Ok(())
}
#[test]
fn the_same_expression_moved_to_another_result_slot_changes_role() -> Result<(), String> {
    let original = "package p\nfunc Split(a,b int)(int,int){return a,b}\n";
    let swapped = original.replace("return a,b", "return b,a");
    let first = scan(original, "a")?;
    let second = scan(&swapped, "a")?;
    assert_eq!(texts(original, &first), [(ReturnValue, "a")]);
    assert_eq!(texts(&swapped, &second), [(ReturnValue, "a")]);
    assert_ne!(first.facts[0].coordinate.id, second.facts[0].coordinate.id);
    Ok(())
}
