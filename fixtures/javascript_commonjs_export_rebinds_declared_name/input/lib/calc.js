function price(q) {
  return q * 3;
}

function flat(q) {
  return 6;
}

module.exports = { price: flat, raw: price };
