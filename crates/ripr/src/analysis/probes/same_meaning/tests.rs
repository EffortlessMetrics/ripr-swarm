use super::canonical::{Tail, list};
use super::{outer_blocks, same_meaning_lines};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::AstNode;

/// The form of the body `body` of a function.
fn form(body: &str) -> Result<String, String> {
    let source = format!("fn f() {{ {body} }}");
    let parse = parse_clean_source_file(&source).ok_or_else(|| format!("no parse: {body}"))?;
    let blocks = outer_blocks(parse.tree().syntax());
    let [block] = blocks.as_slice() else {
        return Err(format!("{} blocks: {body}", blocks.len()));
    };
    Ok(list(block, Tail::Returned))
}

#[test]
fn two_ways_to_write_the_same_have_one_form() -> Result<(), String> {
    for (one, other) in [
        // A value out of its variant, or leave.
        (
            "let v = match o { Some(v) => v, None => return 0, }; v * 2",
            "let Some(v) = o else { return 0; }; v * 2",
        ),
        (
            "let w = match o.get(1) { None => { log(); return 0; } Some(v) => v }; w * 2",
            "let Some(w) = o.get(1) else { log(); return 0 }; w * 2",
        ),
        (
            "let w = match m.get(&k) { Some(v) => v, None => return Err(E::Missing(k)) }; g(w)",
            "let Some(w) = m.get(&k) else { return Err(E::Missing(k)); }; g(w)",
        ),
        (
            "let v = if let Ok(v) = r { v } else { return 0; }; v * 2",
            "let Ok(v) = r else { return 0; }; v * 2",
        ),
        (
            "let v = match r { Ok(v) => v, Err(_) => panic!(\"no\"), }; v",
            "let Ok(v) = r else { panic!(\"no\"); }; v",
        ),
        (
            "for x in y { let v = match x { Some(v) => v, _ => continue }; g(v); }",
            "for x in y { let Some(v) = x else { continue; }; g(v); }",
        ),
        (
            "let v = match o { Some(v) => v, None => return None }; Some(v)",
            "let v = o?; Some(v)",
        ),
        (
            "let Some(v) = o else { return None; }; Some(v)",
            "let v = o?; Some(v)",
        ),
        // The end of a function.
        ("g(); return v + 1;", "g(); v + 1"),
        ("g(); return;", "g();"),
        ("let v = n * 2; v", "n * 2"),
        ("let v = n * 2; return v;", "n * 2"),
        (
            "if n > 5 { return 2; } else { return n; }",
            "if n > 5 { 2 } else { n }",
        ),
        (
            "if n > 5 { return 2; } else { n }",
            "if n > 5 { return 2; } n",
        ),
        (
            "if a { 1 } else if b { 2 } else { 3 }",
            "if a { return 1; } if b { return 2; } 3",
        ),
        (
            "if a { 1 } else { if b { 2 } else { 3 } }",
            "if a { 1 } else if b { 2 } else { 3 }",
        ),
        (
            "match n { 0 => return 7, _ => { return n; } }",
            "match n { 0 => 7, _ => n }",
        ),
        // Braces, commas, semicolons and parentheses.
        ("if c { return 2 } n", "if c { return 2; } n"),
        (
            "let k = match n { 0 => 7, _ => n }; k + 1",
            "let k = match n { 0 => { 7 } _ => n, }; k + 1",
        ),
        (
            "let k = match n { 0 => return 7, _ => n }; k + 1",
            "let k = match n { 0 => { return 7; } _ => n }; k + 1",
        ),
        ("v.map(|x| x * 2)", "v.map(|x| { x * 2 })"),
        ("v.map(|x| x * 2)", "v.map(|x| { return x * 2; })"),
        ("let v = (n * 2); v + 1", "let v = n * 2; v + 1"),
        ("if (n > 5) { g() }", "if n > 5 { g() }"),
        ("(a * b) + c", "a * b + c"),
        ("a && (b && c)", "a && b && c"),
        ("g(a, b,)", "g(a, b)"),
        // Conditions.
        ("if a { if b { g(); } } h()", "if a && b { g(); } h()"),
        (
            "if a || b { if c { g(); } } h()",
            "if (a || b) && c { g(); } h()",
        ),
        // Names.
        ("P { a: a, b: 1 }", "P { a, b: 1 }"),
        (
            "let P { a: a, .. } = p; a + 1",
            "let P { a, .. } = p; a + 1",
        ),
        ("v.map(|x| i32::abs(x))", "v.map(i32::abs)"),
        ("v.fold(0, |a, b| add(a, b))", "v.fold(0, add)"),
        ("std::cmp::max(n, 2)", "core::cmp::max(n, 2)"),
        ("n + 100000", "n + 100_000"),
        ("let mut v = n * 2; v + 1", "let v = n * 2; v + 1"),
        // Text.
        ("format!(\"{} a {}\", n, m)", "format!(\"{n} a {m}\")"),
        (
            "format!(\"{:>3} {}\", n, m.k())",
            "format!(\"{n:>3} {}\", m.k())",
        ),
        ("format!(\"{x}\", x = n)", "format!(\"{n}\")"),
        ("write!(f, \"{0} {0}\", n)", "write!(f, \"{n} {n}\")"),
        ("format!(\"{{}} {}\", n)", "format!(\"{{}} {n}\",)"),
        // A comment is no code.
        ("g(); /* why */ n", "g(); // because\n n"),
    ] {
        assert_eq!(form(one)?, form(other)?, "{one}\n{other}");
    }
    Ok(())
}

