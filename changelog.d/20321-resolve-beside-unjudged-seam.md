<!-- section: Fixed -->
- An inline pull-request comment is marked "No longer reported" once the test
  it asked for is added, even when RIPR could not judge some seam in another
  function of the same diff scope. Before, one such seam anywhere in a changed
  file kept every answered comment open. A seam RIPR could not judge in the
  comment's own function still keeps it. `comments.json` gains the optional
  `analysis_scope.fully_judged_changed_functions` (#20321).
