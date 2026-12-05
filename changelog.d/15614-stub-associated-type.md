<!-- section: Fixed -->
- `ripr agent stub` refuses trait method stubs that would name an inherited associated type or constant in a parameter binding, still writes them when the implemented trait itself declares that member (with or without a default), and asks for the pre-change result on predicate stubs, including formatting stubs (#15614).
