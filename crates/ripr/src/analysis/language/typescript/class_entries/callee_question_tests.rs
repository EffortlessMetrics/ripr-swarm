use super::super::owners::owners_from_program;
use super::{CALLEE_QUESTIONS, names_written_on_this};
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn names_written_on_this_cover_every_form_of_member_access() {
    let text = "this.a(); this?.b(); this!.c(); xs.map(this.d); this.e.call(this); this[f]; this.#g(); this";
    assert_eq!(
        names_written_on_this(text),
        BTreeSet::from(["a", "b", "c", "d", "e"])
    );
}

/// Every method was asked about every other method of its class, each time
/// over the method's whole text: these 61 methods cost 3,721 questions.
#[test]
fn a_method_is_asked_only_about_the_names_it_writes() {
    let methods: String = (0..60)
        .map(|index| format!("  read{index}(): number {{ return this.size + {index}; }}\n"))
        .collect();
    let source = format!(
        "export class Store {{\n  size = 1;\n{methods}  total(): number {{ return this.read7() + this?.read8(); }}\n}}\n"
    );
    // Parsed here, because the questions are counted per thread.
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &source, oxc_span::SourceType::ts()).parse();
    CALLEE_QUESTIONS.with(|asked| asked.set(0));
    let (owners, _) = owners_from_program(&parsed.program, Path::new("src/store.ts"), &source);
    assert_eq!(CALLEE_QUESTIONS.with(std::cell::Cell::get), 2);
    for (name, callers) in [
        ("read7", vec!["total"]),
        ("read8", vec!["total"]),
        ("read9", vec![]),
    ] {
        let entries: Option<Vec<&str>> =
            owners.iter().find(|owner| owner.name == name).map(|owner| {
                owner
                    .module_entries
                    .iter()
                    .map(|entry| entry.name.as_str())
                    .collect()
            });
        assert_eq!(entries, Some(callers), "{name}");
    }
}
