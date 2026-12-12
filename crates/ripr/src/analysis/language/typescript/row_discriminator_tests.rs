//! The parser provides each test's assertions. Give the same production
//! owner and discriminator to every row, then inspect their separate evidence.

use super::TypeScriptChangedSinkObservation as Sink;
use super::row_discriminator::Coverage::*;
use super::row_evidence::RowEvidence;
use super::*;

fn inspect(
    family: ProbeFamily,
    old: &str,
    new: &str,
    field: Option<&TypeScriptChangedField>,
    bodies: &[&str],
    check: impl FnOnce(&TsRowMissContext<'_>, &[RowEvidence<'_>]),
) -> Result<(), String> {
    let source = format!("export function price(send) {{\n  {new}\n}}\n");
    inspect_source(&source, family, old, new, field, bodies, check)
}

fn inspect_source(
    source: &str,
    family: ProbeFamily,
    old: &str,
    new: &str,
    field: Option<&TypeScriptChangedField>,
    bodies: &[&str],
    check: impl FnOnce(&TsRowMissContext<'_>, &[RowEvidence<'_>]),
) -> Result<(), String> {
    let owners = extract_owners(Path::new("src/price.ts"), source);
    let owner = owners.iter().find(|o| o.name == "price").ok_or("owner")?;
    let mut tests = String::from("import { price } from '../src/price';\n");
    for (index, body) in bodies.iter().enumerate() {
        tests.push_str(&format!("test('t{index}', () => {{\n  {body}\n}});\n"));
    }
    let tests = extract_tests(Path::new("tests/price.test.ts"), &tests);
    assert_eq!(tests.len(), bodies.len());
    let shape = TypeScriptProbeShape::new(family, DeltaKind::Value);
    let mut rows = tests
        .iter()
        .map(|test| {
            let candidate = TypeScriptRelatedCandidate::with_owner_path(
                test,
                TypeScriptRelationKind::DirectOwnerCall,
                TypeScriptOwnerPathDisposition::TrustedOwnerPath,
            );
            RowEvidence::new(candidate, Some(&shape.family))
        })
        .collect::<Vec<_>>();
    let errors = ErrorChangeFacts::read(Some(old), new).with_owner_source(
        owner.source_text.as_deref(),
        &owner.params,
        new,
    );
    let facts = typescript_missing_discriminators(&shape, 2, new, None);
    let root = tests::ts_unique_tempdir("row-discriminator")?;
    tests::ts_write_file(&root.join(&owner.file), source)?;
    let context = TsRowMissContext {
        class: &ExposureClass::WeaklyExposed,
        static_limited: false,
        probe_shape: &shape,
        line_text: new,
        owner,
        alias_map: None,
        workspace_root: Some(&root),
        credits: CreditFacts {
            mock_facts: &MockCallFacts::read(
                new,
                owner.source_text.as_deref(),
                &owner.name,
                &owner.params,
            ),
            pin_facts: &PinFacts::default(),
            push_facts: &Default::default(),
            changed_field: field,
            changed_fields: &[],
            unchanged_shorthand: None,
        },
        discriminator: facts.first(),
        error_facts: &errors,
    };
    if matches!(
        shape.family,
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion
    ) {
        let mut projected: Vec<_> = rows.iter().map(related_tests::project_row).collect();
        classifier::project_credited_mock_rows(
            &mut projected,
            &mut rows,
            context.credits.mock_facts,
        );
    }
    check(&context, &rows);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn same_return_separate_exact_broad_dynamic_and_absent_observers() -> Result<(), String> {
    inspect(
        ProbeFamily::ReturnValue,
        "return 10;",
        "return 20;",
        None,
        &[
            "expect(price()).toBe(20);",
            "expect(price()).toBeGreaterThan(0);",
            "expect(price()).toBe(compute());",
            "price();",
            "price(); expect(elsewhere()).toBeGreaterThan(0);",
        ],
        |context, rows| {
            let exact = rows[0].observation(context);
            assert_eq!(exact.sink, Sink::ConfirmedChangedSink);
            assert_eq!(exact.coverage, ExactlyDiscriminates);
            let broad = rows[1].observation(context);
            assert!(
                matches!(broad.coverage, ObservesSurfaceButNotExact(fact) if Some(fact) == context.discriminator),
                "{:?} {:?}",
                broad.coverage,
                rows[1].selection
            );
            assert_eq!(rows[2].observation(context).coverage, Unresolved);
            assert_eq!(rows[3].observation(context).coverage, NotApplicable);
            assert_eq!(rows[4].observation(context).coverage, Unresolved);
        },
    )
}

#[test]
fn mixed_assertions_project_and_explain_the_same_selected_assertion() -> Result<(), String> {
    inspect(
        ProbeFamily::ReturnValue,
        "return 10;",
        "return 20;",
        None,
        &[
            "expect(() => price()).toThrow(TypeError);\n  expect(price()).toBeGreaterThan(0);",
            "expect(price()).toBeGreaterThan(0);\n  expect(() => price()).toThrow(TypeError);",
        ],
        |context, rows| {
            let mut public: Vec<_> = rows.iter().map(related_tests::project_row).collect();
            assign_row_misses(context, rows, &mut public);
            for (row, projected) in rows.iter().zip(public) {
                let assertions = &row.candidate.test.assertions;
                assert_eq!(assertions.len(), 2);
                assert!(
                    assertions
                        .iter()
                        .any(|a| a.oracle_kind == OracleKind::ExactErrorVariant)
                );
                assert_eq!(projected.oracle_kind, OracleKind::RelationalCheck);
                assert_eq!(projected.oracle_strength, OracleStrength::Weak);
                assert!(matches!(
                    row.observation(context).coverage,
                    ObservesSurfaceButNotExact(_)
                ));
                assert_eq!(
                    projected.miss,
                    Some(crate::domain::RelatedTestMiss::WeakAssertion)
                );
                assert_eq!(projected.miss_support, None);
            }
        },
    )
}

#[test]
fn sibling_field_stays_other_sink() -> Result<(), String> {
    let field = TypeScriptChangedField {
        key: "tag".into(),
        value: "20".into(),
        old_value: "10".into(),
    };
    inspect(
        ProbeFamily::FieldConstruction,
        "return { tag: 10, id: 1 };",
        "return { tag: 20, id: 1 };",
        Some(&field),
        &[
            "expect(price().tag).toBe(20);",
            "expect(price().id).toBe(1);",
        ],
        |context, rows| {
            assert_eq!(rows[0].observation(context).coverage, ExactlyDiscriminates);
            let sibling = rows[1].observation(context);
            assert_eq!(sibling.sink, Sink::AffirmativelyOtherSink);
            assert_eq!(sibling.coverage, NotApplicable);
        },
    )
}

#[test]
fn error_variant_requires_the_same_direct_thunk() -> Result<(), String> {
    inspect(
        ProbeFamily::ErrorPath,
        "throw new TypeError('x');",
        "throw new RangeError('x');",
        None,
        &[
            "expect(() => price()).toThrow(RangeError);",
            "expect(() => price()).toThrow();",
            "price(); expect(() => other()).toThrow();",
            "expect(() => price(other())).toThrow(RangeError);",
        ],
        |context, rows| {
            assert_eq!(
                rows[0].observation(context).coverage,
                ExactlyDiscriminates,
                "{:?}",
                rows[0].selection
            );
            assert!(matches!(
                rows[1].observation(context).coverage,
                ObservesSurfaceButNotExact(_)
            ));
            assert_eq!(rows[2].observation(context).coverage, Unresolved);
            assert_eq!(rows[3].observation(context).coverage, Unresolved);
        },
    )
}

#[test]
fn error_class_alone_does_not_pin_message_containing_equality_text() -> Result<(), String> {
    inspect(
        ProbeFamily::ErrorPath,
        "throw new TypeError('a');",
        "throw new TypeError('a == b');",
        None,
        &["expect(() => price()).toThrow(TypeError);"],
        |context, rows| {
            assert!(
                matches!(
                    rows[0].observation(context).coverage,
                    ObservesSurfaceButNotExact(_)
                ),
                "{:?}",
                rows[0].selection
            );
        },
    )
}

#[test]
fn an_input_can_skip_the_owners_only_throw() -> Result<(), String> {
    inspect_source(
        "export function price(n) {\n  if (n < 0) {\n    throw new TypeError('negative');\n  }\n  return n;\n}",
        ProbeFamily::ErrorPath,
        "throw new TypeError('bad');",
        "throw new TypeError('negative');",
        None,
        &["expect(() => price(100)).toThrow(TypeError);"],
        |context, rows| {
            assert!(context.error_facts.sole_throw_site);
            assert!(context.error_facts.message_only);
            assert_eq!(rows[0].observation(context).coverage, Unresolved);
        },
    )
}

#[test]
fn only_an_aligned_effect_payload_can_pin_the_call() -> Result<(), String> {
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        inspect(
            family,
            "send(10);",
            "send(20);",
            None,
            &[
                "const send = vi.fn();\n  price(send);\n  expect(send).toHaveBeenCalledWith(20);",
                "const cb = vi.fn();\n  price(cb);\n  expect(cb).toHaveBeenCalledWith(20);",
                "const send = vi.fn();\n  price(send);\n  expect(send).toHaveBeenCalledWith(30);",
                "const cb = vi.fn();\n  expect(price(cb)).toBe(20);",
                "const send = vi.fn();\n  price(send);\n  expect(send).toHaveBeenCalledWith(20);\n  expect(other).toHaveBeenCalledWith(30);",
            ],
            |context, rows| {
                assert_eq!(
                    rows[0].observation(context).coverage,
                    ExactlyDiscriminates,
                    "{:?}",
                    rows[0].selection
                );
                assert_eq!(rows[1].observation(context).coverage, Unresolved);
                assert_eq!(rows[2].observation(context).coverage, Unresolved);
                let result = rows[3].observation(context);
                assert!(!result.sink.confirms());
                assert_eq!(rows[4].observation(context).coverage, ExactlyDiscriminates);
                assert!(!matches!(
                    result.coverage,
                    ExactlyDiscriminates | ObservesSurfaceButNotExact(_)
                ));
            },
        )?;
    }
    Ok(())
}

#[test]
fn predicate_and_unsupported_shapes_never_enter_exact_coverage() -> Result<(), String> {
    for family in [
        ProbeFamily::Predicate,
        ProbeFamily::StaticUnknown,
        ProbeFamily::MatchArm,
    ] {
        inspect(
            family,
            "return send > 2;",
            "return send >= 2;",
            None,
            &["expect(price(2)).toBe(true);"],
            |context, rows| assert_eq!(rows[0].observation(context).coverage, NotApplicable),
        )?;
    }
    Ok(())
}
