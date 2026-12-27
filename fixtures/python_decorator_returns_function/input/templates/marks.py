ENVIRONMENT = "environment"


def pass_environment(f):
    """Pass the environment as the first argument."""
    f.pass_arg = ENVIRONMENT
    return f
