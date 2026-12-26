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

pub struct It(std::vec::IntoIter<usize>);

impl It {
    pub fn enumerate(self) -> std::vec::IntoIter<(Score, usize)> {
        let pairs: Vec<(Score, usize)> = self.0.map(|v| (Score(v), v)).collect();
        pairs.into_iter()
    }
}

pub trait MyIter {
    fn iter(self) -> It;
}

impl<'a, 'b> MyIter for &'a &'b [usize] {
    fn iter(self) -> It {
        It(self.to_vec().into_iter())
    }
}

pub fn check(xs: &&[usize]) -> Result<(), CartError> {
    for (idx, v) in xs.iter().enumerate() {
        if v >= 3 {
            return Err(CartError::Full(idx + 2));
        }
    }
    Ok(())
}
