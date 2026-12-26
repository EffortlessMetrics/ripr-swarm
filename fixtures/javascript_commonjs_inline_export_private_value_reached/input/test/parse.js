var assert = require('assert');
var parse = require('..').parse;

describe('parse', function () {
  it('parses mb', function () {
    assert.strictEqual(parse('2mb'), 2097152);
  });
});
