//! #6594. Explain what a test observes without granting a new oracle.
use super::nested_callback_tests::settings_finding_in;
use super::*;

fn price(label: &str, import: &str, body: &str) -> Result<Finding, String> {
    let test = format!(
        "import {{ price }} from '../src/settings';\n{import}\ntest('p', async () => {{\n  {body}\n}});"
    );
    settings_finding_in(
        label,
        "export function price(amount: number) {\n  return amount - 20;\n}\n",
        (2, "  return amount - 20;"),
        &test,
        "  return amount - 10;",
    )
}

#[test]
fn chai_type_checks_are_unsupported_matchers_instead_of_helpers() -> Result<(), String> {
    for terminal in ["a", "an"] {
        let finding = price(
            "chai-type-check",
            "import { expect } from 'chai';",
            &format!("expect(price(150)).to.be.{terminal}('number');"),
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed);
        assert_evidence_contains(
            &finding,
            "typescript_custom_matcher_unresolved at tests/settings.test.ts:4",
        );
        assert_evidence_contains(&finding, &format!(".{terminal}(...)"));
        assert_evidence_lacks(&finding, "typescript_oracle_helper_gated");
    }
    let helper = price("real-helper", "", "expectPrice(price(150));")?;
    assert_evidence_contains(&helper, "typescript_oracle_helper_gated");
    assert_evidence_lacks(&helper, "typescript_custom_matcher_unresolved");
    Ok(())
}

/// #21732 reads the assertion when the file imports Testing Library's
/// `waitFor`; a global one promises no such contract and is still disclosed,
/// and so is a check an early attempt can satisfy.
#[test]
fn an_awaited_wait_for_ripr_cannot_read_is_disclosed() -> Result<(), String> {
    let library = "import { waitFor } from '@testing-library/dom';";
    for (import, matcher) in [("", "toBe(130)"), (library, "not.toBe(140)")] {
        let finding = price(
            "wait-for",
            import,
            &format!("await waitFor(() =>\n    expect(price(150)).{matcher});"),
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{import}");
        assert_evidence_contains(&finding, "waitFor");
        assert_evidence_contains(
            &finding,
            "typescript_test_extraction_partial at tests/settings.test.ts:5",
        );
    }
    let read = price(
        "wait-for-read",
        library,
        "await waitFor(() =>\n    expect(price(150)).toBe(130));",
    )?;
    assert_eq!(read.class, ExposureClass::Exposed);
    assert_evidence_lacks(&read, "typescript_test_extraction_partial");
    Ok(())
}

#[test]
fn similar_text_and_unrelated_callbacks_do_not_create_disclosures() -> Result<(), String> {
    for body in [
        "price(150); // await waitFor(() => expect(price(150)).toBe(130))",
        "price(150); await waitFor(() => expect(other()).toBe(130));",
        "price(150); await waitFor(() => 'expect(price(150)).toBe(130)');",
        "await waitFor(() => price(150));",
        "await waitFor(() => expect(price(150)));",
        "expect(price(150)).toBe(130);",
        "expect(price(150)).to.be.a('number');",
    ] {
        let finding = price("no-disclosure", "", body)?;
        assert_evidence_lacks(&finding, "typescript_test_extraction_partial");
        assert_evidence_lacks(&finding, "typescript_custom_matcher_unresolved");
    }
    Ok(())
}

#[test]
fn literal_errors_keep_their_own_expected_payload_and_have_high_confidence() -> Result<(), String> {
    for (assertion, expected) in [
        (
            "expect(() => parse('')).toThrow('blank')",
            OracleConfidence::High,
        ),
        (
            "expect(() => parse('')).toThrowError('blank')",
            OracleConfidence::High,
        ),
        (
            "await expect(parse('')).rejects.toThrow('blank')",
            OracleConfidence::High,
        ),
        (
            "expect(() => parse('')).toThrow(ParseError)",
            OracleConfidence::Medium,
        ),
        (
            "expect(() => parse('')).toThrow(/^blank$/)",
            OracleConfidence::Medium,
        ),
        (
            "expect(() => parse('')).not.toThrow('blank')",
            OracleConfidence::Low,
        ),
    ] {
        let source = format!("test('p', async () => {{ {assertion}; }});");
        let tests = extract_tests(Path::new("tests/settings.test.ts"), &source);
        let [test] = tests.as_slice() else {
            return Err(source);
        };
        let [actual] = test.assertions.as_slice() else {
            return Err(source);
        };
        assert_eq!(actual.oracle_confidence, expected, "{assertion}");
        assert!(actual.expected_value_or_variant.is_none());
    }
    Ok(())
}

#[test]
fn known_shadows_and_incomplete_matchers_do_not_claim_runner_semantics() -> Result<(), String> {
    for prefix in [
        "function expect(x:number) { return {toBe(_y:number){}} }",
        "async function waitFor(f:()=>unknown) { f() }",
        "import { inspect as expect } from './custom';",
        "import { waitFor } from './custom';",
        "import type { expect } from 'vitest';",
    ] {
        let finding = price(
            "shadow",
            prefix,
            "await waitFor(() => expect(price(150)).toBe(130));",
        )?;
        assert_evidence_lacks(&finding, "typescript_test_extraction_partial");
    }
    let finding = price(
        "incomplete",
        "import { expect } from 'chai';",
        "expect(price(150)).to.be.a();",
    )?;
    assert_evidence_lacks(&finding, "typescript_custom_matcher_unresolved");
    Ok(())
}

#[test]
fn chai_literal_messages_get_high_confidence_without_promoting_classes() -> Result<(), String> {
    for (payload, confidence) in [
        ("'blank'", OracleConfidence::High),
        ("ParseError", OracleConfidence::Medium),
        ("ParseError, 'blank'", OracleConfidence::Medium),
    ] {
        let source = format!(
            "import {{ expect }} from 'chai';\nit('p', () => {{ expect(() => parse('')).to.throw({payload}); }});"
        );
        let tests = extract_tests(Path::new("tests/settings.test.ts"), &source);
        let [test] = tests.as_slice() else {
            return Err(source);
        };
        let [actual] = test.assertions.as_slice() else {
            return Err(source);
        };
        assert_eq!(actual.oracle_confidence, confidence, "{payload}");
        assert!(actual.expected_value_or_variant.is_none());
    }
    Ok(())
}
