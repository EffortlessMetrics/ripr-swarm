const test = require('node:test');
const assert = require('node:assert');
const { port } = require('../lib/calc');
test('t', () => {
  assert.equal(port({ PORT: '8080' }), 8080);
});
