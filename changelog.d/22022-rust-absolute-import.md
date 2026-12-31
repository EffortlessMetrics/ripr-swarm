<!-- section: Fixed -->
- In Rust 2018 or later, an integration test that imports a public function from its own package with `use ::app::price;` can get credit for catching a change even beside a local `mod app` (#22022).
