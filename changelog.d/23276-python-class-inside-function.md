<!-- section: Fixed -->
- Python: a change in the body of a class written inside a function is no longer listed as having no test path. The class body runs each time the function does, so a test of the function is related. The finding says ripr does not follow what the function does with the class, and gives no credit for it yet (#23276).
