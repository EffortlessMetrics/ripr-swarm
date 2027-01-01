#![cfg(not(ripr_lib_test_skip = "output"))]
#[test]
fn editor_plain_stop_condition_rewrites_exactly_one_producer_entry() {
    // The LSP renders the producer's stop conditions through
    // `plain_stop_condition` (#12214). If the producer wording drifts, the
    // rewrite silently stops applying; this pins the pair.
    let produced = stop_conditions(
        &ProbeFamily::Predicate,
        "amount == threshold",
        "python -m pytest tests/test_pricing.py::test_boundary",
    );
    let rendered: Vec<String> = produced
        .iter()
        .map(|text| crate::output::human::plain_stop_condition(text))
        .collect();
    let changed: Vec<&String> = produced
        .iter()
        .zip(&rendered)
        .filter(|(before, after)| before != after)
        .map(|(before, _)| before)
        .collect();
    assert_eq!(changed.len(), 1, "changed entries: {changed:?}");
    assert!(changed[0].contains("discriminator"));
    assert!(rendered.iter().all(|text| !text.contains("discriminator")));
}

use super::{
    parse_exception_discriminator, pytest_boundary_parametrization, pytest_exception_assertion,
    recommended_test_shape, stop_conditions, suggested_assertion, unittest_exception_assertion,
};
use crate::domain::ProbeFamily;

#[test]
fn native_route_refuses_disagreeing_or_escaping_test_identity() {
    let route = super::native_pytest_route_parts;
    let file = "tests/test_order.py";
    let node = "tests/test_order.py::test_total";
    let raw = "python -m pytest tests/test_order.py::test_total";
    #[cfg(any(feature = "lang-python", feature = "lang-rust"))]
    assert!(
        route(
            "tests/test_order.py",
            "tests/test_order.py::test_café",
            "python -m pytest tests/test_order.py::test_café",
            "test_café",
            false,
            false
        )
        .is_some()
    );
    #[cfg(not(any(feature = "lang-python", feature = "lang-rust")))]
    assert!(
        route(
            "tests/test_order.py",
            "tests/test_order.py::test_café",
            "python -m pytest tests/test_order.py::test_café",
            "test_café",
            false,
            false
        )
        .is_none()
    );
    assert!(
        route(
            file,
            "tests/test_order.py::$(touch x)::test_total",
            "python -m pytest tests/test_order.py::$(touch x)::test_total",
            "test_total",
            false,
            true
        )
        .is_none()
    );
    assert!(route(file, node, raw, "test_total", false, false).is_some());
    assert!(route(file, node, raw, "test_other", false, false).is_none());
    assert!(
        route(
            file,
            node,
            "python -m pytest tests/test_order.py::test_other",
            "test_total",
            false,
            false
        )
        .is_none()
    );
    assert!(
        route(
            file,
            "tests/test_other.py::test_total",
            raw,
            "test_total",
            false,
            false
        )
        .is_none()
    );
    assert!(
        route(
            "../test_order.py",
            "../test_order.py::test_total",
            "python -m pytest ../test_order.py::test_total",
            "test_total",
            false,
            false
        )
        .is_none()
    );
    let class_node = "tests/test_order.py::TestOther::test_total";
    let class_raw = "python -m pytest tests/test_order.py::TestOther::test_total";
    assert!(route(file, class_node, class_raw, "test_total", false, false).is_none());
    assert!(route(file, class_node, class_raw, "test_total", false, true).is_some());
    assert!(
        route(
            "tests/my file.py",
            "tests/my file.py::test_total",
            r#"python -m pytest "tests/my file.py::test_total""#,
            "test_total",
            true,
            true
        )
        .is_some()
    );
}

#[test]
fn native_route_runs_the_producer_selected_interpreter_only() -> Result<(), String> {
    let route = super::native_pytest_route_parts;
    let file = "tests/test_order.py";
    let node = "tests/test_order.py::test_total";
    for program in ["python", ".venv/bin/python", "venv/bin/python"] {
        let raw = format!("{program} -m pytest {node}");
        let parts = route(file, node, &raw, "test_total", false, false)
            .ok_or_else(|| format!("`{raw}` must give a native route"))?;
        assert_eq!(parts.program, program);
        assert_eq!(parts.args, ["-m", "pytest", node]);
    }
    for raw in [
        "python3 -m pytest tests/test_order.py::test_total",
        "/tmp/evil/bin/python -m pytest tests/test_order.py::test_total",
        "../.venv/bin/python -m pytest tests/test_order.py::test_total",
    ] {
        assert!(
            route(file, node, raw, "test_total", false, false).is_none(),
            "{raw}"
        );
    }
    Ok(())
}

