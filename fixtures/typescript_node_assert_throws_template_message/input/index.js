'use strict'

function setPriority (ids, id) {
  if (!ids.includes(id)) {
    throw new ReferenceError(`No item with the id "${id}" exists here.`)
  }
}

module.exports = { setPriority }
