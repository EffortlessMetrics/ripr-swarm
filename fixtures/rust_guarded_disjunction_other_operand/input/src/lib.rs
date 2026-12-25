pub fn discounted(price_cents: u32, member: bool) -> u32 {
    if member || price_cents >= 10_000 {
        price_cents - price_cents / 10
    } else {
        price_cents
    }
}
