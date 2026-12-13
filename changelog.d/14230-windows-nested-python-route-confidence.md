<!-- section: Fixed -->
- Python: on Windows, a pytest verify command for a test in a nested project now reads `medium` confidence, not `high`. The command still runs from the repository root, where pytest may not import that project's package (#14230).
