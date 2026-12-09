import re

MAX_LENGTH = 10


def parse(version):
    if len(version) > MAX_LENGTH:
        raise ValueError(f"{version} exceeds maximum length")
    if re.match(r"\d+\.\d+$", version) is None:
        raise ValueError(f"{version} is not a valid version string")
    return version
