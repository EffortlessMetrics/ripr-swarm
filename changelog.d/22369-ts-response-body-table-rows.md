<!-- section: Fixed -->

- TypeScript rule 24a now reads status-only checks in multi-line `describe.each` / `it.each` rows and in multi-line tagged-template tables as `weakly_exposed` instead of `exposed`, while tables that actually read the response body in a row, cell, title, or hook stay `exposed` (#22369).