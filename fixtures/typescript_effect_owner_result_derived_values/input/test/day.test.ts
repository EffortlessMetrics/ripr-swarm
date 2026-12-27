import { describe, expect, it } from 'vitest';
import { day } from '../src/day';
import * as d from '../src/day';

describe('day', () => {
  it('copies the result', () => {
    const result = day(0);
    const copy = result;
    expect(copy).toBe(1);
  });

  it('assigns after declaring', () => {
    let result;
    result = day(0);
    expect(result).toBe(1);
  });

  it('asserts the type', () => {
    const result = day(0) as number;
    expect(result).toBe(1);
  });

  it('calls through the namespace', () => {
    const result = d.day(0);
    expect(result).toBe(1);
  });

  it('wraps the result in an array', () => {
    const result = [day(0)];
    expect(result).toEqual([1]);
  });

  it('wraps the result in an object', () => {
    const result = { v: day(0) };
    expect(result.v).toBe(1);
  });

  it('destructures the result', () => {
    const [result] = [day(0)];
    expect(result).toBe(1);
  });

  it('accumulates the result', () => {
    let result = 0;
    result += day(0);
    expect(result).toBe(1);
  });

  it('adds to the result in the assertion', () => {
    const result = day(0);
    expect(result + 0).toBe(1);
  });

  it('calls through a local arrow', () => {
    const run = () => day(0);
    const result = run();
    expect(result).toBe(1);
  });
});