#[test]
fn a_change_of_meaning_changes_the_form() -> Result<(), String> {
    for (one, other) in [
        (
            "let v = match o { Some(v) => v, None => return 0 }; v",
            "let Some(v) = o else { return 1; }; v",
        ),
        (
            "let v = match o { Some(v) => v, None => return 0 }; v",
            "let Some(v) = p else { return 0; }; v",
        ),
        // The other arm runs while the value is still borrowed.
        (
            "let v = match c.borrow_mut().pop() { Some(v) => v, None => return fill(c) }; v",
            "let Some(v) = c.borrow_mut().pop() else { return fill(c); }; v",
        ),
        (
            "let v = if let Some(v) = c.lock().pop() { v } else { c.lock().push(1); return 0; }; v",
            "let Some(v) = c.lock().pop() else { c.lock().push(1); return 0; }; v",
        ),
        (
            "let v = match c.lock().pop() { Some(v) => v, None => panic!(\"{c:?}\") }; v",
            "let Some(v) = c.lock().pop() else { panic!(\"{c:?}\") }; v",
        ),
        (
            "let g = match m.lock() { Ok(g) => g, Err(_) => return fill(m) }; g.len()",
            "let Ok(g) = m.lock() else { return fill(m); }; g.len()",
        ),
        (
            "let v = match D(1).val() { Some(v) => v, None => { log(); return 0; } }; v",
            "let Some(v) = D(1).val() else { log(); return 0; }; v",
        ),
        // A `_` arm that stands first takes every value.
        (
            "let v = match o { _ => return 0, Some(v) => v }; v",
            "let Some(v) = o else { return 0; }; v",
        ),
        // The other arm reads what it took.
        (
            "let v = match r { Ok(v) => v, Err(e) => return e }; v",
            "let Ok(v) = r else { return e; }; v",
        ),
        (
            "let v = match o { Some(v) if v > 1 => v, _ => return 0 }; v",
            "let Some(v) = o else { return 0; }; v",
        ),
        (
            "let v = match o { Some(v) => w, None => return 0 }; v",
            "let Some(v) = o else { return 0; }; v",
        ),
        (
            "let Some(v) = o else { return Some(0); }; Some(v)",
            "let v = o?; Some(v)",
        ),
        (
            "let Ok(v) = o else { return None; }; Some(v)",
            "let v = o?; Some(v)",
        ),
        // Only a branch that leaves makes the `else` needless.
        (
            "for x in y { if a { g(); } else { h(); } }",
            "for x in y { if a { g(); } h(); }",
        ),
        (
            "if n > 5 { return 2; } else { n }",
            "if n > 5 { return n; } 2",
        ),
        (
            "if a { if b { g(); } } else { h(); } k()",
            "if a && b { g(); } else { h(); } k()",
        ),
        (
            "if a { if b { g(); } else { h(); } } k()",
            "if a && b { g(); } else { h(); } k()",
        ),
        (
            "if a { g(); if b { h(); } } k()",
            "if a && b { g(); h(); } k()",
        ),
        ("v.map(|x| x * 2); n", "v.map(|x| x * 2)"),
        ("g(); n", "g(); n;"),
        ("a * (b + c)", "a * b + c"),
        ("a - (b - c)", "a - b - c"),
        ("(a || b) && c", "a || b && c"),
        ("(p.g)()", "p.g()"),
        ("(a,)", "(a)"),
        ("P { a: b }", "P { a }"),
        ("v.map(|x| g(x, 1))", "v.map(g)"),
        ("v.fold(0, |a, b| sub(b, a))", "v.fold(0, sub)"),
        ("v = v + 2; v", "v += 2; v"),
        ("n + 1_000", "n + 1_00"),
        ("let v = n * 2; w", "n * 2"),
        ("let v: u8 = n.into(); v + 1", "let v = n.into(); v + 1"),
        ("unsafe { g() }", "{ g() }"),
        ("format!(\"{} {}\", a, b)", "format!(\"{b} {a}\")"),
        ("format!(\"{0} {0}\", g())", "format!(\"{} {}\", g(), g())"),
        (
            "format!(\"{a} {b}\", b = f(), a = g())",
            "format!(\"{a} {b}\", a = g(), b = f())",
        ),
        // `f()` runs first on one side and `g()` on the other.
        (
            "format!(\"{1} {0}\", f(), g())",
            "format!(\"{} {}\", g(), f())",
        ),
        ("format!(\"{:>3}\", n)", "format!(\"{n:<3}\")"),
        ("format!(\"{{n}}\")", "format!(\"{n}\")"),
        ("println!(\"{}\", n)", "print!(\"{n}\")"),
        ("write!(f, \"{}\", n)", "write!(g, \"{n}\")"),
    ] {
        assert_ne!(form(one)?, form(other)?, "{one}\n{other}");
    }
    Ok(())
}

