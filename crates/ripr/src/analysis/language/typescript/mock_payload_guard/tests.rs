#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;

fn called_with(target: &str, expected: &str) -> TypeScriptMockPayload {
    TypeScriptMockPayload {
        target: target.to_string(),
        expected: expected.to_string(),
        kind: TypeScriptMockPayloadKind::CalledWith,
    }
}

fn params(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

fn nested_if_owner(depth: usize, inner: &str) -> String {
    let mut src = String::from("function announce(id, send) {\n");
    for _ in 0..depth {
        src.push_str("  if (a) {\n");
    }
    src.push_str(inner);
    src.push('\n');
    for _ in 0..depth {
        src.push_str("  }\n");
    }
    src.push('}');
    src
}

fn announce_facts(owner: &str, line: &str) -> MockCallFacts {
    MockCallFacts::read(line, Some(owner), "announce", &params(&["id", "send"]))
}

const SEND_LINE: &str = "  send(\"order \" + id);";
const SEND_TEST: &str =
    "const send = jest.fn(); announce(7, send); expect(send).toHaveBeenCalledWith(\"order 7\");";

fn measure_nested_if(depth: usize) -> Result<(bool, bool, usize), String> {
    let owner = nested_if_owner(depth, SEND_LINE);
    let body = masked_owner_body(&owner)
        .ok_or_else(|| format!("nested-if owner of depth {depth} must open a body"))?;
    let _ = take_brace_work();
    let facts = announce_facts(&owner, SEND_LINE);
    let work = take_brace_work();
    let credits = facts.credits(&called_with("send", "\"order 7\""), SEND_TEST);
    Ok((credits, has_method_like_block(&body), work))
}

#[test]
fn method_like_block_allowlist_matches_known_shapes() {
    assert!(!has_method_like_block("  if (a) {\n  send(id);\n  }"));
    assert!(!has_method_like_block("  else {\n  send(id);\n  }"));
    assert!(!has_method_like_block(
        "  try {\n  send(id);\n  } finally {\n  }"
    ));
    assert!(!has_method_like_block("  const o = { a: 1, b: [2] };"));
    assert!(!has_method_like_block("  return { a: 1 };"));
    assert!(!has_method_like_block("  log(`${id}`);"));
    assert!(has_method_like_block(
        "  const h = { run(x) {\n  send(id);\n  } };"
    ));
    assert!(has_method_like_block(
        "  const h = { catch(e) {\n  send(id);\n  } };"
    ));
    assert!(has_method_like_block(
        "  const h = { run(x): typeof cfg.try {\n  send(id);\n  } };"
    ));
    assert!(!has_method_like_block(
        &("  if (a) {\n".repeat(8) + "  send(id);\n" + &"  }\n".repeat(8))
    ));
}

#[test]
fn nested_if_owner_still_credits_a_literal_mock_payload() -> Result<(), String> {
    let (credits, method_like, _) = measure_nested_if(8)?;
    if method_like {
        return Err("nested if blocks must not read as methods".into());
    }
    if !credits {
        return Err("a once-run nested if owner must still credit".into());
    }
    Ok(())
}

#[test]
fn nested_method_shorthand_still_refuses_credit() -> Result<(), String> {
    let owner = nested_if_owner(
        8,
        "  const h = { run(x) {\n  send(\"order \" + id);\n  } };",
    );
    let body = masked_owner_body(&owner).ok_or("method-shorthand owner must open a body")?;
    let facts = announce_facts(&owner, SEND_LINE);
    if !has_method_like_block(&body) {
        return Err("method shorthand inside nested ifs must stay method-like".into());
    }
    if facts.credits(&called_with("send", "\"order 7\""), SEND_TEST) {
        return Err("a method shorthand that may rerun the call must not credit".into());
    }
    Ok(())
}

#[test]
fn nested_if_method_like_scan_is_near_linear_in_depth() -> Result<(), String> {
    let (credits_small, method_like_small, work_small) = measure_nested_if(500)?;
    let (credits_large, method_like_large, work_large) = measure_nested_if(2000)?;
    if method_like_small || method_like_large {
        return Err("nested if blocks at large depth must not read as methods".into());
    }
    if !credits_small || !credits_large {
        return Err("a once-run nested if owner must still credit at large depth".into());
    }
    if work_small == 0 || work_large <= work_small {
        return Err(format!(
            "the scan must record work at both depths (small={work_small}, large={work_large})"
        ));
    }
    // 4× depth would be ~16× work if each `{` still walked every
    // enclosing brace. A 6× cap leaves room for linear scan of a
    // longer body without accepting the quadratic walk.
    if work_large > work_small.saturating_mul(6) {
        return Err(format!(
            "work must stay near-linear: 500-deep={work_small}, 2000-deep={work_large}"
        ));
    }
    Ok(())
}
