# GitHub payload byte custody

`release-authority verify-publication-route` checks closed GitHub payload
custody after the actual workflow event, authorization, ship inputs and complete
retained catalog have been admitted and captured. This additional check applies
only to the selected GitHub prerelease or release route. The crates route keeps
its separate eligibility contract.

The check consumes the authenticated transaction request and the same owned
retained bytes. It selects exactly one GitHub release body and the complete
GitHub public-subject set. Retained controls remain captured evidence and never
become uploads; members for another channel are excluded from this payload.
GitHub package-archive roles, missing or repeated bodies, additional subjects,
case aliases, duplicate names, altered bytes and request rebinding are refused.
Every subject must match its expected exact name, byte count and SHA-256. The
body must match its SHA-256 and be UTF-8.

Resource bounds are 1 MiB for the body, 256 public subjects and 512 MiB for their
combined bytes including the body. These are implementation bounds, not a grant
to publish an otherwise inadmissible input. There is no filesystem path, glob,
rebuild or alternate-directory input to this check.

The route receipt's `github_payload_custody` field contains
`ripr.release.github_payload_custody.v1`, the exact transaction request ID, and
the captured body and subject sizes and SHA-256 values. It is `null` for a crates
route. `live_write_authority` remains false and `qualification` remains
`not_evaluated`; neither this data nor a saved route receipt constructs a live
execution capability. Origin creation-attempt proof, signed provenance,
environment installation and native product qualification are separate claims.

The closed byte owner is shared with the subsequent GitHub execution join.
Its control retains a positive case, altered body and subject bytes, case alias,
duplicate, missing and extra members, changed expected size, request rebinding
and a restored positive. The joined control constructs real sealed workflow
and ship inputs, captures through the retained reader seam, confirms retained
controls stay outside the public set, refuses a changed request and restores
the original result. These source controls require native execution evidence.
