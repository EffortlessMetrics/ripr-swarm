const { test } = require('node:test');
const assert = require('node:assert/strict');
const { Command } = require('../lib/command.js');

test('verbose returns this for chaining', () => {
  const program = new Command();
  const result = program.verbose(false);
  assert.equal(result, program);
});
