<!-- section: Fixed -->
- Python: a changed class attribute value no longer reads `exposed` through an assertion on a method that never reads it when the class inherits from a plain class defined in the same file. Before, any base other than `object` switched this check off. A class whose base is imported, decorated, rebound or reflective keeps its earlier reading (#17970).
