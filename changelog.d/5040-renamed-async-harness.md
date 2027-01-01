<!-- section: Fixed -->
- Rust: a test under `#[tokio::test]`, `#[async_std::test]`, `#[actix_rt::test]` or `#[actix_web::test]` no longer earns oracle credit when its `Cargo.toml` binds that crate name to another package (`tokio = { package = "..", .. }`). The finding reads `static_unknown` and names the package; it could read `exposed` before (#5040).
