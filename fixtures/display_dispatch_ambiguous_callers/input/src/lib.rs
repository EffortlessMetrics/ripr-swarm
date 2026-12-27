use std::fmt;

fn transform(s: &str) -> String {
    s.to_lowercase()
}

fn unread(s: &str) -> String {
    s.to_lowercase()
}

pub struct AsKebab<'a>(pub &'a str);

impl fmt::Display for AsKebab<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&transform(self.0))
    }
}

impl AsKebab<'_> {
    pub fn shout_unused(&self) -> String {
        unread(self.0)
    }
}

pub fn to_kebab(s: &str) -> String {
    AsKebab(s).to_string()
}

pub fn kebab_line(s: &str) -> String {
    format!("{}\n", AsKebab(s))
}
