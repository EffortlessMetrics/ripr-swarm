<!-- section: Fixed -->
- Python: a change in the body of a class written inside a function is no longer listed as having no test path. The class body runs each time the function does, so a test of the function is related, and its exact assertion counts when the function uses what the changed line stores (#23276).
