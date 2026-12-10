<!-- section: Changed -->
- `ripr check --format github`: finding annotations are titled with the same
  author-facing class title SARIF uses, followed by the class token, for
  example `Static analysis could not judge this change (ripr static_unknown)`
  instead of `ripr static_unknown`. Scripts that matched `title=ripr <class>`
  should match the `(ripr <class>)` suffix (#17913).
