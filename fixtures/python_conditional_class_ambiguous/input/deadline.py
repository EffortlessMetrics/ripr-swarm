import sys

if sys.version_info >= (3, 11):

    class Deadline:
        def __init__(self, when):
            self._when = when

        def shift(self, delay):
            if self._when is None:
                raise RuntimeError("can not shift: not scheduled")
            return self._when + delay

else:

    class Deadline: ...
