use super::{component_extension, script_blocks};

#[test]
fn only_component_files_have_a_component_extension() {
    assert_eq!(component_extension("src/Counter.vue"), Some("vue"));
    assert_eq!(component_extension("./greet.svelte"), Some("svelte"));
    for path in ["src/store.svelte.ts", "vue", "@acme/vue", "src/label.ts"] {
        assert_eq!(component_extension(path), None, "{path}");
    }
}

#[test]
fn every_script_block_is_read_and_the_template_is_not() {
    let source = "<script lang=\"ts\">\nimport { a } from './a'\n</script>\n<script setup lang=\"ts\">\nimport { b } from './b'\n</script>\n<template><p>import { c } from './c'</p></template>\n";
    assert_eq!(
        script_blocks(source),
        "\nimport { a } from './a'\n\n\nimport { b } from './b'\n\n"
    );
    assert_eq!(script_blocks("<script>const open = 1"), "");
}

#[test]
fn a_quoted_angle_bracket_does_not_close_the_script_tag() {
    let source = "<script setup lang=\"ts\" generic=\"T extends Record<string, number>\">\nimport { a } from './a'\n</script>\n<script lang='ts' data-x='a > b'>\nimport { b } from './b'\n</script>\n";
    assert_eq!(
        script_blocks(source),
        "\nimport { a } from './a'\n\n\nimport { b } from './b'\n\n"
    );
}
