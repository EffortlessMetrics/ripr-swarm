<!-- section: Fixed -->
- Python: a changed value stored into one attribute or key of an object
  (`order.tries = 2`) no longer reads as noticed when the function returns
  another one (`order.total`) and the tests check only that result (#23264).
