# ADR 0029: restrained terminal styling under an explicit policy (supersedes ADR 0028)

- Status: Accepted
- Date: 2026-12-05
- Related: ADR 0028, #7442
- Supersedes: ADR 0028

## Context

ADR 0028 recorded that `ripr` emits no terminal styling, and named the
limits a later styling decision would have to keep. The approved DX scope
asks for a restrained color/hierarchy improvement with explicit `auto`,
`always` and `never` behavior, so the decision is revisited here rather
than by quietly changing bytes. The escape boundary is unchanged: human
reports are terminal-escaped first (`crates/ripr/src/terminal_text.rs`),
so repository text cannot carry terminal control sequences.

## Decision

`ripr check` human output may carry ANSI styling, owned by one shared
policy (`crates/ripr/src/output/style.rs`):

- The choice is explicit: `ripr check --color auto|always|never`, with
  the `RIPR_COLOR` environment variable as its documented twin (unknown
  values read as `auto`; the default is `auto`). The flag wins over the
  environment variable. Doctor reads the environment variable only.
- `auto` styles only when stdout is a terminal. `always` styles even when
  redirected; it is an explicit user opt-in that knowingly changes piped
  bytes. `never` never styles.
- `NO_COLOR` (any value, including empty) turns styling off under every
  choice. The meaning of a line never depends on its color, and the
  report remains byte-comprehensible without it.
- Styling is applied after the report's terminal escaping, to
  ripr-owned structural tokens at line starts (section headings and the
  severity word on the owned `Static exposure:` line) only. `ripr doctor`
  applies the same policy, read from `RIPR_COLOR` and `NO_COLOR`, to its
  own status marks at line starts (`✓`, `!`, `~`). Repository
  text is never painted, so styling cannot resurrect escaped terminal
  control from analyzed code.
- Machine formats (`json`, `sarif`, `github`, badge formats,
  `help --json`) are never styled, including under `RIPR_COLOR=always`.
  Goldens and captured output are unaffected unless a user explicitly
  opts into `always` on a human run.

## Alternatives Considered

- Keep ADR 0028 (no styling ever). Every surface stays byte-identical, but
  an interactive reader gets no visual hierarchy, which the approved DX
  scope asked for; the `NO_COLOR` convention already covers users who want
  none.
- Always style human output. Simplest to implement, but it changes the
  bytes of piped output, CI logs, goldens and agent captures by default,
  which breaks the ADR 0028 contract for every non-terminal reader.
- Style only on a terminal, with an explicit `auto`/`always`/`never`
  choice (chosen). Off-terminal bytes stay unchanged by default, the user
  can opt in or out explicitly, and `NO_COLOR` keeps working.

## Consequences

- Default behavior on a pipe, in CI logs, in goldens and in an agent's
  captured output remains byte-identical to the ADR 0028 contract; only
  an interactive terminal (or an explicit `always`) sees styling.
- `crates/ripr/tests/terminal_styling_inert.rs` keeps passing: it
  captures piped output without `RIPR_COLOR`, where `auto` is off.
- The ADR 0028 limits on machine formats and color-independent meaning
  are retained verbatim; the one revised limit is that an explicit
  `always` opt-in may style redirected human output.
