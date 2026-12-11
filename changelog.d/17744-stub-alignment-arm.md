<!-- section: Fixed -->
- `ripr agent stub` for a changed `Some(fmt::Alignment::Center) => ..` arm of
  `match f.align()` in a `Display`/`Debug` impl now writes
  `std::format!("{subject:^width$}")` with a `width` fill-in. The old stub
  formatted `{subject}`, where `Formatter::align` is `None`, so the arm never
  ran and no filled-in text could catch the change (#17744).
