#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::owner_pin"))]
use super::{binding_is_mut, constructs, dyn_box_value, names_trait_outside_annotation};

#[test]
fn only_a_box_annotation_may_spell_the_trait_object() {
    let at = |text: &str| text.find("dyn").unwrap_or(0);
    for text in [
        "let s: Box<dyn Shape> = x;",
        "struct H { s: Box< dyn Shape > }",
        "dyn Other",
        "x: Box<dyn ShapeExt>",
    ] {
        assert!(
            !names_trait_outside_annotation(text, at(text), "Shape"),
            "{text}"
        );
    }
    for text in [
        "impl Iterator for dyn crate::Shape {",
        "exact!(dyn Shape);",
        "let s = b as Box<dyn Shape>;",
        "let s: Box<dyn a::Shape> = x;",
        "let s: Rc<dyn Shape> = x;",
        "let s: std::boxed::Box<dyn Shape> = x;",
    ] {
        assert!(
            names_trait_outside_annotation(text, at(text), "Shape"),
            "{text}"
        );
    }
}

#[test]
fn a_mut_spelling_of_the_receiver_is_mutable() {
    assert!(binding_is_mut("let mut s: Box<dyn Shape> = x;", "s"));
    assert!(binding_is_mut("let s = x; swap(&mut s, &mut t);", "s"));
    assert!(!binding_is_mut("let s: Box<dyn Shape> = x; s.area();", "s"));
    assert!(!binding_is_mut("let mut ss = x; s.area();", "s"));
}

#[test]
fn a_boxed_value_constructs_only_its_own_head() {
    for value in ["Square", "Square(3)", "Square { side: 3 }", "Square (3)"] {
        assert!(constructs(value, "Square"), "{value}");
    }
    for value in [
        "Squares(3)",
        "Square::new(3)",
        "Square(3).scaled()",
        "make(Square(3))",
        "other::Square(3)",
        "Square(3) + 1",
    ] {
        assert!(!constructs(value, "Square"), "{value}");
    }
}

#[test]
fn reads_the_boxed_value_of_an_exact_dyn_box_binding() {
    assert_eq!(
        dyn_box_value(": Box<dyn Shape> = Box::new(Square(3))", "Shape"),
        Some("Square(3)")
    );
    assert_eq!(
        dyn_box_value(" :Box< dyn Shape >=Box::new ( Unit )", "Shape"),
        Some("Unit")
    );
}

#[test]
fn refuses_any_other_binding_spelling() {
    for binding in [
        "= Box::new(Square(3))",
        ": Box<dyn Other> = Box::new(Square(3))",
        ": Box<dyn Shape + Send> = Box::new(Square(3))",
        ": Box<dyn ShapeExt> = Box::new(Square(3))",
        ": Box<Square> = Box::new(Square(3))",
        ": &dyn Shape = &Square(3)",
        ": Box<dyn Shape> = make()",
        ": Box<dyn Shape> = Box::new(Square(3)).into()",
        ": Box<dyn Shape> = Box::new()",
        ": Box<dyn Shape> = other::Box::new(Square(3))",
        ": std::boxed::Box<dyn Shape> = Box::new(Square(3))",
    ] {
        assert_eq!(dyn_box_value(binding, "Shape"), None, "{binding}");
    }
}
