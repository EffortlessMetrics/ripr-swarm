import re
import sys

_VERSION_MARKER = re.compile(r"_py(?P<major>\d)")


def pytest_ignore_collect(collection_path, config):
    """Skip a test file written for another major version."""
    module = collection_path.name.split(".", 1)[0]
    match = _VERSION_MARKER.search(module)
    if not match:
        return False
    return int(match.group("major")) != sys.version_info[0]
