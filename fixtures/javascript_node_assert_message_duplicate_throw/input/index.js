'use strict'

function parse (header) {
  if (header.length === 0) {
    throw new TypeError('invalid media type')
  }
  if (!header.includes('/')) {
    throw new TypeError('invalid media-type')
  }
  return header.toLowerCase()
}

module.exports = { parse }
