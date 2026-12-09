#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::helper_transfer"))]
use super::*;
use crate::analysis::classify::helper_transfer::HelperHop;
use crate::analysis::facts::FunctionSourceRole;
use crate::domain::{DeltaKind, ProbeId, SourceLocation, SymbolId};
use std::path::PathBuf;

fn returned_ledger(
    owner: &FunctionSummary,
    probe: &Probe,
    chain: &HelperChain,
) -> Option<ReturnedLedger> {
    let source = format!("{}\n{}", owner.body, chain.hops.first()?.caller.body);
    let mut chain = chain.clone();
    chain.hops.first_mut()?.caller.start_line = owner.body.lines().count() + 1;
    super::returned_ledger(owner, probe, &chain, &source)
}

fn function(name: &str, body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("src/lib.rs::{name}")),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn route(caller: &str) -> (FunctionSummary, Probe, HelperChain) {
    let owner = function(
        "record",
        "fn record(errors: &mut Vec<PolicyError>) {\n    errors.push(PolicyError {\n        detail: format!(\"diagnostic\"),\n    });\n}",
    );
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:ledger".to_string()),
        location: SourceLocation::new("src/lib.rs", 3, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::FieldConstruction,
        delta: DeltaKind::Value,
        before: None,
        after: None,
        expression: "detail: format!(\"diagnostic\"),".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let chain = HelperChain {
        hops: vec![HelperHop {
            caller: function("collect", caller),
            call_text: "record(&mut errors);".to_string(),
            arguments: vec!["&mut errors".to_string()],
            receiver: None,
            through_macro: false,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: false,
            verified_macro_roots: Vec::new(),
            diverging_handlers: Vec::new(),
        }],
        stop_above: None,
    };
    (owner, probe, chain)
}

#[test]
fn returned_ledger_requires_unique_source_declarations() {
    let owner = function("record", "fn record(errors: &mut Vec<PolicyError>) {}");
    let source = format!(
        "mod a {{ async {} }} mod b {{ {} }}",
        owner.body, owner.body
    );
    assert!(!synchronous_definitions(&source, &[&owner]));
    let source = format!(
        "mod a {{ {} }} mod b {{ async {} }}",
        owner.body, owner.body
    );
    assert!(!synchronous_definitions(&source, &[&owner]));
    assert!(synchronous_definitions(&owner.body, &[&owner]));
}

#[test]
fn returned_ledger_requires_shared_lexical_module_scope() {
    let owner = function("record", "fn record(errors: &mut Vec<PolicyError>) {}");
    let caller = function("collect", "fn collect() {}");
    for source in [
        format!("{} {}", owner.body, caller.body),
        format!("mod same {{ {} {} }}", owner.body, caller.body),
        format!("#![warn(dead_code)] {} {}", owner.body, caller.body),
    ] {
        assert!(synchronous_definitions(&source, &[&owner, &caller]));
    }
    for source in [
        format!(
            "const record: fn(&mut Vec<PolicyError>) = |_| {{}}; const _: () = {{ {} }}; {}",
            owner.body, caller.body
        ),
        format!("static HIDDEN: () = {{ {} }}; {}", owner.body, caller.body),
        format!("fn outer() {{ {} }} {}", owner.body, caller.body),
        format!("impl Collector {{ {} {} }}", owner.body, caller.body),
        format!("mod a {{ {} }} mod b {{ {} }}", owner.body, caller.body),
        format!("#[rewrite] mod same {{ {} {} }}", owner.body, caller.body),
        format!(
            "mod same {{ #![cfg(any())] {} {} }}",
            owner.body, caller.body
        ),
        format!("#![cfg(any())] {} {}", owner.body, caller.body),
        format!(
            "{} {}",
            owner.body.replacen("{", "{ #![cfg(any())]", 1),
            caller.body
        ),
        format!(
            "{} {}",
            owner.body,
            caller.body.replacen("{", "{ #![cfg(any())]", 1)
        ),
        format!(
            "#[cfg_attr(feature = \"rewrite\", rewrite)] mod outer {{ mod same {{ {} {} }} }}",
            owner.body, caller.body
        ),
        format!(
            "#[cfg(any())] {} const record: fn(&mut Vec<PolicyError>) = |_| {{}}; {}",
            owner.body, caller.body
        ),
    ] {
        assert!(
            !synchronous_definitions(&source, &[&owner, &caller]),
            "{source}"
        );
    }
}

#[test]
fn returned_ledger_refuses_async_qualifiers_omitted_from_fact_bodies() -> Result<(), String> {
    let (mut owner, probe, chain) = route(
        "fn collect() -> Vec<PolicyError> {\n    let mut errors = Vec::new();\n    record(&mut errors);\n    errors\n}",
    );
    let source = format!("async {}\n{}", owner.body, chain.hops[0].caller.body);
    let mut chain = chain;
    chain.hops[0].caller.start_line = owner.body.lines().count() + 1;
    assert!(super::returned_ledger(&owner, &probe, &chain, &source).is_none());
    let source = format!("{}\nasync {}", owner.body, chain.hops[0].caller.body);
    assert!(super::returned_ledger(&owner, &probe, &chain, &source).is_none());
    owner.start_line += 1;
    assert!(super::returned_ledger(&owner, &probe, &chain, &source).is_none());
    Ok(())
}

#[test]
fn returned_ledger_establishes_the_mutable_argument_and_tail_binding_only() -> Result<(), String> {
    let (owner, probe, chain) = route(
        "fn collect() -> Vec<PolicyError> {\n    let mut errors = Vec::new();\n    record(&mut errors);\n    errors\n}",
    );
    let ledger =
        returned_ledger(&owner, &probe, &chain).ok_or("returned ledger not established")?;
    assert_eq!(ledger.parameter, "errors");
    assert_eq!(ledger.local, "errors");
    assert_eq!(ledger.caller, chain.hops[0].caller.id);
    let sinks = crate::analysis::classify::local_flow_sinks(&probe, Some(&owner));
    let mut witness = crate::analysis::classify::returned_ledger_witness(&probe, &sinks)
        .ok_or("local candidate witness missing")?;
    crate::analysis::classify::retain_returned_ledger(
        &mut witness,
        &owner.id,
        &ledger.parameter,
        &ledger.caller,
        &ledger.local,
    );
    assert!(witness.digest_matches());
    assert_eq!(
        witness.completeness,
        crate::analysis::classify::propagation_witness::PathCompleteness::Partial
    );
    assert!(
        !crate::analysis::classify::propagation_witness::complete_direct_witness(
            &probe,
            Some(&witness)
        )
    );
    Ok(())
}

#[test]
fn caller_signature_pattern_shadows_have_no_transfer() {
    for parameters in [
        "record: fn(&mut Vec<PolicyError>)",
        "r#record: fn(&mut Vec<PolicyError>)",
        "mut record: fn(&mut Vec<PolicyError>)",
        "(record, _): (fn(&mut Vec<PolicyError>), bool)",
        "(r#record, _): (fn(&mut Vec<PolicyError>), bool)",
        "Callbacks { record }: Callbacks",
        "Callbacks { r#record }: Callbacks",
        "Callbacks { other: record }: Callbacks",
    ] {
        let caller = format!(
            "fn collect({parameters}) -> Vec<PolicyError> {{ let mut errors = Vec::new(); record(&mut errors); errors }}"
        );
        let (owner, probe, chain) = route(&caller);
        assert!(
            returned_ledger(&owner, &probe, &chain).is_none(),
            "{parameters}"
        );
    }
    for parameters in [
        "callback: fn(&mut Vec<PolicyError>)",
        "Callbacks { record: callback }: Callbacks",
    ] {
        let caller = format!(
            "fn collect({parameters}) -> Vec<PolicyError> {{ let mut errors = Vec::new(); record(&mut errors); errors }}"
        );
        let (owner, probe, chain) = route(&caller);
        assert!(
            returned_ledger(&owner, &probe, &chain).is_some(),
            "{parameters}"
        );
    }
}

#[test]
fn callee_item_and_macro_shadows_have_no_transfer() {
    for declaration in [
        "const record: fn(&mut Vec<PolicyError>) = |_| {};",
        "static record: fn(&mut Vec<PolicyError>) = |_| {};",
        "const r#record: fn(&mut Vec<PolicyError>) = |_| {};",
        "macro_rules! bind { ($name:ident) => { let $name: fn(&mut Vec<PolicyError>) = |_| {}; }; } bind!(record);",
        "macro_rules! bind { ($name:ident) => { static $name: fn(&mut Vec<PolicyError>) = |_| {}; }; } bind!{record}",
        "opaque!();",
    ] {
        let caller = format!(
            "fn collect() -> Vec<PolicyError> {{ {declaration} let mut errors = Vec::new(); record(&mut errors); errors }}"
        );
        let (owner, probe, chain) = route(&caller);
        assert!(
            returned_ledger(&owner, &probe, &chain).is_none(),
            "{declaration}"
        );
    }
    // Formatting inside an expression does not add a caller-scope binding.
    let (owner, probe, chain) = route(
        "fn collect() -> Vec<PolicyError> { let _message = format!(\"diagnostic\"); let mut errors = Vec::new(); record(&mut errors); errors }",
    );
    assert!(returned_ledger(&owner, &probe, &chain).is_some());
}

#[test]
fn discarded_wrong_overwritten_shadowed_and_modified_ledgers_have_no_transfer() {
    for caller in [
        "fn collect() { let mut errors = Vec::new(); record(&mut errors); }",
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); Vec::new() }",
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); let other = Vec::new(); record(&mut errors); other }",
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); errors = Vec::new(); record(&mut errors); errors }",
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); let errors = Vec::new(); errors }",
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors.clear(); errors }",
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); if true { record(&mut errors); } errors }",
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors.clone() }",
        "fn collect() -> Vec<PolicyError> { fn record(_: &mut Vec<PolicyError>) {} let mut errors = Vec::new(); record(&mut errors); errors }",
        "fn collect() -> Vec<PolicyError> { let record = |_| {}; let mut errors = Vec::new(); record(&mut errors); errors }",
        "fn collect() -> Vec<PolicyError> { use other::record; let mut errors = Vec::new(); record(&mut errors); errors }",
        "fn collect() -> Vec<PolicyError> { use other::*; let mut errors = Vec::new(); record(&mut errors); errors }",
        "async fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors }",
        "fn collect() -> OtherLedger { let mut errors = OtherLedger::new(); record(&mut errors); errors }",
    ] {
        let (owner, probe, chain) = route(caller);
        assert!(
            returned_ledger(&owner, &probe, &chain).is_none(),
            "{caller}"
        );
    }
}

