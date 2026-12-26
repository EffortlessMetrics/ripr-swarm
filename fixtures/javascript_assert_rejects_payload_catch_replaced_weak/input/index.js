'use strict'

async function parse (header) {
  if (!header.includes('/')) {
    throw new TypeError('invalid media-type')
  }
  return header.toLowerCase()
}

function parseStrict (header) {
  if (header.length === 0) {
    throw new TypeError('invalid media type')
  }
  return header
}

module.exports = { parse, parseStrict }
