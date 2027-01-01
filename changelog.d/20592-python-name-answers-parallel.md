<!-- section: Changed -->
- `ripr check` on a large Python project is faster: names that a module's `__all__` leaves out are looked up on all cores before the re-export pass instead of one file after another, and a changed line is matched against the functions of its own file instead of every function of the project. No finding changes (#20592).
