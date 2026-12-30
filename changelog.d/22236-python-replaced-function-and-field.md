<!-- section: Fixed -->
- Python: an assertion no longer counts as noticing a change to a module
  function when the test file puts a stand-in on the module outside its tests
  under another name (`target = prices`, `target.price = fake`) or hands the
  module to a helper of another test file (`install(prices)`). The same holds
  for a field that a replaced method would have stored (#22236).
