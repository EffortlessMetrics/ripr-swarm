<!-- section: Fixed -->
- Rust: platform modules such as `#[cfg(windows)] #[path = "windows.rs"] mod platform;`, declared once a system, no longer cost the rest of the package its credit. (#23238)
