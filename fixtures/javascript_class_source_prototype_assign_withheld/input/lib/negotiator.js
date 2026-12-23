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

Object.assign(Negotiator.prototype, {
  first: function () {
    return 'a';
  },
});

module.exports = Negotiator;
