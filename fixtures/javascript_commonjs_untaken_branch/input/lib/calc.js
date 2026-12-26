function price(q) {
  if (q > 100) {
    return q * 4;
  }
  return q * 2;
}
module.exports = { price };
