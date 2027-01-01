# Golden Output Changes

## Pending — typescript_render_seen (1)

Reason:
RIPR-SPEC-0471: a test that passes on both versions of a component is not credited

Command:
`cargo xtask goldens bless typescript_render_seen --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_render_seen (2)

Reason:
RIPR-SPEC-0471: the summary names the test and assertion that hold on one version only

Command:
`cargo xtask goldens bless typescript_render_seen --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
