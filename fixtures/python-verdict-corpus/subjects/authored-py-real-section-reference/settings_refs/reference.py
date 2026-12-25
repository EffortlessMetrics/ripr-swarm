"""Settings that refer to other settings, such as ``{[base]command}``."""

import re

_REFERENCE = re.compile(r"\{\[(?P<section>[^\]]+)\](?P<key>\w+)\}")


class ReferenceReplacer:
    """Replaces every reference in a value. Subclasses say where values live."""

    def __call__(self, value, chain):
        return _REFERENCE.sub(lambda found: self.lookup(found["section"], found["key"], chain), value)

    def lookup(self, section, key, chain):
        raise NotImplementedError
