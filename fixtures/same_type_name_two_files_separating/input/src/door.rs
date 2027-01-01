#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Idle,
    Busy(i32),
    Done,
}

impl State {
    pub fn step(self) -> State {
        match self {
            State::Idle => State::Busy(1),
            State::Busy(n) if n > 2 => State::Done,
            State::Busy(n) => State::Busy(n + 1),
            State::Done => State::Done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn door_steps() {
        assert_eq!(State::Busy(1).step(), State::Busy(2));
    }
}
