<!-- section: Internal / CI -->

- Moved the configuration the TypeScript and Python adapters read into
  `ripr-contract`: the `[languages.typescript]` and `[languages.python]`
  settings, the preview exclusion-pattern matcher and the `package.json`
  workspace marker, as the third step toward compiling the TypeScript adapter
  outside the main `ripr` unit (#14199). No behavior or output changes.
