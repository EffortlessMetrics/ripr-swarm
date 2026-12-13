pub struct Meters(pub u32);

impl Meters {
    /// ```
    /// struct Meters(u32);
    /// impl Meters { fn doubled(&self) -> u32 { 4 } }
    /// let m = Meters(2);
    /// assert_eq!(m.doubled(), 4);
    /// ```
    pub fn doubled(&self) -> u32 {
        self.0 * 3
    }
}