#[test]
fn same_line_field_identity_requires_a_unique_occurrence() {
    let (mut owner, mut probe, mut chain) = route(
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); let mut discarded = Vec::new(); record(&mut errors, &mut discarded); errors }",
    );
    chain.hops[0].arguments.push("&mut discarded".to_string());
    probe.location.line = owner.start_line;
    for sibling in ["diagnostic", "unrelated"] {
        owner.body = format!(
            "fn record(errors: &mut Vec<PolicyError>, discarded: &mut Vec<PolicyError>) {{ errors.push(PolicyError {{ detail: format!(\"diagnostic\"), }}); discarded.push(PolicyError {{ detail: format!(\"{sibling}\"), }}); }}"
        ).into();
        assert_eq!(
            returned_ledger(&owner, &probe, &chain).is_some(),
            sibling == "unrelated",
            "{sibling}"
        );
    }
}

#[test]
fn shared_reference_type_prefixes_have_no_transfer() {
    for ty in ["mutLedger", "mutVec<PolicyError>", "mut_ledger"] {
        let caller = format!(
            "fn collect() -> {ty} {{ let mut errors = Vec::new(); record(&mut errors); errors }}"
        );
        let (mut owner, probe, chain) = route(&caller);
        owner.body = format!(
            "fn record(errors: &{ty}) {{\n    errors.push(PolicyError {{\n        detail: format!(\"diagnostic\"),\n    }});\n}}"
        ).into();
        assert!(returned_ledger(&owner, &probe, &chain).is_none(), "{ty}");
    }
    let (mut owner, probe, chain) = route(
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors }",
    );
    owner.body = owner
        .body
        .replace("&mut Vec", "& /*comment*/ mut Vec")
        .into();
    assert!(returned_ledger(&owner, &probe, &chain).is_some());
}

