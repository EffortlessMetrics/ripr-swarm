//! #19409: the bound-receiver credit is withheld when the changed line is a
//! field store the result does not carry, or the test replaces the method.
use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{
    FieldStoreCarry, assertion_reads_field, field_store_carry, test_replaces_method,
    unreturned_field_store,
};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const REASON: &str = "strong_oracle_observes_owner_method_on_bound_receiver";

const LEDGER: &str = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def add(self, amount):\n        self.total += amount * 2\n        return amount\n";
const LEDGER_OLD: &str = "        self.total += amount";
const READBACK: &str = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def add(self, amount):\n        self.total += amount * 2\n        return self.total\n";
const RETURNING: &str = "class Counter:\n    def bump(self, by):\n        return by + 2\n";

fn classify(
    source: &str,
    module: &str,
    class_import: &str,
    old: &str,
    body: &str,
) -> Result<Finding, String> {
    let path = format!("src/{module}.py");
    let owners = extract_owners(Path::new(&path), source);
    let tests = extract_tests(
        Path::new(&format!("tests/test_{module}.py")),
        &format!("from src.{module} import {class_import}\n\n\ndef test_it():\n{body}\n"),
    );
    assert_eq!(tests.len(), 1, "fixture must parse exactly one test");
    let (changed, text) = source
        .lines()
        .enumerate()
        .find(|(_, line)| {
            let line = line.trim_start();
            line.starts_with("self.total +=")
                || line.starts_with("self.total[")
                || line.starts_with("self.items[")
                || line.trim() == "return by + 2"
        })
        .ok_or("fixture must carry the changed line")?;
    classify_change_with_source(
        Path::new(&path),
        changed + 1,
        text,
        Some(old),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the change should classify".to_string())
}

fn ledger(source: &str, body: &str) -> Result<Finding, String> {
    classify(source, "ledger", "Ledger", LEDGER_OLD, body)
}

fn counter(body: &str) -> Result<Finding, String> {
    classify(
        RETURNING,
        "counter",
        "Counter",
        "        return by + 1",
        body,
    )
}

fn assert_credited_by_receiver(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.alignment_reason.as_deref(), Some(REASON));
}

fn assert_withheld(finding: &Finding) {
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_ne!(finding.alignment_reason.as_deref(), Some(REASON));
}

#[test]
fn a_returned_value_that_cannot_carry_a_field_store_is_not_credited() -> Result<(), String> {
    for body in [
        "    ledger = Ledger()\n    assert ledger.add(3) == 3",
        "    ledger = Ledger()\n    added = ledger.add(3)\n    assert added == 3",
    ] {
        assert_withheld(&ledger(LEDGER, body)?);
    }
    Ok(())
}

#[test]
fn a_field_store_the_return_reads_keeps_its_credit() -> Result<(), String> {
    assert_credited_by_receiver(&ledger(
        READBACK,
        "    ledger = Ledger()\n    assert ledger.add(3) == 6",
    )?);
    Ok(())
}

const LOCAL_FLOW: &str = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def add(self, amount):\n        self.total += amount * 2\n        t = self.total\n        return t\n";

fn ledger_with(extra: &str, tail: &str) -> String {
    format!(
        "class Ledger:\n    def __init__(self):\n        self.total = 0\n        self.log = []\n        self.items = {{}}\n\n    def add(self, amount):\n{extra}{tail}"
    )
}

const ASSERT_RETURN: &str = "    ledger = Ledger()\n    assert ledger.add(3) == 3";

#[test]
fn a_read_on_a_line_that_cannot_reach_the_result_does_not_keep_credit() -> Result<(), String> {
    // 1A: a read on a non-return line.
    let source = ledger_with(
        "        self.total += amount * 2\n        self.log.append(self.total)\n",
        "        return amount\n",
    );
    assert_withheld(&ledger(&source, ASSERT_RETURN)?);
    Ok(())
}

#[test]
fn a_second_augmented_store_is_not_a_read() -> Result<(), String> {
    // 1B
    let source = ledger_with(
        "        self.total += amount * 2\n        self.total += 1\n",
        "        return amount\n",
    );
    assert_withheld(&ledger(&source, ASSERT_RETURN)?);
    Ok(())
}

#[test]
fn a_string_or_comment_mention_is_not_a_read() -> Result<(), String> {
    // 1C
    let source = ledger_with(
        "        self.total += amount * 2\n        print(\"self.total changed\")\n        # self.total\n",
        "        return amount\n",
    );
    assert_withheld(&ledger(&source, ASSERT_RETURN)?);
    Ok(())
}

#[test]
fn a_local_read_back_through_the_return_keeps_its_credit() -> Result<(), String> {
    assert_credited_by_receiver(&ledger(
        LOCAL_FLOW,
        "    ledger = Ledger()\n    assert ledger.add(3) == 6",
    )?);
    Ok(())
}

#[test]
fn a_subscript_store_the_result_does_not_carry_is_not_credited() -> Result<(), String> {
    // 2
    for store in [
        "        self.items[amount] = amount * 2\n",
        "        self.total[1] = amount * 2\n",
        "        self.total[1] += amount * 2\n",
    ] {
        let source = ledger_with(store, "        return amount\n");
        assert_withheld(&ledger(&source, ASSERT_RETURN)?);
    }
    // The same store read back by the return keeps its credit.
    let source = ledger_with(
        "        self.items[amount] = amount * 2\n",
        "        return self.items[amount]\n",
    );
    assert_credited_by_receiver(&ledger(
        &source,
        ASSERT_RETURN.replace("== 3", "== 6").as_str(),
    )?);
    Ok(())
}

