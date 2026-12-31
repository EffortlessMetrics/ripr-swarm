use super::super::class_entries::{THIS_MEMBER_USES_JUDGED, rebinds_this_member};
use super::this_rebound_names;
use std::collections::BTreeSet;

/// The definition `this_rebound_names` must keep: each name written after
/// `this.` for which `rebinds_this_member` holds over the whole text.
fn asked_name_by_name(text: &str) -> BTreeSet<String> {
    text.match_indices("this.")
        .map(|(idx, prefix)| {
            text[idx + prefix.len()..]
                .chars()
                .take_while(|ch| super::is_javascript_identifier_char(*ch))
                .collect::<String>()
        })
        .filter(|name| !name.is_empty() && rebinds_this_member(text, name))
        .collect()
}

#[test]
fn rebound_names_match_the_question_asked_name_by_name() {
    let cases: [(&str, &[&str]); 14] = [
        ("this.a = 1; this.b;", &["a"]),
        ("this.a; this.a == 1; this.a === 1; this.a => 1;", &[]),
        ("this.a; use(this.a); this.a ??= 1;", &["a"]),
        ("this.a **= 2; this.b\n  = 1;", &["a", "b"]),
        ("delete this.a; this.b", &["a"]),
        ("other.this.a = 1; xthis.b = 1; this.c = 1;", &["c"]),
        ("this.this.a = 1; this.this = 2;", &["this"]),
        ("this.ab = 1; this.a;", &["ab"]),
        ("this.a.b = 1; this.#p = 1; this. = 1;", &[]),
        (
            "this.\u{e9}t\u{e9} = 1; this.$x = 1;",
            &["$x", "\u{e9}t\u{e9}"],
        ),
        (
            "Object.defineProperty(this, k); this.a; this.b;",
            &["a", "b"],
        ),
        ("Object.setPrototypeOf(this, p); this.a;", &["a"]),
        ("this.a", &[]),
        ("this.a=1", &["a"]),
    ];
    for (text, expected) in cases {
        let names = this_rebound_names(text);
        assert_eq!(names, asked_name_by_name(text), "{text}");
        assert!(names.iter().eq(expected), "{text}: {names:?}");
    }
}

/// A name that is only read was judged again at each use, each time over the
/// whole class: 200 uses cost 40,000 judgments.
#[test]
fn each_use_of_a_member_is_judged_once() {
    let uses = 200;
    let text = "use(this.count);\n".repeat(uses);
    THIS_MEMBER_USES_JUDGED.with(|judged| judged.set(0));
    assert!(this_rebound_names(&text).is_empty());
    assert_eq!(THIS_MEMBER_USES_JUDGED.with(std::cell::Cell::get), uses);
}
