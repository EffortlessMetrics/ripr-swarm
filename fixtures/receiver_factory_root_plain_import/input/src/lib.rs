pub struct Sender<T> {
    cap: u32,
    items: Vec<T>,
}
pub struct Receiver<T> {
    cap: u32,
    items: Vec<T>,
}
pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
    (Sender { cap: 1, items: Vec::new() }, Receiver { cap: 1, items: Vec::new() })
}
impl<T> Sender<T> {
    pub fn send(&self, price: u32) -> Result<(), u32> {
        if price >= 100 {
            Err(price + self.cap + self.items.len() as u32)
        } else {
            Ok(())
        }
    }
}
impl<T> Receiver<T> {
    pub fn send(&self, price: u32) -> Result<(), u32> {
        if price > 100 {
            Err(price + self.cap + self.items.len() as u32)
        } else {
            Ok(())
        }
    }
}
pub fn sender<T>() -> Sender<T> {
    channel().0
}
pub mod alt {
    pub fn make_rx<T>() -> super::Receiver<T> {
        super::channel().1
    }
}