#[test]
fn a_changed_return_expression_keeps_its_credit() -> Result<(), String> {
    assert_credited_by_receiver(&counter("    c = Counter()\n    assert c.bump(3) == 5")?);
    Ok(())
}

#[test]
fn a_field_asserted_through_its_own_read_back_is_not_taken_by_this_branch() -> Result<(), String> {
    let finding = ledger(
        LEDGER,
        "    ledger = Ledger()\n    ledger.add(3)\n    assert ledger.total == 6",
    )?;
    assert_ne!(finding.alignment_reason.as_deref(), Some(REASON));
    Ok(())
}

#[test]
fn a_method_replaced_on_the_instance_is_not_credited() -> Result<(), String> {
    for body in [
        "    c = Counter()\n    c.bump = lambda by: 5\n    assert c.bump(3) == 5",
        "    c = Counter()\n    c.bump = lambda by: 5\n    got = c.bump(3)\n    assert got == 5",
        "    c = Counter()\n    setattr(c, \"bump\", lambda by: 5)\n    assert c.bump(3) == 5",
        "    c = Counter()\n    c.bump, c.x = (lambda by: 5), 1\n    assert c.bump(3) == 5",
        // #19495 item 3.
        "    c = Counter()\n    c.__dict__['bump'] = lambda by: 5\n    assert c.bump(3) == 5",
        "    c = Counter()\n    vars(c)['bump'] = lambda by: 5\n    assert c.bump(3) == 5",
        "    c = Counter()\n    name = 'bump'\n    setattr(c, name, lambda by: 5)\n    assert c.bump(3) == 5",
    ] {
        assert_withheld(&counter(body)?);
    }
    Ok(())
}

#[test]
fn the_field_store_rule_reads_the_owner_body() -> Result<(), String> {
    let at = |source: &str, line: usize| -> Result<bool, String> {
        let owners = extract_owners(Path::new("src/ledger.py"), source);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "add")
            .ok_or("expected the add owner")?;
        let text = source.lines().nth(line - 1).ok_or("expected the line")?;
        Ok(unreturned_field_store(source, owner, line, text))
    };
    assert!(at(LEDGER, 6)?);
    assert!(!at(READBACK, 6)?);
    // `return self` can carry any field.
    assert!(!at(LOCAL_FLOW, 6)?);
    assert!(!at(&LEDGER.replace("return amount", "return self"), 6)?);
    // A store of another field, or a changed return line, is not this shape.
    assert!(!at(LEDGER, 7)?);
    assert!(!at(LEDGER, 3)?);
    Ok(())
}

#[test]
fn replacement_is_read_from_the_test_body() -> Result<(), String> {
    let replaces = |body: &str, method: &str| -> Result<bool, String> {
        let tests = extract_tests(
            Path::new("tests/test_c.py"),
            &format!("def test_it():\n{body}\n"),
        );
        let test = tests.first().ok_or("expected a test")?;
        Ok(test_replaces_method(test, method))
    };
    assert!(replaces("    c.bump = lambda by: 5", "bump")?);
    assert!(replaces("    c.__class__ = Fake", "bump")?);
    assert!(replaces(
        "    setattr(Counter.bump, '__code__', code)",
        "bump"
    )?);
    assert!(replaces("    monkeypatch.setattr(c, 'bump', f)", "bump")?);
    assert!(replaces(
        "    with patch.object(c, \"bump\"):\n        pass",
        "bump"
    )?);
    // 3: a tuple, list or starred target.
    assert!(replaces("    c.bump, c.x = (lambda by: 5), 1", "bump")?);
    assert!(replaces("    [c.x, c.bump] = 1, 2", "bump")?);
    assert!(replaces("    *c.bump, c.x = 1, 2", "bump")?);
    assert!(replaces("    c.bump += 1", "bump")?);
    // 4: a multi-line patch, a dotted patch target, a decorator.
    assert!(replaces(
        "    with patch.object(\n        c,\n        \"bump\",\n    ):\n        pass",
        "bump"
    )?);
    assert!(replaces("    mocker.patch(\"pkg.Counter.bump\")", "bump")?);
    assert!(!replaces(
        "    mocker.patch(\"pkg.Counter.bumped\")",
        "bump"
    )?);
    assert!(!replaces("    print(\"c.bump = 1\")", "bump")?);
    assert!(!replaces("    assert c.bump(3) == 5", "bump")?);
    assert!(!replaces("    assert c.bump == 5", "bump")?);
    assert!(!replaces("    c.bump_all = 1", "bump")?);
    assert!(!replaces("    c.other = lambda: 1", "bump")?);
    // Devin 3: a call whose name merely contains `patch` is not a patch API.
    assert!(!replaces(
        "    assert d.dispatch('bump') == 'Bump'",
        "bump"
    )?);
    assert!(replaces("    mocker.patch.object(c, 'bump')", "bump")?);
    assert!(replaces("    object.__setattr__(c, 'bump', f)", "bump")?);
    // #19495 item 3: the instance dict, a patch keyword, and a setattr whose
    // name ripr cannot read.
    assert!(replaces("    c.__dict__['bump'] = lambda by: 5", "bump")?);
    assert!(replaces("    vars(c)[\"bump\"] = lambda by: 5", "bump")?);
    assert!(replaces("    c.__dict__[name] = lambda by: 5", "bump")?);
    assert!(replaces(
        "    patch.multiple(c, bump=lambda by: 5)",
        "bump"
    )?);
    assert!(replaces(
        "    with patch.multiple(c, bump=f, other=g):\n        pass",
        "bump"
    )?);
    assert!(replaces("    setattr(c, name, lambda by: 5)", "bump")?);
    assert!(replaces("    monkeypatch.setattr(c, name, f)", "bump")?);
    // #19495: a call that writes the instance dict.
    assert!(replaces(
        "    c.__dict__.update(bump=lambda by: 5)",
        "bump"
    )?);
    assert!(replaces("    vars(c).update({'bump': f})", "bump")?);
    assert!(replaces("    c.__dict__.update({name: f})", "bump")?);
    assert!(replaces("    c.__dict__.update(**stubs)", "bump")?);
    assert!(replaces("    c.__dict__.update(stubs)", "bump")?);
    assert!(replaces("    c.__dict__.setdefault('bump', f)", "bump")?);
    assert!(!replaces("    c.__dict__.update(other=1)", "bump")?);
    assert!(!replaces("    vars(c).update({'other': 1})", "bump")?);
    assert!(!replaces("    c.__dict__.setdefault('other', 1)", "bump")?);
    assert!(!replaces("    d.update(bump=1)", "bump")?);
    assert!(!replaces("    c.__dict__.get('bump')", "bump")?);
    assert!(!replaces("    c.__dict__['other'] = 1", "bump")?);
    assert!(!replaces("    c.__dict__[0] = 1", "bump")?);
    assert!(!replaces("    d['bump'] = 1", "bump")?);
    assert!(!replaces("    vars(c, d)['bump'] = 1", "bump")?);
    assert!(!replaces("    patch.multiple(c, other=f)", "bump")?);
    assert!(!replaces("    build(c, bump=1)", "bump")?);
    assert!(!replaces("    patch.dict(settings, bump=True)", "bump")?);
    assert!(!replaces(
        "    mp.setattr(c, name=\"offset\", value=2)",
        "bump"
    )?);
    assert!(replaces(
        "    mp.setattr(c, name=\"bump\", value=2)",
        "bump"
    )?);
    assert!(replaces("    mp.setattr(c, name=attr, value=2)", "bump")?);
    assert!(!replaces("    setattr(c, 'other', f)", "bump")?);
    assert!(!replaces(
        "    monkeypatch.setattr('pkg.Counter.other', f)",
        "bump"
    )?);
    assert!(replaces(
        "    monkeypatch.setattr('pkg.Counter.bump', f)",
        "bump"
    )?);
    Ok(())
}

