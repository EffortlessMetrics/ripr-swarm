Python now reports a missing absent-key test when a pytest test sets the same
environment key that supplies a changed literal fallback. An exact assertion
that deletes that key and distinguishes the old and new returns earns credit.
