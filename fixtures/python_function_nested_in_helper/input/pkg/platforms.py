def _platforms(majors, last_before_26):
    def is_skipped(major):
        return last_before_26 < major < 26

    for major in majors:
        if not is_skipped(major):
            yield f"ios_{major}"


def ios_platforms(majors):
    return _platforms(majors, 18)
