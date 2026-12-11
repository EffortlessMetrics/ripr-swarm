import { expect, test } from 'vitest';
import { parse } from '../src/parse';

const tag = Symbol.for('fixture:tag');

test('parses the protocol, host and tag', () => {
  expect(parse('http://a')).toEqual({ protocol: 'http:', host: 'http://a', [tag]: false });
});
