<!-- section: Internal / CI -->
- The hosted Perl adapter library tests compile only the test areas that hold a
  Perl-named test, which cuts that step's compile from about 7.6 to about 5
  minutes with the same 326 tests. `check-architecture` refuses a Perl-named test
  the step would leave out (#20418).
