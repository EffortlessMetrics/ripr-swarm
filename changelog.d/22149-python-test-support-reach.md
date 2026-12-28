<!-- section: Bug Fixes -->

Python related-test reach now follows aliasing helpers in `tests/helpers.py` and `tests/test_utils.py`, package `__all__` star exports of a submodule, and package `__getattr__` lazy imports when deciding whether an unread test may still reach the edited function (#22149).