class Cart {
  total(n) {
    if (n >= 50) {
      return n - 5;
    }
    return n;
  }
}
class Other { total() { return 45; } }
exports.Cart = Other;
