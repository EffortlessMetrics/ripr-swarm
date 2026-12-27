'use strict'
const TABLE = new Uint8Array(4)
const callbacks = []
if (TABLE.length > 0) {
  TABLE[0] = 2
  callbacks.push(() => TABLE[0])
}

function first () {
  return TABLE[0]
}
module.exports.first = first
