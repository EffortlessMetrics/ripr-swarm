ENVIRONMENT = "environment"


def pass_environment(f):
    """Keep every answer that was given first."""
    answers = {}

    def answer(*args):
        return answers.setdefault(f.__name__, "a, b")

    return answer
