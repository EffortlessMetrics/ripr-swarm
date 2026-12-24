'use strict'
function safeParse (text) {
  let result
  try {
    result = JSON.parse(text)
  } catch {
    result = null
  }
  return result
}
module.exports = { safeParse }
