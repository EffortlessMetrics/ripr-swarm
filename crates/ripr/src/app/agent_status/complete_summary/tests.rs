#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::push_powershell_variant;

#[test]
fn a_plain_command_gets_no_powershell_line() {
    let mut rendered = String::new();
    push_powershell_variant(&mut rendered, "ripr repair --root /work/proj");
    assert_eq!(rendered, "");
}

#[test]
fn an_apostrophe_root_gets_the_powershell_spelling() {
    let mut rendered = String::new();
    push_powershell_variant(&mut rendered, "ripr repair --root '/home/o'\\''neil/proj'");
    assert_eq!(
        rendered,
        "  (PowerShell) `ripr repair --root '/home/o''neil/proj'`\n"
    );
}
