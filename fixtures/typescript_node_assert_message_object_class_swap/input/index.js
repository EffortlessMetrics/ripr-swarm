'use strict'

function parse (header) {
  if (!header.includes('/')) {
    throw new RangeError('invalid media type')
  }
  return header.toLowerCase()
}

module.exports = { parse }
