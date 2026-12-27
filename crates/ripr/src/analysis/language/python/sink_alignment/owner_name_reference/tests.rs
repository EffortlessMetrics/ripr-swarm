use super::{names_in_code, references_method_in_code};

#[test]
fn a_name_spelled_only_in_a_string_is_not_a_reference() {
    for text in [
        "assert b[\"render\"] == \"string\"",
        "assert b['render'] == 'string'",
        "assert name == \"render\"",
        "assert \"call render now\".upper() == \"CALL RENDER NOW\"",
        "assert rb'render' == data",
        "assert 'it\\'s render' == text",
    ] {
        assert!(!names_in_code(text, "render"), "{text}");
        assert!(!references_method_in_code(text, "render"), "{text}");
    }
}

#[test]
fn a_name_in_code_or_in_an_f_string_field_is_a_reference() {
    for text in [
        "assert render(\"a\") == \"string\"",
        "assert box.render(\"render\") == \"string\"",
        "assert f\"{render('a')}!\" == \"string!\"",
        "assert rf'{box.render(1)}' == 'other'",
    ] {
        assert!(names_in_code(text, "render"), "{text}");
        assert!(references_method_in_code(text, "render"), "{text}");
    }
    assert!(!names_in_code("assert rendered == 1", "render"));
    assert!(!names_in_code("anything", ""));
}

#[test]
fn a_method_name_counts_only_as_an_attribute_or_a_call() {
    let keyword = "assert dict(render=\"string\") == {\"render\": \"string\"}";
    assert!(!names_in_code(keyword, "render"));
    assert!(!references_method_in_code(keyword, "render"));
    assert!(!names_in_code("assert build(1, render = 2) == 3", "render"));
    assert!(names_in_code("assert (render == other) is False", "render"));
    assert!(names_in_code("assert apply(render, 1) == 2", "render"));
    assert!(names_in_code("assert apply(fn=render) == 2", "render"));
    for text in [
        "assert render == \"string\"",
        "assert [render] == [\"string\"]",
    ] {
        assert!(names_in_code(text, "render"), "{text}");
        assert!(!references_method_in_code(text, "render"), "{text}");
    }
    for text in [
        "assert box.size == 3",
        "assert box . render (1) == \"other\"",
        "assert Box.render(box, 1) == \"other\"",
        "assert render(1) == \"other\"",
    ] {
        let token = if text.contains("size") {
            "size"
        } else {
            "render"
        };
        assert!(references_method_in_code(text, token), "{text}");
    }
}
