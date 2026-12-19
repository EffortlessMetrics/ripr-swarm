<!-- section: Changed -->
- The generated workflow no longer uploads findings that tests appear to
  notice (`exposed`) to GitHub code scanning. Before, a well-tested changed
  line got an "appears covered" review comment, sometimes beside a comment
  naming a gap on the same line. The uploaded file records the count it left
  out (`ripr_omitted_exposed_findings`); the findings stay in the check JSON
  and the `ripr-reports` artifact (#18963).
