class Box {
  constructor(v) { this.v = v }
  toJSON() {
    return this.v + 1
  }
}
function box(v) { return new Box(v) }
{ function box() { return { toJSON: () => 2 } } }
module.exports = box
