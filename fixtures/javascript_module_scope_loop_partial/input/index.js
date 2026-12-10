'use strict'
const ALLOWED = new Uint8Array(256)
for (let i = 0x80; i <= 0xff; i++) ALLOWED[i] = 1

function isObsText (ch) {
  return ALLOWED[ch.charCodeAt(0)] === 1
}
module.exports.isObsText = isObsText
