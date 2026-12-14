<!-- section: Fixed -->
- Python: a bare `pytest.approx(expected)` (or `approx(expected=...)`) now
  uses pytest's default tolerance (`rel=1e-6`, `abs=1e-12`) instead of
  counting as an exact comparison. An edit inside that tolerance no longer
  reads `exposed` while the tests still pass: it reads `weakly_exposed` where
  ripr can evaluate the band and `static_unknown` where it cannot (#17641).
