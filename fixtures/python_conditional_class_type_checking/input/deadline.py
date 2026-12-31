from typing import TYPE_CHECKING

if TYPE_CHECKING:

    class Deadline: ...

else:

    class Deadline:
        def __init__(self, when):
            self._when = when

        def shift(self, delay):
            if self._when is None:
                raise RuntimeError("can not shift: not scheduled")
            return self._when + delay
