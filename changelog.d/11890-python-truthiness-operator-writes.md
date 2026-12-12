<!-- section: Fixed -->
- Python truthiness checks now account for `operator.setitem`, `operator.delitem` and `operator.ior` writes to instance dictionaries before recommending a constructor input (#11890).
