<!-- section: Changed -->
- `ripr check` human output names a Python or TypeScript preview analysis
  limit in plain words, for example "imports not followed" or "a decorator
  or framework wrapper in between", instead of its token such as
  `missing_import_graph`. This applies to the Analyzer limit line and
  evidence details, and for Python also to the Safe next action and the
  no-repair-start reason. JSON `static_limit_kind`, `missing` and `evidence`
  keep the tokens unchanged (#17471).
