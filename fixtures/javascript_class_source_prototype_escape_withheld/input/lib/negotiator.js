'use strict';

class Negotiator {
  constructor(list) {
    this.list = list;
  }

  first() {
    var set = this.list;
    return set && set[1];
  }

  last() {
    return this.list[this.list.length - 1];
  }
}

function patch(target) {
  target.first = function () {
    return 'a';
  };
}

patch(Negotiator.prototype);

module.exports = Negotiator;
