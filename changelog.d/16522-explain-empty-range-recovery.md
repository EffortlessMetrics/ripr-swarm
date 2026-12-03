<!-- section: Fixed -->
- `ripr explain` and `ripr context --at` no-match recovery now names the
  `ripr check --root <root> --committed --base HEAD~1 --format json` last-commit listing
  when the default diff range is empty because HEAD is the comparison base,
  instead of only a same-scope listing that names no finding ids (#16522).
