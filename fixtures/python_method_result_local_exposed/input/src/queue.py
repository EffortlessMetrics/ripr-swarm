from typing import Generic, TypeVar

T = TypeVar("T")


class Queue(Generic[T]):
    def __init__(self):
        self.items = []

    def push(self, item):
        self.items.append(item)

    def expire(self, now, ttl=3):
        if now <= ttl:
            return []
        expired = list(self.items)
        self.items = []
        return expired
