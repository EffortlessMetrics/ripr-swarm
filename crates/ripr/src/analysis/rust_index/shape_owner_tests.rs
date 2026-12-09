use super::*;

fn facts(source: &str) -> Result<super::super::facts::FileFacts, String> {
    super::super::syntax::ra::summarize_file_with_parser(Path::new("src/lib.rs"), source)
}

#[test]
fn shape_owner_distinguishes_same_line_siblings_and_test_ancestry() -> Result<(), String> {
    for source in [
        "fn price(n:i32)->bool { n > 10 } #[test] fn check(){ if 777 > 666 {} }",
        "#[test] fn check(){ if 777 > 666 {} } fn price(n:i32)->bool { n > 10 }",
        "fn price(n:i32)->bool { n > 10 }\n#[test] fn check(){ fn helper()->bool { 777 > 666 } }",
        "fn price(n:i32)->bool { n > 10 } #[test] fn check(){ fn helper()->bool { 777 > 666 } }",
    ] {
        let facts = facts(source)?;
        for facts in [
            facts.clone(),
            serde_json::from_str(&serde_json::to_string(&facts).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?,
        ] {
            let owners = FileOwnerLookup::with_source(facts.functions.iter(), &facts.source);
            let production = facts
                .probe_shapes
                .iter()
                .find(|s| s.text == "n > 10")
                .ok_or("missing production shape")?;
            let test = facts
                .probe_shapes
                .iter()
                .find(|s| s.text == "777 > 666")
                .ok_or("missing test shape")?;
            assert_eq!(
                owners
                    .production_owner_for_shape(production)
                    .map(|f| f.id.0.as_str()),
                Some("src/lib.rs::price")
            );
            assert!(
                owners.production_owner_for_shape(test).is_none(),
                "test shape leaked: {source}"
            );
        }
    }
    Ok(())
}

#[test]
fn shape_owner_refuses_foreign_spans_and_crossing_function_bounds() -> Result<(), String> {
    let mut facts =
        facts("fn price(n:i32)->bool { n > 10 } #[test] fn check(){ if 777 > 666 {} }")?;
    let production = facts
        .probe_shapes
        .iter()
        .find(|s| s.text == "n > 10")
        .ok_or("missing shape")?
        .clone();
    let mut crossing = production.clone();
    crossing.end_byte = u32::try_from(facts.source.len()).map_err(|err| err.to_string())?;
    let owners = FileOwnerLookup::with_source(facts.functions.iter(), &facts.source);
    assert!(owners.production_owner_for_shape(&crossing).is_none());
    let foreign = std::sync::Arc::from(facts.source.as_ref());
    let owners = FileOwnerLookup::with_source(facts.functions.iter(), &foreign);
    assert!(owners.production_owner_for_shape(&production).is_none());
    // Missing coordinate authority for an evidence sibling must not turn
    // it into a production shape, even when its bytes are identical.
    let test = facts
        .functions
        .iter_mut()
        .find(|f| f.source_role.is_evidence_role())
        .ok_or("missing test owner")?;
    test.body = SourceText::owned(test.body.as_str());
    let owners = FileOwnerLookup::with_source(facts.functions.iter(), &facts.source);
    assert!(owners.production_owner_for_shape(&production).is_none());
    Ok(())
}

#[test]
fn shape_owner_refuses_duplicate_definition_ranges() -> Result<(), String> {
    let mut facts = facts("fn price(n:i32)->bool { n > 10 }")?;
    let mut alias = facts.functions[0].clone();
    alias.id.0 = "src/lib.rs::another_definition".into();
    facts.functions.push(alias);
    let shape = facts
        .probe_shapes
        .iter()
        .find(|s| s.text == "n > 10")
        .ok_or("missing shape")?;
    let owners = FileOwnerLookup::with_source(facts.functions.iter(), &facts.source);
    assert!(owners.production_owner_for_shape(shape).is_none());
    Ok(())
}

#[test]
fn shape_owner_preserves_per_definition_identity_on_one_line() -> Result<(), String> {
    let facts = facts(
        "mod a { pub fn price(n:i32)->bool { n > 10 } } mod b { pub fn price(n:i32)->bool { n > 20 } }",
    )?;
    let owners = FileOwnerLookup::with_source(facts.functions.iter(), &facts.source);
    for (expression, id) in [
        ("n > 10", "src/lib.rs::a::price"),
        ("n > 20", "src/lib.rs::b::price"),
    ] {
        let shape = facts
            .probe_shapes
            .iter()
            .find(|s| s.text == expression)
            .ok_or("missing shape")?;
        assert_eq!(
            owners
                .production_owner_for_shape(shape)
                .map(|f| f.id.0.as_str()),
            Some(id)
        );
    }
    Ok(())
}
