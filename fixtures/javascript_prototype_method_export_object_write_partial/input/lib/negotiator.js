'use strict';
module.exports = Negotiator;

function Negotiator(list) {
  this.list = list;
}

Negotiator.prototype.first = function first() {
  var set = this.list;
  return set && set[1];
};

Negotiator.prototype.last = function last() {
  var set = this.list;
  return set && set[set.length - 1];
};

var key = 'first';
module.exports.prototype[key] = function () { return 'a'; };
