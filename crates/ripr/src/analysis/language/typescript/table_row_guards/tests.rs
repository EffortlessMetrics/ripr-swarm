use super::*;

fn read(body: &str) -> Option<(String, bool)> {
    let params: Vec<String> = ["m", "n", "w"].map(String::from).to_vec();
    without_row_guarded_assertions(body, &params, &["check"])
        .map(|found| (found.text, found.keeps_an_assertion))
}

#[test]
fn an_assertion_no_guard_governs_keeps_its_reading() {
    for body in [
        "{ const repo = new Repo(); if (m) repo.get(1); expect(save(repo, 1)).toBe(w); }",
        "{ const repo = m ? new Repo() : new Repo(); expect(save(repo, n)).toBe(w); }",
        "{ const id = m ?? 0; repo.get(id); expect(save(n)).toBe(w); }",
        "{ if (m) { [1].forEach(() => { return; }); } expect(save(n)).toBe(w); }",
        "{ if (m) throw new Error(\"no row does this\"); expect(save(n)).toBe(w); }",
        "{ switch (m) { case 1: repo.get(1); break; } expect(save(n)).toBe(w); }",
        "{ for (let i = 0; i < n; i++) { if (i) continue; } expect(save(n)).toBe(w); }",
        "{ const run = () => { if (m) return; repo.get(1); }; run(); expect(save(n)).toBe(w); }",
        "expect(save(n)).toBe(m ? 1 : 2)",
        "expect(save(n)).toBe(\"Ready?\")",
    ] {
        assert_eq!(read(body), None, "{body}");
    }
}

#[test]
fn a_governed_assertion_is_withheld() {
    for body in [
        "{ if (n > 10) { expect(save(n)).toBe(w); } }",
        "{ if (n > 10) return; expect(save(n)).toBe(w); }",
        "{ if (n > 10) { log(); return; } expect(save(n)).toBe(w); }",
        "{ try { if (m) throw new Error(); expect(save(n)).toBe(w); } catch {} }",
        "{ for (const x of [1]) { if (m) continue; expect(save(n)).toBe(w); } }",
        "{ for (let i = 0; i < n; i++) { expect(save(n)).toBe(w); } }",
        "{ switch (n) { case 1: expect(save(n)).toBe(w); } }",
        "{ switch (n) { case 1: return; } expect(save(n)).toBe(w); }",
        "{ m && expect(save(n)).toBe(w); }",
        "{ expect(m ? save(n) : 0).toBe(w); }",
        "{ const got = m ? save(n) : 0; expect(got).toBe(w); }",
        "{ let got = 0; if (m) { got = await save(n); } expect(got.total).toBe(w); }",
        "{ if (m) { check(save(n)); } }",
        "{ if (m) { save(n).should.equal(w); } }",
        "{ if (m) { expect(save(n)).to.be.true; } }",
        "m && expect(save(n)).toBe(w)",
    ] {
        assert!(
            matches!(read(body), Some((_, false))),
            "{body}: {:?}",
            read(body)
        );
    }
}

#[test]
fn only_the_governed_assertion_leaves_the_text() {
    assert_eq!(
        read("{ if (m) { expect(a\n(n)).toBe(1); } expect(b(n)).toBe(w); }"),
        Some((
            "{ if (m) { 0       \n            ; } expect(b(n)).toBe(w); }".to_string(),
            true
        ))
    );
    assert_eq!(
        read("m && expect(b(n)).toBe(w)").map(|found| found.0.len()),
        Some(25)
    );
}
