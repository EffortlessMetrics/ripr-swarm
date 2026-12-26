import { test, expect } from 'vitest';
import { run } from '../src/m.js';
test('err', async () => {
  await expect(run(Promise.reject('no'), (e) => 'Oops ' + e)).resolves.toEqual('Oops no');
});