#[test]
fn mutable_argument_identity_uses_reference_tokens() {
    for argument in ["&mut_errors", "&muterrors", "&raw mut errors", "&(errors)"] {
        let caller = format!(
            "fn collect() -> Vec<PolicyError> {{ let mut _errors = Vec::new(); let mut errors = Vec::new(); let mut_errors = Vec::new(); record({argument}); _errors }}"
        );
        let (owner, probe, mut chain) = route(&caller);
        chain.hops[0].arguments = vec![argument.to_string()];
        assert!(
            returned_ledger(&owner, &probe, &chain).is_none(),
            "{argument}"
        );
    }
    let (owner, probe, chain) = route(
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(& /*comment*/ mut errors); errors }",
    );
    assert!(returned_ledger(&owner, &probe, &chain).is_some());
}

#[test]
fn owner_expression_tail_macros_preserve_the_parameter_identity() -> Result<(), String> {
    let (mut owner, mut probe, chain) = route(
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors }",
    );
    let source = "fn record(errors: &mut Vec<PolicyError>) {\n    let _message = if true { format!(\"other\") } else { format!(\"other\") };\n    errors.push(PolicyError {\n        detail: format!(\"diagnostic\"),\n    });\n}";
    let offset = source.find("detail:").ok_or("fixture field missing")?;
    probe.location.line = owner.start_line
        + source[..offset]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
    owner.body = source.into();
    assert!(returned_ledger(&owner, &probe, &chain).is_some());
    Ok(())
}

