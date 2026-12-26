pub struct Meters(pub u32);

impl Meters {
    /// ```
    /// use method_doctest::Meters;
    /// let m = Meters(2);
    /// assert_eq!(m.doubled(), 4);
    /// ```
    pub fn doubled(&self) -> u32 {
        self.0 * 3
    }
}
