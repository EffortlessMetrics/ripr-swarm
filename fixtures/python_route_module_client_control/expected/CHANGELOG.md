# Golden Output Changes

## Pending — python_route_module_client_control (1)

Reason:
RIPR-SPEC-0238: a client built once at module level is read like a fixture's client (#20397)

Command:
`cargo xtask goldens bless python_route_module_client_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
