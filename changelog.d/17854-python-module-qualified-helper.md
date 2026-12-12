<!-- section: Fixed -->
- Python: a helper that a tested function of another module calls through
  its module (`from pkg import matrix`, then `matrix.delta(...)`) no longer
  reads `no_static_path` with "no test references `delta(`". The finding is
  now `static_unknown` and names the function the tests reach it through,
  as a helper imported by name already did. A receiver that is a parameter
  or is rebound keeps the old reading (#17854).
