#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]

use super::is_code_template;

#[test]
fn template_syntax_outside_free_tokens_is_a_template() {
    for source in [
        "{%- for f in ci.functions() %}\nfn a() {}\n{%- endfor %}\n",
        "{#\n// A comment of the template.\n#}\nfn a() {}\n",
        "#[no_mangle]\npub extern \"C\" fn {{ f.name() }}() {}\n",
        "pub struct {{ name }} {\n    a: u8,\n}\n",
        "mod generated {\n    use a::b;\n    {% include \"shared.rs\" %}\n}\n",
        "fn a() {\n    let b = !{ c };\n    {%- if d %}\n    e();\n    {%- endif %}\n}\n",
        "macro_rules! m { () => {} }\n{% if a %}\n{% endif %}\n",
    ] {
        assert!(is_code_template(source), "{source}");
    }
}

#[test]
fn text_a_rust_file_can_hold_is_no_template() {
    for source in [
        "",
        "fn a( {\n",
        "macro_rules! assert_eq { () => {} }\nfn a( {\n",
        "struct r#fn {\n    a: u8,\n}\nfn b( {\n",
        "fn a() {\n    {#[allow(unused)] let b = 1;}\n}\n",
        // The `static` of a lifetime.
        "trait Owned: Send + 'static {}\nfn a() -> impl Fn() + 'static {\n    || ()\n}\nfn b( {\n",
        // Strings and comments.
        "const A: &str = \"{% if a %}\";\n// {% if a %} fn {{ b }}\nfn c( {\n",
        "const A: &str = r#\"fn {{ name }}() {}\"#;\n",
        // Tokens a macro or an attribute may take.
        "quote! { {% if a %} fn {{ name }}() {} }\n",
        "macro_rules! m { ({% $a:tt %}) => { fn { $a } } }\n",
        "#[doc = concat!({% a %})]\nfn a( {\n",
        "macro m($a:tt) { {% $a %} }\n",
        // Left open: what follows may belong to the macro.
        "quote! { ( \n{% if a %}\n",
    ] {
        assert!(!is_code_template(source), "{source}");
    }
}
