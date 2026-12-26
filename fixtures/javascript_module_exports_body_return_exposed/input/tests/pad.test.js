const pad = require('../src/pad.js');

test('pads with an explicit char', () => {
  expect(pad('7', 3, '0')).toBe('007');
});
