pub struct Sender<T> {
    cap: usize,
    items: Vec<T>,
}

pub struct Receiver<T> {
    cap: usize,
    items: Vec<T>,
}

pub fn bounded<T>(cap: usize) -> (Sender<T>, Receiver<T>) {
    (
        Sender {
            cap,
            items: Vec::new(),
        },
        Receiver {
            cap,
            items: Vec::new(),
        },
    )
}

impl<T> Sender<T> {
    pub fn room(&self) -> usize {
        self.cap - self.items.len() + 1
    }
}

impl<T> Receiver<T> {
    pub fn capacity(&self) -> usize {
        self.cap + self.items.len()
    }

    pub fn room(&self) -> usize {
        self.cap
    }
}
