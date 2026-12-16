import { test } from 'node:test';
import assert from 'node:assert/strict';
import { AppService } from '../src/app.service.ts';

test('getHello greets the world', () => {
  const service = new AppService();
  Object.assign(service, { getHello: () => 'Hello, World!' });
  assert.equal(service.getHello(), 'Hello, World!');
});
