<!-- section: Fixed -->

- Rust call credit no longer treats a module-qualified UFCS path (`p::V::name`) or a function-item binding to one as the root type's same-named method when only the type leaf matches (#22216).