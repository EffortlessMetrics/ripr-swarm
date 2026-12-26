class Context:
    def __init__(self, role):
        self.role = role
        self.check_name = True


def make_context(verify):
    if verify is False:
        ctx = Context("server")
        ctx.check_name = False
    else:
        ctx = Context("client")
    return ctx
