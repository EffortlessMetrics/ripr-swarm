class User:
    def __init__(self, name, role="user"):
        self.name = name
        self.role = role

    def label(self):
        return self.name.title()


def build_user(name, role="user"):
    return User(
        name=name,
        role="user",
    )
