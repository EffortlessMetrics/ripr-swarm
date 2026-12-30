import test from 'tape';
import { label } from '../src/label.js';

test('ten is big', (t) => {
  t.equal(label(10), 'big', 'ten', { skip: false });
  t.end();
});
