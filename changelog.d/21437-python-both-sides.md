<!-- section: Fixed -->
- Python: ripr now follows a small test step by step with the old and the new
  line, and reads `exposed` when one of its checks passes with one and fails
  with the other. This credits `pytest.raises` on the exact input a guard
  turns, and an assertion on what a method left in the object (#21436, #21437). It follows
  the small helper functions of the test's file and the helper methods of its
  class, which read `no_static_path` before (#21506).
