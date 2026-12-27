const test = require('tape');
const api = require('../src/label');

const key = 'label';
Object.defineProperty({}, key, { value: () => 'big' });

test('ten is big', (t) => {
  t.equal(api.label(10), 'big');
  t.end();
});
