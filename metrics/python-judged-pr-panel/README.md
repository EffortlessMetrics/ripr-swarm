# Python judged PR panel current evidence

This directory retains the offline replay and adjudication evidence for the
current synthetic rows in `fixtures/python-judged-pr-panel/`. The replay
records are historical provenance. Volatile producing-binary and temporary
workspace paths are projected to stable placeholders so the packet carries no
host-local context; binary, diff, config, workspace, and row digests preserve
the exact evidence identity. The derived report is the byte-stable review
surface.

The records are advisory evidence only. They do not edit the accepted judged
panel, execute live repository materialization, promote Python support, or
emit a tier/gate claim. The independent adjudicator judged the retained
source/test evidence without executing `ripr`; its admitted error-axis labels
must be read together with the cited replay record's candidate classification.

Verify the retained report against the retained inputs with:

```sh
cargo xtask python-judged-panel report \
  --records metrics/python-judged-pr-panel/replay \
  --adjudications metrics/python-judged-pr-panel/adjudications \
  --out metrics/python-judged-pr-panel \
  --check
```
