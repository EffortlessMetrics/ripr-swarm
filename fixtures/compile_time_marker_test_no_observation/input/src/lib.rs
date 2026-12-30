use std::cell::Cell;

struct Wrapper {
    inner: Cell<u32>,
}

impl Wrapper {
    fn peek(&self) -> u32 { self.get() }

    fn get(&self) -> u32 {
        { let v = self.inner.get(); v }
    }
}

#[test]
fn wrapper_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Wrapper>();
}

// Named without a call, so `peek` may be run from a place ripr does not see.
const PEEK: fn(&Wrapper) -> u32 = Wrapper::peek;
