<!-- section: Fixed -->
- Python findings now explain when a test may reach a changed function through an iterated dispatch table, a stored callback, a parameter default, an alias chain or a conditional call. These paths keep `no_static_path` and receive no test credit (#19110).
