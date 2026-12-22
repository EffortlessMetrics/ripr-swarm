'use strict';
module.exports = Negotiator;

function Negotiator(list) {
  this.list = list;
  this.first = function () { return list[0]; };
}

Negotiator.prototype.first = function first() {
  var set = this.list;
  return set && set[1];
};

Negotiator.prototype.last = function last() {
  var set = this.list;
  return set && set[set.length - 1];
};
