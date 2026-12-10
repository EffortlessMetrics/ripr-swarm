use std::ops::Add;

#[derive(Debug, PartialEq)]
pub enum CartError {
    Full(usize),
}

#[derive(Clone, Copy)]
pub struct Score(pub usize);

impl Add<usize> for Score {
    type Output = usize;

    fn add(self, extra: usize) -> usize {
        (self.0 + extra).min(3)
    }
}

pub struct It(Vec<usize>);

pub struct Coll(pub Vec<usize>);

impl Coll {
    pub fn iter(&self) -> It {
        It(self.0.clone())
    }
}

macro_rules! pairs_method {
    ($name:ident) => {
        impl It {
            pub fn $name(self) -> std::vec::IntoIter<(Score, usize)> {
                let pairs: Vec<(Score, usize)> = self.0.iter().map(|v| (Score(*v), *v)).collect();
                pairs.into_iter()
            }
        }
    };
}

pairs_method!(enumerate);

pub fn check(xs: &Coll) -> Result<(), CartError> {
    for (idx, v) in xs.iter().enumerate() {
        if v >= 3 {
            return Err(CartError::Full(idx + 2));
        }
    }
    Ok(())
}