const EARLY_BODY: &str = "    c = Ledger()\n    r = c.add(3)\n    assert r == 3";

#[test]
fn a_return_before_the_store_in_source_order_does_not_keep_credit() -> Result<(), String> {
    // Review round 2, repro 1: a guard clause reads the field before the store.
    let source = ledger_with(
        "        if amount > 100:\n            return self.total\n        self.total += amount * 3\n",
        "        return amount\n",
    );
    assert_withheld(&ledger(&source, EARLY_BODY)?);
    // The local path: the read is assigned before the store.
    let source = ledger_with(
        "        t = self.total\n        self.total += amount * 3\n",
        "        return t\n",
    );
    assert_withheld(&ledger(&source, EARLY_BODY)?);
    // A yield before the store, outside any loop, cannot see it either.
    let source = ledger_with(
        "        yield self.total\n        self.total += amount * 3\n",
        "        return amount\n",
    );
    assert_withheld(&ledger(&source, EARLY_BODY)?);
    Ok(())
}

#[test]
fn an_unconditional_loop_body_return_before_the_store_does_not_keep_credit() -> Result<(), String> {
    // Review round 2, repro 2: the return ends the first iteration, so the
    // store below it never feeds a later iteration's read.
    let source = ledger_with(
        "        for i in range(2):\n            return self.total\n            self.total += amount * 3\n",
        "        return amount\n",
    );
    assert_withheld(&ledger(&source, EARLY_BODY)?);
    Ok(())
}

#[test]
fn a_return_after_the_store_keeps_its_credit_despite_an_earlier_guard() -> Result<(), String> {
    let source = ledger_with(
        "        if amount > 100:\n            return amount\n        self.total += amount * 3\n",
        "        return self.total\n",
    );
    assert_credited_by_receiver(&ledger(
        &source,
        EARLY_BODY.replace("== 3", "== 9").as_str(),
    )?);
    Ok(())
}

#[test]
fn a_conditional_read_earlier_in_the_same_loop_is_not_credited() -> Result<(), String> {
    // A later iteration could read what an earlier one stored, but deciding
    // whether the loop iterates again after the store was unsound in review
    // (rounds 5 to 7), so a read above the store is not credited (a
    // documented over-withhold).
    let source = ledger_with(
        "        for i in range(2):\n            if i > 0:\n                return self.total\n            self.total += amount * 3\n",
        "        return amount\n",
    );
    assert_withheld(&ledger(
        &source,
        EARLY_BODY.replace("== 3", "== 9").as_str(),
    )?);
    Ok(())
}