#[test]
fn exception_assertion_uses_matching_message_when_available() {
    assert_eq!(
        pytest_exception_assertion("raises ValueError matching \"positive required\""),
        "with pytest.raises(ValueError, match=\"positive required\"): ..."
    );
}

/// #20254: a discriminator that names only the exception still names it.
#[test]
fn exception_assertion_names_the_exception_without_a_message() {
    assert_eq!(
        pytest_exception_assertion("raises TooLongError"),
        "with pytest.raises(TooLongError): ..."
    );
    assert_eq!(
        unittest_exception_assertion("raises TypeError"),
        "with self.assertRaises(TypeError): ..."
    );
    for unnamed in [
        "message \"end must be\"",
        "raises make_error(1)",
        "raises err",
        "raises errors.make",
        "raises self.Error",
        "raises ctx.Error",
        "raises NOT_FOUND",
        "raises Err",
        "raises 1Error",
        "raises ",
    ] {
        assert_eq!(
            pytest_exception_assertion(unnamed),
            "with pytest.raises(<expected exception>): ...",
            "{unnamed}"
        );
    }
}

#[test]
fn exception_discriminator_parse_rejects_non_exception_text() {
    assert!(parse_exception_discriminator("amount == threshold").is_none());
}

#[test]
fn side_effect_test_shape_specializes_cli_exit_and_output_cards() {
    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::SideEffect,
            "exit_code == 2",
            "pytest tests/test_cli.py::test_cli_smoke",
            "strengthen_existing_test",
        ),
        "Strengthen the existing pytest CLI exit-code assertion for `exit_code == 2`."
    );
    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::SideEffect,
            "output contains \"shipment queued\"",
            "pytest tests/test_cli.py::test_cli_smoke",
            "strengthen_existing_test",
        ),
        "Strengthen the existing pytest CLI output assertion for `output contains \"shipment queued\"`."
    );
    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::CallDeletion,
            "log contains \"shipment queued\"",
            "python -m unittest tests.test_cli.TestCli.test_cli_smoke",
            "add_or_strengthen_test",
        ),
        "Add or strengthen a unittest output/log/call-effect assertion for `log contains \"shipment queued\"`."
    );
}

#[test]
fn field_cards_suggest_direct_assertion_shapes() {
    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::FieldConstruction,
            "status == \"paid\"",
            "pytest tests/test_invoice.py::test_invoice_payload_smoke",
            "strengthen_existing_test",
        ),
        "Strengthen the existing pytest returned mapping field assertion for `status == \"paid\"`."
    );
    assert_eq!(
        suggested_assertion(
            &ProbeFamily::FieldConstruction,
            "status == \"paid\"",
            "pytest tests/test_invoice.py::test_invoice_payload_smoke",
        ),
        "Assert the returned mapping field directly, e.g. `assert result[\"status\"] == \"paid\"`."
    );
    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::FieldConstruction,
            "result.active == True",
            "pytest tests/test_users.py::test_build_user_smoke",
            "strengthen_existing_test",
        ),
        "Strengthen the existing pytest returned object field assertion for `result.active == True`."
    );
    assert_eq!(
        suggested_assertion(
            &ProbeFamily::FieldConstruction,
            "result.active == True",
            "pytest tests/test_users.py::test_build_user_smoke",
        ),
        "Assert the object field directly: `assert result.active == True`."
    );
    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::FieldConstruction,
            "response.json()[\"detail\"] == \"coupon expired\"",
            "pytest tests/test_checkout.py::test_expired_coupon_response_smoke",
            "strengthen_existing_test",
        ),
        "Strengthen the existing pytest response JSON field assertion for `response.json()[\"detail\"] == \"coupon expired\"`."
    );
    assert_eq!(
        suggested_assertion(
            &ProbeFamily::FieldConstruction,
            "response.status_code == 422",
            "pytest tests/test_checkout.py::test_expired_coupon_response_smoke",
        ),
        "Assert the response field directly: `assert response.status_code == 422`."
    );
}

