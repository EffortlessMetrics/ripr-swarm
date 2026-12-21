'use strict'

function parse (header) {
  if (header.length === 0) {
    fail('invalid media type')
  }
  if (!header.includes('/')) {
    throw new TypeError('invalid media-type')
  }
  return header.toLowerCase()
}

function fail (message) {
  throw new TypeError(message)
}

module.exports = { parse }
