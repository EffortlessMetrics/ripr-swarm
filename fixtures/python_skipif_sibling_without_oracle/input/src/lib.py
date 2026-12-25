def compile_path(path):
    return path.strip("/").replace("/", ".")


def make_route(path):
    return {"name": compile_path(path)}