#[test]
fn field_cards_cover_response_object_and_fallback_assertion_shapes() {
    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::FieldConstruction,
            "response.status_code == 422",
            "pytest tests/test_checkout.py::test_expired_coupon_response_smoke",
            "strengthen_existing_test",
        ),
        "Strengthen the existing pytest response status-code assertion for `response.status_code == 422`."
    );
    assert_eq!(
        suggested_assertion(
            &ProbeFamily::FieldConstruction,
            "response.json()[\"detail\"] == \"coupon expired\"",
            "pytest tests/test_checkout.py::test_expired_coupon_response_smoke",
        ),
        "Assert the response field directly: `assert response.json()[\"detail\"] == \"coupon expired\"`."
    );
    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::FieldConstruction,
            "order.total == 42",
            "pytest tests/test_order.py::test_total_smoke",
            "strengthen_existing_test",
        ),
        "Strengthen the existing pytest object field assertion for `order.total == 42`."
    );
    assert_eq!(
        suggested_assertion(
            &ProbeFamily::FieldConstruction,
            "self.total == 42",
            "pytest tests/test_order.py::test_total_smoke",
        ),
        "Assert the observed instance field directly, e.g. `assert <instance>.total == 42`."
    );
    assert_eq!(
        suggested_assertion(
            &ProbeFamily::FieldConstruction,
            "order.total == 42",
            "pytest tests/test_order.py::test_total_smoke",
        ),
        "Assert the field on the test's own object, e.g. `assert <object>.total == 42`; `order` is its name in the changed code."
    );
    assert_eq!(
        suggested_assertion(
            &ProbeFamily::FieldConstruction,
            "payload contains expected detail",
            "pytest tests/test_order.py::test_total_smoke",
        ),
        "Assert the returned object or field satisfies `payload contains expected detail`."
    );
}

#[test]
fn pytest_boundary_cards_suggest_parametrized_rows_without_expected_values() {
    let candidate = pytest_boundary_parametrization(
        "amount == threshold",
        "pytest tests/test_discount.py::test_apply_discount_smoke",
    );
    assert_eq!(
        candidate
            .as_ref()
            .map(|candidate| candidate.input_name.as_str()),
        Some("amount")
    );
    assert_eq!(
        candidate.as_ref().map(|candidate| candidate.below.as_str()),
        Some("threshold - 1")
    );
    assert_eq!(
        candidate.as_ref().map(|candidate| candidate.equal.as_str()),
        Some("amount == threshold")
    );
    assert_eq!(
        candidate.as_ref().map(|candidate| candidate.above.as_str()),
        Some("threshold + 1")
    );

    assert_eq!(
        recommended_test_shape(
            &ProbeFamily::Predicate,
            "amount == threshold",
            "pytest tests/test_discount.py::test_apply_discount_smoke",
            "strengthen_existing_test",
        ),
        "Strengthen the existing pytest boundary assertion for `amount == threshold`. Keep the equality case as the minimum repair; optional pytest parameterization can add `threshold - 1`, `threshold`, and `threshold + 1` rows when expected values are clear."
    );
    assert_eq!(
        suggested_assertion(
            &ProbeFamily::Predicate,
            "amount == threshold",
            "pytest tests/test_discount.py::test_apply_discount_smoke",
        ),
        "Assert the owner result or effect at `amount == threshold` first. Optional pytest shape: @pytest.mark.parametrize(\"amount, expected\", [(threshold - 1, ...), (threshold, ...), (threshold + 1, ...)]); fill expected values from domain behavior only."
    );
    assert!(
        stop_conditions(
            &ProbeFamily::Predicate,
            "amount == threshold",
            "pytest tests/test_discount.py::test_apply_discount_smoke",
        )
        .iter()
        .any(|condition| condition.contains("below/above rows"))
    );
    assert!(
        stop_conditions(
            &ProbeFamily::FieldConstruction,
            "result.active == True",
            "pytest tests/test_users.py::test_build_user_smoke",
        )
        .iter()
        .any(|condition| condition.contains("constructor keyword"))
    );
}

#[test]
fn pytest_boundary_parametrization_fails_closed_for_unclear_values() {
    assert!(
        pytest_boundary_parametrization(
            "amount == calculate_threshold()",
            "pytest tests/test_discount.py::test_apply_discount_smoke",
        )
        .is_none()
    );
    assert!(
        pytest_boundary_parametrization(
            "amount == threshold",
            "python -m unittest tests.test_discount.TestDiscount.test_boundary",
        )
        .is_none()
    );
}

#[test]
fn pytest_boundary_rows_remain_distinct_at_i64_limits() -> Result<(), String> {
    for (boundary, below, above) in [
        ("20", "19", "21"),
        (
            "9223372036854775807",
            "9223372036854775806",
            "9223372036854775808",
        ),
        (
            "-9223372036854775808",
            "-9223372036854775809",
            "-9223372036854775807",
        ),
    ] {
        let discriminator = format!("units == {boundary}");
        let command = "python -m pytest tests/test_pricing.py::test_price";
        let candidate = pytest_boundary_parametrization(&discriminator, command)
            .ok_or_else(|| format!("no pytest guidance for {discriminator}"))?;
        assert_eq!(candidate.below, below);
        assert_eq!(candidate.equal_value, boundary);
        assert_eq!(candidate.above, above);
        let rendered = suggested_assertion(&ProbeFamily::Predicate, &discriminator, command);
        assert!(
            rendered.contains(&format!(
                "[({below}, ...), ({boundary}, ...), ({above}, ...)]"
            )),
            "{rendered}"
        );
    }
    Ok(())
}
