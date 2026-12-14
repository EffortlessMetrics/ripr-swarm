# Golden Output Changes

## Pending — python_flask_blueprint_prefix_route_reach (1)

Reason:
RIPR-SPEC-0238: #17647 blueprint url_prefix joins the route path

Command:
`cargo xtask goldens bless python_flask_blueprint_prefix_route_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_flask_blueprint_prefix_route_reach (2)

Reason:
RIPR-SPEC-0238: re-bless after main reworded the analysis-limit line (#17477)

Command:
`cargo xtask goldens bless python_flask_blueprint_prefix_route_reach --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_flask_blueprint_prefix_route_reach (3)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_flask_blueprint_prefix_route_reach --reason "..."`

Updated:
- `expected/human.txt`
