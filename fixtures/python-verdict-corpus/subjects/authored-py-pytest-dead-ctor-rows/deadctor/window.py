class Window:
    def __init__(self, width=3):
        self.width = width
        if self.width <= 0:
            raise ValueError("width must be positive")
