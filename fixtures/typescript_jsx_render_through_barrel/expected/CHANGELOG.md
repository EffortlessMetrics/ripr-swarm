# Golden Output Changes

## Pending — typescript_jsx_render_through_barrel (1)

Reason:
RIPR-SPEC-0243: a JSX render through a barrel relates the component (#18082)

Command:
`cargo xtask goldens bless typescript_jsx_render_through_barrel --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_jsx_render_through_barrel (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_jsx_render_through_barrel --reason "..."`

Updated:
- `expected/human.txt`
