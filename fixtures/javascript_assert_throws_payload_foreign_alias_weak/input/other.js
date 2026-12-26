'use strict'

function parse (header) {
  if (!header.includes(';')) {
    throw new TypeError('invalid media type')
  }
  return header
}

module.exports = { parse }
