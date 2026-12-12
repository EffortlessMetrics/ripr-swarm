<!-- section: Fixed -->
- Python: a changed line with an ordinary one-argument `type(x)` call, such as an error message ending `{type(x).__name__}`, is no longer reported as "code generated at run time" and stopped at unknown; only a class-creating `type(name, bases, namespace)` call, a starred or open call, or a call of the result keeps that analyzer limit (#18824).