#[test]
fn owner_parameter_shadows_have_no_transfer() -> Result<(), String> {
    let (mut owner, mut probe, chain) = route(
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors }",
    );
    for declaration in [
        "let mut errors = Vec::new();",
        "let mut r#errors = Vec::new();",
        "let (mut errors, _) = (Vec::new(), true);",
        "let Ledgers { mut errors } = ledgers;",
        "macro_rules! bind { ($name:ident) => { let mut $name = Vec::new(); }; } bind!(errors);",
        "opaque!();",
        "use crate::shadow::errors;",
        "use crate::shadow::*;",
        "use crate::shadow::other as errors;",
        "use crate::shadow::{errors};",
        "use crate::shadow::{other as errors};",
        "use crate::shadow::unrelated;",
    ] {
        let source = format!(
            "fn record(errors: &mut Vec<PolicyError>) {{ {declaration}\n    errors.push(PolicyError {{\n        detail: format!(\"diagnostic\"),\n    }});\n}}"
        );
        let offset = source.find("detail:").ok_or("fixture field missing")?;
        probe.location.line = owner.start_line
            + source[..offset]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count();
        owner.body = source.into();
        assert!(
            returned_ledger(&owner, &probe, &chain).is_none(),
            "{declaration}"
        );
    }
    Ok(())
}

#[test]
fn deferred_owner_pushes_have_no_transfer() -> Result<(), String> {
    let (mut owner, mut probe, chain) = route(
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors }",
    );
    for source in [
        "async fn record(errors: &mut Vec<PolicyError>) {\n    errors.push(PolicyError {\n        detail: format!(\"diagnostic\"),\n    });\n}",
        "fn record(errors: &mut Vec<PolicyError>) {\n    let _ = || { errors.push(PolicyError {\n        detail: format!(\"diagnostic\"),\n    }); };\n}",
        "fn record(errors: &mut Vec<PolicyError>) {\n    let _ = async { errors.push(PolicyError {\n        detail: format!(\"diagnostic\"),\n    }); };\n}",
    ] {
        let offset = source.find("detail:").ok_or("fixture field missing")?;
        probe.location.line = owner.start_line
            + source[..offset]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count();
        owner.body = source.into();
        assert!(
            returned_ledger(&owner, &probe, &chain).is_none(),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn sibling_field_wrong_owner_and_non_parameter_push_have_no_transfer() {
    let (mut owner, mut probe, chain) = route(
        "fn collect() -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors }",
    );
    probe.expression = "section: format!(\"diagnostic\"),".to_string();
    assert!(returned_ledger(&owner, &probe, &chain).is_none());
    probe.expression = "detail: format!(\"diagnostic\"),".to_string();
    probe.owner = Some(SymbolId("src/lib.rs::unrelated".to_string()));
    assert!(returned_ledger(&owner, &probe, &chain).is_none());
    probe.owner = Some(owner.id.clone());
    owner.body = "fn record(errors: &mut Vec<PolicyError>) {\n    let mut wrong = Vec::new(); wrong.push(PolicyError {\n        detail: format!(\"diagnostic\"),\n    });\n}".into();
    assert!(returned_ledger(&owner, &probe, &chain).is_none());
}
