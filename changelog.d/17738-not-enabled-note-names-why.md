<!-- section: Changed -->
- `ripr check`: when a changed Python, TypeScript or JavaScript file is skipped
  because project detection did not turn its preview on, the note now names the
  project files and source directories ripr looked for at the root and did not
  find. With an explicit `languages.enabled` list the note is unchanged
  (#17738).
