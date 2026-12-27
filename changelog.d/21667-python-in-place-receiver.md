<!-- section: Fixed -->
- Python now sees that a function calling a method on an object it builds in place, such as `Parser().run(text)`, reaches that method, so its tests are listed as related instead of `no_static_path`. The same holds for an object the module binds once (`_parser = Parser()`), and for a function that such a method calls (#21667).
