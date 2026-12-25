from templates.marks import pass_environment


@pass_environment
def join(environment, words):
    return environment["separator"].join(words)