/// `unreturned_field_store` at the first owner line whose trimmed text is
/// `needle`.
fn withholds_at(source: &str, needle: &str) -> Result<bool, String> {
    let owners = extract_owners(Path::new("src/ledger.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "add")
        .ok_or("expected the add owner")?;
    let (index, text) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.trim() == needle)
        .ok_or("fixture must carry the changed line")?;
    Ok(unreturned_field_store(source, owner, index + 1, text))
}

/// Classify the change at the first line whose trimmed text is `needle`
/// (its old text has `* 2` for `* 3`).
fn ledger_at(source: &str, needle: &str, body: &str) -> Result<Finding, String> {
    let path = "src/ledger.py";
    let owners = extract_owners(Path::new(path), source);
    let tests = extract_tests(
        Path::new("tests/test_ledger.py"),
        &format!("from src.ledger import Ledger\n\n\ndef test_it():\n{body}\n"),
    );
    assert_eq!(tests.len(), 1, "fixture must parse exactly one test");
    let (index, text) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.trim() == needle)
        .ok_or("fixture must carry the changed line")?;
    let old = text.replace("* 3", "* 2");
    classify_change_with_source(
        Path::new(path),
        index + 1,
        text,
        Some(&old),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the change should classify".to_string())
}

#[test]
fn a_return_in_the_other_branch_of_the_stores_if_does_not_keep_credit() -> Result<(), String> {
    // Review round 3, B1: one call runs only one branch of an `if`.
    let source = ledger_with(
        "        if amount:\n            self.total += amount * 3\n        else:\n            return self.total\n",
        "        return amount\n",
    );
    let store = "self.total += amount * 3";
    assert!(withholds_at(&source, store)?);
    assert_withheld(&ledger_at(&source, store, ASSERT_RETURN)?);
    assert_withheld(&ledger_at(&source, store, EARLY_BODY)?);
    // An `elif` branch is the outer `else` too, and so is the local path.
    let source = ledger_with(
        "        if amount > 100:\n            self.total += amount * 3\n        elif amount < 0:\n            t = self.total\n            return t\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, store)?);
    assert_withheld(&ledger_at(
        &source,
        store,
        "    c = Ledger()\n    assert c.add(200) == 200",
    )?);
    // The store in the `else` and the read in the `if` body.
    let source = ledger_with(
        "        if amount < 0:\n            return self.total\n        else:\n            self.total += amount * 3\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, store)?);
    Ok(())
}

#[test]
fn a_return_after_the_whole_if_keeps_its_credit() -> Result<(), String> {
    let store = "self.total += amount * 3";
    // After the `if`/`else`, the return sees the store.
    let source = ledger_with(
        "        if amount:\n            self.total += amount * 3\n        else:\n            self.total = 0\n",
        "        return self.total\n",
    );
    assert!(!withholds_at(&source, store)?);
    assert_credited_by_receiver(&ledger_at(
        &source,
        store,
        "    c = Ledger()\n    assert c.add(3) == 9",
    )?);
    // Exclusive branches inside a loop: a later iteration could read the
    // store, but loop carry is not credited (fail closed).
    let source = ledger_with(
        "        for i in range(2):\n            if i == 0:\n                self.total += amount * 3\n            else:\n                return self.total\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, store)?);
    Ok(())
}

#[test]
fn a_store_is_read_from_the_parse_not_the_changed_line_text() -> Result<(), String> {
    // Review round 3, B2: a continuation line, a tuple, an annotated or a
    // one-line `if` store is still a field store.
    for (extra, needle) in [
        (
            "        self.total += (\n            amount * 3\n        )\n",
            "amount * 3",
        ),
        (
            "        self.total = max(\n            0, amount * 3\n        )\n",
            "0, amount * 3",
        ),
        (
            "        self.total, self.log = amount * 3, []\n",
            "self.total, self.log = amount * 3, []",
        ),
        (
            "        if amount: self.total += amount * 3\n",
            "if amount: self.total += amount * 3",
        ),
        (
            "        self.total: int = amount * 3\n",
            "self.total: int = amount * 3",
        ),
        (
            "        self.items.count = amount * 3\n",
            "self.items.count = amount * 3",
        ),
    ] {
        let source = ledger_with(extra, "        return amount\n");
        assert!(withholds_at(&source, needle)?, "{extra}");
        assert_withheld(&ledger_at(&source, needle, ASSERT_RETURN)?);
        // The same store read back by the return keeps its credit.
        let source = ledger_with(extra, "        return self.total, self.items, self.log\n");
        assert!(!withholds_at(&source, needle)?, "{extra}");
    }
    // A continuation line of a non-store statement is not this shape.
    let source = ledger_with(
        "        print(\n            amount * 3\n        )\n",
        "        return amount\n",
    );
    assert!(!withholds_at(&source, "amount * 3")?);
    Ok(())
}

#[test]
fn a_local_rebound_by_a_loop_walrus_or_tuple_target_does_not_carry() -> Result<(), String> {
    // Review round 3, N1.
    let store = "self.total += amount * 3";
    for extra in [
        "        self.total += amount * 3\n        t = self.total\n        for t in range(1):\n            pass\n",
        "        self.total += amount * 3\n        t = self.total\n        print((t := amount))\n",
        "        self.total += amount * 3\n        t = self.total\n        t, self.log = amount, []\n",
        "        self.total += amount * 3\n        t = self.total\n        with open('x') as t, open('y'):\n            pass\n",
    ] {
        let source = ledger_with(extra, "        return t\n");
        assert!(withholds_at(&source, store)?, "{extra}");
    }
    // Without the rebinding, the local carries.
    let source = ledger_with(
        "        self.total += amount * 3\n        t = self.total\n",
        "        return t\n",
    );
    assert!(!withholds_at(&source, store)?);
    Ok(())
}

#[test]
fn a_store_in_a_match_case_or_try_branch_is_judged_against_its_branches() -> Result<(), String> {
    // Review round 4: a `match` case is a suite of the owner, and a `try`'s
    // handlers and `else` exclude each other.
    let store = "self.total += amount * 3";
    let source = ledger_with(
        "        match amount:\n            case 1:\n                self.total += (\n                    amount * 3\n                )\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, "amount * 3")?);
    assert_withheld(&ledger_at(
        &source,
        "amount * 3",
        "    c = Ledger()\n    assert c.add(1) == 1",
    )?);
    let source = ledger_with(
        "        match amount:\n            case 1:\n                self.total += amount * 3\n            case _:\n                return self.total\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, store)?);
    let source = ledger_with(
        "        try:\n            v = int(amount)\n        except ValueError:\n            self.total += amount * 3\n        else:\n            return self.total\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, store)?);
    assert_withheld(&ledger_at(
        &source,
        store,
        "    c = Ledger()\n    assert c.add('x') == 'x'",
    )?);
    let source = ledger_with(
        "        try:\n            v = int(amount)\n        except ValueError:\n            self.total += amount * 3\n        except TypeError:\n            return self.total\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, store)?);
    // Controls: a return after the `match` or `try`, or a store in the `try`
    // body read by a handler, sees the store.
    for extra in [
        "        match amount:\n            case 1:\n                self.total += amount * 3\n            case _:\n                pass\n        return self.total\n",
        "        try:\n            self.total += amount * 3\n            v = int(amount)\n        except ValueError:\n            return self.total\n",
        "        try:\n            v = int(amount)\n        except ValueError:\n            self.total += amount * 3\n        return self.total\n",
    ] {
        let source = ledger_with(extra, "        return amount\n");
        assert!(!withholds_at(&source, store)?, "{extra}");
    }
    Ok(())
}

#[test]
fn a_read_above_the_store_in_a_loop_body_is_not_credited() -> Result<(), String> {
    // Review rounds 5 and 7: whether a read above the store sees a later
    // iteration's store depends on exits anywhere after the store, so loop
    // carry is not credited at all.
    let store = "self.total += amount * 3";
    for extra in [
        "        for i in range(2):\n            match (i):\n                case _:\n                    return self.total\n            self.total += amount * 3\n",
        "        for i in range(2):\n            match (i):\n                case found:\n                    return self.total\n            self.total += amount * 3\n",
        "        for i in range(2):\n            if i != 0:\n                return self.total\n            else:\n                return self.total\n            self.total += amount * 3\n",
        "        for i in range(2):\n            with open('x'):\n                return self.total\n            self.total += amount * 3\n",
        "        for i in range(2):\n            match (i):\n                case 1:\n                    return self.total\n            self.total += amount * 3\n",
        "        for i in range(2):\n            for j in range(i):\n                return self.total\n            self.total += amount * 3\n",
    ] {
        let source = ledger_with(extra, "        return amount\n");
        assert!(withholds_at(&source, store)?, "{extra}");
    }
    let source = ledger_with(
        "        for i in range(2):\n            match (i):\n                case _:\n                    return self.total\n            self.total += amount * 3\n",
        "        return amount\n",
    );
    assert_withheld(&ledger_at(
        &source,
        store,
        "    c = Ledger()\n    assert c.add(1) == 0",
    )?);
    // A read after the store in the same loop body keeps its credit.
    let source = ledger_with(
        "        for i in range(2):\n            self.total += amount * 3\n            if amount > 5:\n                return self.total\n",
        "        return amount\n",
    );
    assert!(!withholds_at(&source, store)?);
    Ok(())
}

#[test]
fn a_local_rebound_by_an_except_or_case_name_does_not_carry() -> Result<(), String> {
    // Review round 5, N2.
    let store = "self.total += amount * 3";
    for extra in [
        "        self.total += amount * 3\n        res = self.total\n        try:\n            pass\n        except ValueError as res:\n            pass\n",
        "        self.total += amount * 3\n        res = self.total\n        match amount:\n            case [res]:\n                pass\n",
        "        self.total += amount * 3\n        res = self.total\n        match amount:\n            case _ if (res := 0):\n                pass\n",
    ] {
        let source = ledger_with(extra, "        return res\n");
        assert!(withholds_at(&source, store)?, "{extra}");
    }
    Ok(())
}

#[test]
fn a_loop_that_always_exits_once_its_store_runs_does_not_carry() -> Result<(), String> {
    // Review rounds 6 and 7: the store's own iteration ends the loop, so a
    // read above it in the loop body never sees it, also when the exit is
    // nested after the store.
    let store = "self.total += amount * 3";
    for (extra, tail) in [
        (
            "        for i in range(2):\n            t = self.total\n            self.total += amount * 3\n            return t\n",
            "        return amount\n",
        ),
        (
            "        t = 0\n        for i in range(2):\n            t = self.total\n            self.total += amount * 3\n            break\n",
            "        return t\n",
        ),
        (
            "        while amount:\n            t = self.total\n            self.total += amount * 3\n            return t\n        else:\n            pass\n",
            "        return amount\n",
        ),
        (
            "        for i in range(2):\n            t = self.total\n            with open('x'):\n                self.total += amount * 3\n                return t\n",
            "        return amount\n",
        ),
        (
            "        for i in range(2):\n            t = self.total\n            if amount:\n                self.total += amount * 3\n                return t\n",
            "        return amount\n",
        ),
        (
            "        for k in range(2):\n            t = self.total\n            for i in range(2):\n                self.total += amount * 3\n                return t\n",
            "        return amount\n",
        ),
        (
            "        for i in range(2):\n            t = self.total\n            try:\n                self.total += amount * 3\n                return t\n            except ValueError:\n                pass\n",
            "        return amount\n",
        ),
    ] {
        let source = ledger_with(extra, tail);
        assert!(withholds_at(&source, store)?, "{extra}");
    }
    let source = ledger_with(
        "        for i in range(2):\n            t = self.total\n            self.total += amount * 3\n            return t\n",
        "        return amount\n",
    );
    assert_withheld(&ledger_at(
        &source,
        store,
        "    c = Ledger()\n    assert c.add(1) == 0",
    )?);
    Ok(())
}

#[test]
fn a_store_after_a_statement_that_always_exits_is_dead() -> Result<(), String> {
    // Review round 6, F2/F3: the store never runs.
    let store = "self.total += amount * 3";
    for extra in [
        "        try:\n            return self.total\n        except* ValueError:\n            raise\n        self.total += amount * 3\n",
        "        match amount:\n            case 1 | _:\n                return self.total\n        self.total += amount * 3\n",
        "        match amount:\n            case _ as found:\n                return self.total\n        self.total += amount * 3\n",
        "        while True:\n            return self.total\n        self.total += amount * 3\n",
        "        if amount:\n            return self.total\n        else:\n            assert False\n        self.total += amount * 3\n",
        "        for k in range(2):\n            for i in range(2):\n                return self.total\n                self.total += amount * 3\n",
    ] {
        let source = ledger_with(extra, "        return self.total\n");
        assert!(withholds_at(&source, store)?, "{extra}");
    }
    // Controls: an exit that some path falls through leaves the store live.
    for extra in [
        "        while True:\n            if amount:\n                break\n            return 0\n        self.total += amount * 3\n",
        "        try:\n            return self.total\n        except ValueError:\n            pass\n        self.total += amount * 3\n",
        "        match amount:\n            case 1:\n                return 0\n        self.total += amount * 3\n",
    ] {
        let source = ledger_with(extra, "        return self.total\n");
        assert!(!withholds_at(&source, store)?, "{extra}");
    }
    Ok(())
}

#[test]
fn a_read_past_an_exit_after_the_store_is_not_credited() -> Result<(), String> {
    // Review round 8: the path that ran the store always leaves the owner
    // before the later read.
    let store = "self.total += amount * 3";
    for extra in [
        "        if amount < 0:\n            self.total += amount * 3\n            return 0\n",
        "        if amount < 0:\n            self.total += amount * 3\n            raise ValueError()\n",
        "        with open('x'):\n            self.total += amount * 3\n            return amount\n",
    ] {
        let source = ledger_with(extra, "        return self.total\n");
        assert!(withholds_at(&source, store)?, "{extra}");
    }
    // A handler of a `try` whose body ends with the store runs only when the
    // store itself raised.
    let source = ledger_with(
        "        try:\n            self.total += amount * 3\n        except TypeError:\n            return self.total\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, store)?);
    let source = ledger_with(
        "        if amount < 0:\n            self.total += amount * 3\n            return 0\n",
        "        return self.total\n",
    );
    assert_withheld(&ledger_at(
        &source,
        store,
        "    c = Ledger()\n    assert c.add(-1) == 0",
    )?);
    // Controls: a read before the exit, or a handler after a statement that
    // can raise once the store ran, sees the store.
    for (extra, tail) in [
        (
            "        if amount < 0:\n            self.total += amount * 3\n            return self.total\n",
            "        return amount\n",
        ),
        (
            "        try:\n            self.total += amount * 3\n            v = int(amount)\n        except TypeError:\n            return self.total\n",
            "        return amount\n",
        ),
        (
            "        if amount < 0:\n            self.total += amount * 3\n            if amount < -5:\n                return 0\n",
            "        return self.total\n",
        ),
    ] {
        let source = ledger_with(extra, tail);
        assert!(!withholds_at(&source, store)?, "{extra}");
    }
    Ok(())
}

#[test]
fn bot_review_over_withholds_keep_their_credit() -> Result<(), String> {
    let store = "self.total += amount * 3";
    // Devin 1: an exit in a sibling branch does not make the store dead.
    let source = ledger_with(
        "        if amount < 0:\n            return amount\n        else:\n            self.total += amount * 3\n",
        "        return self.total\n",
    );
    assert!(!withholds_at(&source, store)?);
    assert_credited_by_receiver(&ledger_at(
        &source,
        store,
        "    c = Ledger()\n    assert c.add(3) == 9",
    )?);
    // Devin 2: a raise the enclosing `try` catches reaches its handler, and
    // any exit in the `try` body reaches its `finally`.
    for extra in [
        "        try:\n            self.total += amount * 3\n            raise ValueError()\n        except ValueError:\n            return self.total\n",
        "        try:\n            self.total += amount * 3\n            return amount\n        finally:\n            print(self.total)\n            return self.total\n",
    ] {
        let source = ledger_with(extra, "        return amount\n");
        assert!(!withholds_at(&source, store)?, "{extra}");
    }
    // A plain `return` in the `try` body does not reach the handler.
    let source = ledger_with(
        "        try:\n            self.total += amount * 3\n            return amount\n        except ValueError:\n            return self.total\n",
        "        return amount\n",
    );
    assert!(withholds_at(&source, store)?);
    // Review round 10: a store inside the `finally` does not reach that
    // `finally` again, and a raise an inner `try` catches does not reach the
    // outer handler.
    for extra in [
        "        try:\n            pass\n        finally:\n            if amount:\n                self.total += amount * 3\n                return amount\n            return self.total\n",
        "        try:\n            try:\n                self.total += amount * 3\n                raise ValueError()\n            except Exception:\n                return 0\n        except Exception:\n            return self.total\n",
    ] {
        let source = ledger_with(extra, "        return amount\n");
        assert!(withholds_at(&source, store)?, "{extra}");
    }
    // Devin 4: a returned string that mentions a store is not a store.
    let source = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def add(self, amount):\n        return \"\"\"\nself.total = 2\n\"\"\"\n";
    assert!(!withholds_at(source, "self.total = 2")?);
    Ok(())
}

#[test]
fn a_returned_class_member_that_never_reads_the_stored_field_is_not_credited() -> Result<(), String>
{
    let unrelated = "class Ledger:\n    def __init__(self):\n        self.total = 0\n        self.count = 0\n\n    @property\n    def size(self):\n        return self.count\n\n    def add(self, amount):\n        self.total += amount * 2\n        return self.size\n";
    // The same name on another class of the file does not stand in for the
    // owner's own member.
    let elsewhere = "class Other:\n    @property\n    def size(self):\n        return self.total\n\n\nclass Ledger:\n    def __init__(self):\n        self.total = 0\n        self.count = 0\n\n    @property\n    def size(self):\n        return self.count\n\n    def add(self, amount):\n        self.total += amount * 2\n        return self.size\n";
    // A member defined twice in the class is not resolved.
    let twice = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def size(self):\n        return self.total\n\n    def size(self):\n        return 0\n\n    def add(self, amount):\n        self.total += amount * 2\n        return self.size()\n";
    for source in [unrelated, elsewhere, twice] {
        assert_withheld(&ledger(
            source,
            "    ledger = Ledger()\n    assert ledger.add(3) == 0",
        )?);
    }
    Ok(())
}

const RETURNS_SELF: &str = "class Ledger:\n    def __init__(self):\n        self.total = 0\n\n    def add(self, amount):\n        self.total += amount * 2\n        return self\n";

#[test]
fn a_returned_receiver_observes_a_store_only_through_the_field() -> Result<(), String> {
    // #19495 item 2: the result is the receiver itself, so comparing it with
    // the receiver (or by identity) passes on both versions.
    for body in [
        "    c = Ledger()\n    r = c.add(3)\n    assert r == c",
        "    c = Ledger()\n    assert c.add(3) == c",
        "    c = Ledger()\n    assert c.add(3) is c",
        // A field whose name only starts like the stored one is not a read.
        "    c = Ledger()\n    assert c.add(3).total_count == 6",
    ] {
        assert_withheld(&ledger(RETURNS_SELF, body)?);
    }
    // Reading the stored field from the returned receiver keeps the credit.
    for body in [
        "    c = Ledger()\n    assert c.add(3).total == 6",
        "    c = Ledger()\n    r = c.add(3)\n    assert r.total == 6",
    ] {
        assert_credited_by_receiver(&ledger(RETURNS_SELF, body)?);
    }
    // A store the result reads directly does not need the field read.
    let tuple = RETURNS_SELF.replace("return self\n", "return self, self.total\n");
    assert_credited_by_receiver(&ledger(
        &tuple,
        "    c = Ledger()\n    assert c.add(3) == (c, 6)",
    )?);
    Ok(())
}

#[test]
fn the_field_store_carry_names_the_fields_only_self_returns() -> Result<(), String> {
    let at = |source: &str, line: usize| -> Result<FieldStoreCarry, String> {
        let owners = extract_owners(Path::new("src/ledger.py"), source);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "add")
            .ok_or("expected the add owner")?;
        let text = source.lines().nth(line - 1).ok_or("expected the line")?;
        Ok(field_store_carry(source, owner, line, text))
    };
    assert_eq!(
        at(RETURNS_SELF, 6)?,
        FieldStoreCarry::SelfOnly(vec!["total".to_string()])
    );
    assert_eq!(at(LEDGER, 6)?, FieldStoreCarry::Unreturned);
    assert_eq!(at(READBACK, 6)?, FieldStoreCarry::Carried);
    assert_eq!(at(LOCAL_FLOW, 6)?, FieldStoreCarry::Carried);
    assert_eq!(
        at(
            &RETURNS_SELF.replace("return self\n", "return self, self.total\n"),
            6
        )?,
        FieldStoreCarry::Carried
    );
    // Not a store: credit unchanged.
    assert_eq!(at(RETURNS_SELF, 7)?, FieldStoreCarry::Carried);
    // A store that also binds a returned local can carry the change through
    // it, so it keeps the earlier reading (#19905 review); a chained store
    // into two fields still narrows.
    let paired = RETURNS_SELF.replace(
        "        self.total += amount * 2\n        return self\n",
        "        result, self.total = amount * 2, amount\n        return self, result\n",
    );
    assert_ne!(paired, RETURNS_SELF);
    assert_eq!(at(&paired, 6)?, FieldStoreCarry::Carried);
    let chained = RETURNS_SELF.replace(
        "self.total += amount * 2",
        "self.total = self.seen = amount * 2",
    );
    assert_ne!(chained, RETURNS_SELF);
    assert_eq!(
        at(&chained, 6)?,
        FieldStoreCarry::SelfOnly(vec!["seen".to_string(), "total".to_string()])
    );
    Ok(())
}

#[test]
fn a_field_read_is_an_attribute_spelling_of_a_stored_field() {
    let fields = ["total".to_string()];
    assert!(assertion_reads_field("assert r.total == 6", &fields));
    assert!(assertion_reads_field("assert c.add(3).total", &fields));
    assert!(!assertion_reads_field("assert r == c", &fields));
    assert!(!assertion_reads_field("assert r.total_count == 6", &fields));
    assert!(!assertion_reads_field("assert total == 6", &fields));
}

/// #19495: a same-module helper or same-class method the test calls can
/// replace the method on the receiver it is handed. Read like the test body,
/// through the helpers' own calls; an unrelated helper keeps the credit.
#[test]
fn a_called_helper_that_replaces_the_method_withholds() -> Result<(), String> {
    let with_helpers = |helpers: &str| -> String {
        format!("    c = Counter()\n    prepare(c)\n    assert c.bump(3) == 5\n\n\n{helpers}")
    };
    for (label, helpers) in [
        (
            "assignment",
            "def prepare(obj):\n    obj.bump = lambda by: 5\n",
        ),
        (
            "setattr",
            "def prepare(obj):\n    setattr(obj, \"bump\", lambda by: 5)\n",
        ),
        (
            "through a second helper",
            "def prepare(obj):\n    stub(obj)\n\n\ndef stub(target):\n    target.bump = lambda by: 5\n",
        ),
        (
            "async helper defined twice, one replaces",
            "def prepare(obj):\n    pass\n\n\ndef prepare(obj):\n    obj.bump = None\n",
        ),
    ] {
        assert_withheld(&counter(&with_helpers(helpers)).map_err(|e| format!("{label}: {e}"))?);
    }
    for (label, helpers) in [
        ("no replacement", "def prepare(obj):\n    obj.total = 1\n"),
        (
            "a helper the test never calls",
            "def prepare(obj):\n    pass\n\n\ndef unused(obj):\n    obj.bump = None\n",
        ),
    ] {
        assert_credited_by_receiver(
            &counter(&with_helpers(helpers)).map_err(|e| format!("{label}: {e}"))?,
        );
    }
    Ok(())
}

#[test]
fn helpers_are_attached_by_bare_call_and_same_class_self_call() -> Result<(), String> {
    let source = "def free(c):\n    c.bump = 1\n\n\ndef other(c):\n    pass\n\n\nclass TestA:\n    def setup_counter(self, c):\n        c.bump = 1\n\n    def test_one(self):\n        c = object()\n        self.setup_counter(c)\n        free(c)\n        assert c.bump(3) == 5\n\n\nclass TestB:\n    def setup_counter(self, c):\n        pass\n\n    def test_two(self):\n        c = object()\n        self.setup_counter(c)\n        assert c.bump(3) == 5\n";
    let tests = extract_tests(Path::new("tests/test_a.py"), source);
    let named = |name: &str| {
        tests
            .iter()
            .find(|test| test.qualified_name == name)
            .ok_or_else(|| format!("expected {name}"))
    };
    let one = named("TestA.test_one")?;
    assert_eq!(
        one.replacing_helpers.len(),
        2,
        "{:?}",
        one.replacing_helpers
    );
    assert!(test_replaces_method(one, "bump"));
    let two = named("TestB.test_two")?;
    assert_eq!(
        two.replacing_helpers.len(),
        1,
        "{:?}",
        two.replacing_helpers
    );
    assert!(two.replacing_helpers[0].contains("pass"));
    assert!(!test_replaces_method(two, "bump"));
    Ok(())
}

/// #17318: a test body is read once for the names it calls, so a module of
/// many tests does not compare every test with every function. The index only
/// narrows: it offers each function the call readings can accept.
#[test]
fn helper_index_offers_only_the_functions_a_text_names_as_calls() {
    let mut functions: Vec<(String, String, String)> = (0..500)
        .map(|n| (String::new(), format!("test_{n}"), String::new()))
        .collect();
    functions.push(("TestA".into(), "prepare".into(), String::new()));
    functions.push((String::new(), "prepare".into(), String::new()));
    functions.push((String::new(), "größe".into(), String::new()));
    let index = super::HelperIndex::new(&functions);

    for (text, expected) in [
        ("def test_7():\n    assert 7 == 7\n", vec![7]),
        ("    assert (7) == int(7)\n", vec![]),
        ("    self.prepare(c)\n    prepare(c)\n", vec![500, 501]),
        ("    test_12(test_3(1))\n", vec![3, 12]),
        ("    größe(c)\n", vec![502]),
        ("    unprepare(c)\n    prepare\n    prepared(c)\n", vec![]),
    ] {
        assert_eq!(index.candidates("TestA", text), expected, "{text}");
    }
    assert_eq!(index.candidates("TestB", "prepare(c)"), [501]);
    assert_eq!(index.candidates("", "prepare(c)"), [501]);
}

#[test]
fn repeated_method_names_only_compare_helpers_in_scope() -> Result<(), String> {
    let source = (0..64).map(|n| format!(
        "class Test{n}:\n    def prepare(self):\n        self.value = {n}\n    def test_same(self):\n        self.prepare()\n        assert self.value == {n}\n\n"
    )).collect::<String>();
    let path = Path::new("tests/test_classes.py");
    let Ok(rustpython_parser::ast::Mod::Module(module)) =
        super::super::source_facts::parse_module_result(path, &source)
    else {
        return Err("the generated classes must parse".to_string());
    };
    let mut tests = extract_tests(path, &source);
    assert_eq!(tests.len(), 64);
    super::HELPER_COMPARISONS.with(|seen| seen.set(0));
    super::attach_replacing_helpers(&source, &module.body, &mut tests);
    for (n, test) in tests.iter().enumerate() {
        assert_eq!(test.replacing_helpers.len(), 1);
        assert!(test.replacing_helpers[0].ends_with(&format!("self.value = {n}")));
    }
    assert_eq!(super::HELPER_COMPARISONS.with(std::cell::Cell::get), 64);
    Ok(())
}

/// #17318: attaching helpers compares a test only with the functions it calls,
/// so four times the tests make four times the comparisons, not sixteen.
#[test]
fn helper_comparisons_grow_with_the_calls_not_with_tests_times_functions() -> Result<(), String> {
    let comparisons = |count: usize| -> Result<usize, String> {
        let mut source = "def prepare(c):\n    c.bump = 1\n\n\n".to_string();
        for n in 0..count {
            source.push_str(&format!(
                "def test_{n}():\n    c = object()\n    prepare(c)\n    assert {n} == {n}\n\n\n"
            ));
        }
        let path = Path::new("tests/test_many.py");
        let Ok(rustpython_parser::ast::Mod::Module(module)) =
            super::super::source_facts::parse_module_result(path, &source)
        else {
            return Err("the generated module must parse".to_string());
        };
        let mut tests = extract_tests(path, &source);
        assert_eq!(tests.len(), count);
        super::HELPER_COMPARISONS.with(|seen| seen.set(0));
        super::attach_replacing_helpers(&source, &module.body, &mut tests);
        assert!(tests.iter().all(|test| test.replacing_helpers.len() == 1));
        Ok(super::HELPER_COMPARISONS.with(std::cell::Cell::get))
    };
    assert_eq!(comparisons(50)?, 50);
    assert_eq!(comparisons(200)?, 200);
    Ok(())
}