/// The lines named when every line of `old` is replaced by those of `new`.
fn named(old: &str, new: &str, opaque: &dyn Fn(usize) -> bool) -> (Vec<usize>, Vec<usize>) {
    let lines = |text: &str| -> Vec<ChangedLine> {
        text.lines()
            .enumerate()
            .map(|(at, line)| ChangedLine {
                line: at + 1,
                new_side_line: at + 1,
                text: line.to_string(),
            })
            .collect()
    };
    let changed = ChangedFile {
        added_lines: lines(new),
        removed_lines: lines(old),
        ..ChangedFile::default()
    };
    let same = same_meaning_lines(&changed, new, old, opaque, &|_| false);
    (
        same.added.into_iter().collect(),
        same.removed.into_iter().collect(),
    )
}

const OLD: &str = "impl S {\n    fn f(&self, o: Option<u8>, n: u8) -> u8 {\n        let v = match o {\n            Some(v) => v,\n            None => return 0,\n        };\n        if n > 5 {\n            return v\n        }\n        v + n\n    }\n}\n";
const NEW: &str = "impl S {\n    fn f(&self, o: Option<u8>, n: u8) -> u8 {\n        let Some(v) = o else {\n            return 0;\n        };\n        if n > 5 {\n            return v;\n        }\n        v + n\n    }\n}\n";

#[test]
fn an_edit_beside_a_rewrite_keeps_its_own_lines() {
    let clear: &dyn Fn(usize) -> bool = &|_| false;
    let all = |first: usize, last: usize| (first..=last).collect::<Vec<_>>();
    // The whole body.
    assert_eq!(named(OLD, NEW, clear), (all(2, 10), all(2, 11)));

    // One operator differs too.
    let edited = NEW.replace("v + n", "v - n");
    let (added, removed) = named(OLD, &edited, clear);
    assert_eq!((added, removed), (all(3, 8), all(3, 9)));

    // One condition differs: its block still reads the same.
    let edited = NEW.replace("n > 5", "n >= 5");
    let (added, removed) = named(OLD, &edited, clear);
    assert_eq!(
        (added, removed),
        (vec![3, 4, 5, 7, 8, 9], vec![3, 4, 5, 6, 8, 9, 10])
    );

    // Another header, another owner, or two functions of one header.
    let other = NEW.replace("n: u8)", "n: i8)");
    assert_eq!(named(OLD, &other, clear), (vec![], vec![]));
    let other = NEW.replace("impl S", "impl T");
    assert_eq!(named(OLD, &other, clear), (vec![], vec![]));
    let twice = format!("{NEW}{NEW}");
    assert_eq!(named(OLD, &twice, clear), (vec![], vec![]));

    // A line in a macro that reads its tokens is never named.
    let (added, _) = named(OLD, NEW, &|line| line == 7);
    assert!(!added.contains(&7) && added.contains(&6));

    // Another function or item stands on the line of a rewritten one.
    for (old, new) in [
        (
            "fn f() -> u8 { 1 } fn g() -> u8 { return 2; }\n",
            "fn f() -> u8 { 3 } fn g() -> u8 { 2 }\n",
        ),
        (
            "static A: u8 = 1; fn g() -> u8 { return 2; }\n",
            "static A: u8 = 3; fn g() -> u8 { 2 }\n",
        ),
    ] {
        assert_eq!(named(old, new, clear), (vec![], vec![]), "{new}");
    }
    let (old, new) = ("fn g() -> u8 { return 2; }\n", "fn g() -> u8 { 2 }\n");
    assert_eq!(named(old, new, clear), (vec![1], vec![1]));
}
