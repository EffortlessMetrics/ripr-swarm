<!-- section: Added -->
- `ripr pilot --format json`: each `top_actionable_seams` row now says whether `ripr agent repair` can start from it (`repair_eligible`) and, when it cannot, why (`repair_ineligibility` with a reason token and the missing evidence), so an agent no longer has to run the repair to learn it is refused (#11977).
