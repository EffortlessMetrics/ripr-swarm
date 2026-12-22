<!-- section: Fixed -->
- fix(rust): an exiting helper handed to a wrapper that calls its fn-pointer or generic `Fn` argument on every path now ends the test run for assertion admission, so assertions after `run(halt)` no longer read `exposed` (#19988).
