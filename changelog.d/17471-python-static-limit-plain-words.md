<!-- section: Changed -->
- `ripr check` human output names a Python or TypeScript preview analysis
  limit in plain words on the Analyzer limit line and in evidence details,
  for example "imports not followed" or "a decorator or framework wrapper in
  between", instead of its token such as `missing_import_graph`. For Python
  the Safe next action and the no-repair-start reason use the same words.
  JSON `static_limit_kind`, `missing` and `evidence` keep the tokens
  unchanged (#17471).
