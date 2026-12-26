function applyDiscount(amount, threshold) {
  if (amount >= threshold) {
    return amount * 0.9;
  }
  return amount;
}

module.exports = { applyDiscount };
Object.assign(module.exports, require('./extra'));
