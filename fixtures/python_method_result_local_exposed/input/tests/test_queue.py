import unittest

from src.queue import Queue


class QueueTest(unittest.TestCase):
    def test_expire(self):
        queue = Queue[int]()
        queue.push(1)
        queue.push(2)

        items = queue.expire(2)
        self.assertEqual(set(), set(items))

        items = queue.expire(3)
        self.assertEqual({1, 2}, set(items))
