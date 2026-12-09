'use strict'

class ParseError extends Error {}

function parse (header) {
  if (!header.includes('/')) {
    throw new ParseError('invalid media-type')
  }
  return header.toLowerCase()
}

module.exports = { parse, ParseError }
