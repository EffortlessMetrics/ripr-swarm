<!-- section: Fixed -->
- A Rust trait impl method is no longer linked by a direct call when an inherent method of the same name is written in a function body under a local alias or renamed import of the type (`fn f() { type Tile = Square; impl Tile { fn area(self) } }`) and another module declares a type with the alias's name (#15956).
