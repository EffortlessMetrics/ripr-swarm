import { expect, test } from "vitest";
import { area } from "../src";
test("area", () => { expect(area(2, 3)).toBe(6); });
test("below zero", () => { expect(() => area(-1, 2)).toThrow("width is below zero"); });
