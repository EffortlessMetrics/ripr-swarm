# Fixture: python_constructor_empty_base_off_boundary

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`Config(Base).__init__` changes its guard from `self.retries < 0` to
`self.retries <= 0`. `Base` is an empty class of the same module that
nothing else mentions. The unchanged tests build `Config(retries=-1)`
under `pytest.raises` and `Config(retries=2)`; neither passes the
boundary input `0`, and pytest passes on both versions.

## When

`cargo xtask fixtures python_constructor_empty_base_off_boundary`

## Then

The one finding is `weakly_exposed` and reports the boundary input as not
matched, the same reading as the class with no base (#19864). An empty
base adds no hook, so the constructor calls are read as the owner's
inputs.

Its repair card names the boundary input `self.retries == 0`. The card
stays out of agent packets: the gap decision ledger has no delegatable route
for a `changed_sink_token` alignment, so it fails closed.

## Must Not

Report `exposed`. Before #19864 any explicit base made the constructor
rows abstain, and the finding fell back to changed-sink credit although no
test reaches the boundary. The governed RIPR-SPEC-0108 honesty corpus
independently forbids that promotion.
