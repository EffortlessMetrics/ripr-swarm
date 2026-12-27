function rank(a, b) {
  return outer(a, b)
}
function other(a) {
  return a
}
function outer(a, b) {
  return middle(a, b)
}
function middle(a, b) {
  return inner(a, b)
}
function inner(a, b) {
  return prepare(a) === prepare(b)
}
function prepare(v) {
  return `${v}`.toLowerCase()
}
module.exports = {rank, other}
