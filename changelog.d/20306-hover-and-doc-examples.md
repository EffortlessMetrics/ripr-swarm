<!-- section: Fixed -->
- Rust: a changed function no longer lists the doc examples of other functions in the same file as related tests. In a library that keeps many functions in one file, they filled the hover and the report. An example that calls the changed function stays (#20306).
- Editor: the hover no longer ends its first line with "Hover the highlighted code to inspect the static evidence." The Problems row keeps it (#20306).
- Editor: the hover on a TypeScript or JavaScript finding no longer lists notes meant for ripr's own developers, such as "add probe-specific discriminator extraction ... before repair packet projection" or a closing "(RIPR-SPEC-0027)". JSON and `human-full` are unchanged (#20306).
