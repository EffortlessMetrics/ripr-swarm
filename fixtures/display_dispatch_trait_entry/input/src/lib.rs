use std::fmt;

fn transform(s: &str) -> String {
    s.to_lowercase()
}

pub struct AsKebab<'a>(pub &'a str);

impl fmt::Display for AsKebab<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&transform(self.0))
    }
}

pub struct AsShout<'a>(pub &'a str);

impl fmt::Display for AsShout<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}!", transform(self.0))
    }
}

pub trait ToKebab {
    fn to_kebab(&self) -> String;
}

pub trait ToShout {
    fn to_shout(&self) -> String;
}

pub struct Word(String);

impl Word {
    pub fn new(text: &str) -> Self {
        Word(text.to_string())
    }
}

impl ToKebab for Word {
    fn to_kebab(&self) -> String {
        AsKebab(&self.0).to_string()
    }
}

impl ToShout for Word {
    fn to_shout(&self) -> String {
        AsShout(&self.0).to_string()
    }
}

pub struct Plain(String);

impl Plain {
    pub fn new(text: &str) -> Self {
        Plain(text.to_string())
    }
}

impl ToKebab for Plain {
    fn to_kebab(&self) -> String {
        self.0.replace(' ', "-")
    }
}
