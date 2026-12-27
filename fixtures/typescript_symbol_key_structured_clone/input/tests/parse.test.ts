import { expect, test } from 'vitest';
import { parse } from '../src';

test('parses the protocol and host', () => {
  expect(structuredClone(parse('http://a'))).toEqual({ protocol: 'http:', host: 'http://a' });
});
