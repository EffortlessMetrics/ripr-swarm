use super::line_is_help_text;

#[test]
fn only_a_line_of_nothing_but_help_text_is_help_text() {
    let source = r#"fn augment(cmd: Command) -> Command {
cmd.arg(
    Arg::new("exec")
        .help("Execute a command")
        .long_help(
            "Execute a command.\n\
             '{}': path"
        )
        .value_name("cmd")
        .help(shorten("long"))
        .help("a").num_args(1),
)
}
fn text(out: &mut String) -> String {
out.push_str(
    "one
     two");
format!("a
    help {out}")
}
impl clap::Args for Exec {}
"#;
    let help: Vec<usize> = (0..=source.lines().count() + 1)
        .filter(|line| line_is_help_text(source, *line))
        .collect();
    assert_eq!(help, [4, 6, 7]);
    assert!(!line_is_help_text("fn broken( {", 1));
    // Another builder's `help`: a comment or a string that says clap is no
    // use of it.
    let other = source.replace(
        "impl clap::Args for Exec {}",
        "// clap\nconst NAME: &str = \"clap\";",
    );
    assert!((1..=other.lines().count()).all(|line| !line_is_help_text(&other, line)));
}
