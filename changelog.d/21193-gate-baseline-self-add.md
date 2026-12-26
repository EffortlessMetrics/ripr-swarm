<!-- section: Fixed -->
- `ripr gate` no longer passes a change that adds its own gap to the baseline. Entries the base revision's baseline does not carry are not honored, and the decision names them under `baseline_change`; when no base copy can be read and the baseline waived a candidate, the decision says the baseline was not checked. (#21193)
