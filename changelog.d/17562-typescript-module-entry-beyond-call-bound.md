<!-- section: Fixed -->
- TypeScript and JavaScript: a private helper that a tested export reaches through four to eight plain same-module calls now reads `static_unknown`, and the limitation says the tests reach it only through callers more than 3 calls away. Before, it read `no_static_path` with "0 related tests", although the test runs it (#17562).
