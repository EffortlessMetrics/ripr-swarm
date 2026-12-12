<!-- section: Fixed -->
- On a clean checkout of the default branch, the editor's empty-diff marker
  no longer uses the `ripr-diagnostic-language-not-analyzed` code, which said
  the language was not analyzed. It now has its own
  `ripr-diagnostic-empty-scope` code, and with no base set it names the
  default base the run used and says the saved diff against it changes no
  file ripr reads (#17338).
