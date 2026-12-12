/// True when an order is large enough for the bulk rate.
pub fn is_bulk(qty: u32) -> bool {
    qty > 10
}
