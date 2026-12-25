'use strict'

class Parser {
  parse (header) {
    if (!header.includes('/')) {
      throw new TypeError('invalid media-type')
    }
    return header.toLowerCase()
  }
}

function parse (header) {
  if (!header.includes('/')) {
    throw new TypeError('invalid media type')
  }
  return header
}

module.exports = { Parser, parse }
