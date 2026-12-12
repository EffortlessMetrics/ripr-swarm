<!-- section: Fixed -->
- Python tests skipped through a runner alias imported in a literal conditional or a re-raising try block no longer count as catching the changed code (#6344).
- A leading pytest optional dependency check now withholds credit for the affected test when dependency availability is unknown. Tests of always-present modules keep their credit (#6344).
