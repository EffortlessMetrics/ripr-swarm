# Fixture: flow_effect_sink_kinds

Spec: RIPR-SPEC-0001

## Given

Seven Rust calls take an argument whose multiplier changed. A smoke test
reaches each call. The fixture's local logging alias keeps the crate
buildable with the standard library and exercises the `log::info!` spelling.

## When

```bash
cargo xtask fixtures flow_effect_sink_kinds
```

## Then

The call-deletion findings in `expected/check.json` disclose these public
`flow_sinks[].kind` values from the existing classifier.

| Changed function | Sink kind |
| --- | --- |
| `log` | `log_message` |
| `configure` | `config_change` |
| `persist` | `persistence` |
| `event` | `event_call` |
| `write` | `state_write` |
| `unknown` | `call_effect` |
| `overlap` | `config_change` |

The unrecognized `.flush(` call takes the generic fallback. The nested
`publish(config.set_option(...))` call matches both event and configuration.
Configuration takes precedence. Reversing those rules changes the golden.

The static exposure contract describes each reported sink family.
[RIPR-SPEC-0001](../../docs/specs/RIPR-SPEC-0001-static-exposure-loop.md)
[Issue #3024](https://github.com/EffortlessMetrics/ripr-swarm/issues/3024)

## Must Not

Reporting a specific effect kind for the unmatched call or reporting the
outer event for the overlap would change the baseline.
