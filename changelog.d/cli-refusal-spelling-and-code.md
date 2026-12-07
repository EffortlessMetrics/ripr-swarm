<!-- section: Fixed -->
- `ripr gate evaluate` refusals now name `gate evaluate` and point to `ripr gate evaluate --help` (the implicit `ripr gate --flag` form keeps `gate`), and `ripr --bogus` / `ripr help --bogus` under `--json` report the `cli_refusal` code `unknown_argument`, matching their "unknown option" prose, instead of `unknown_command`. Exit codes are unchanged (#17247).
