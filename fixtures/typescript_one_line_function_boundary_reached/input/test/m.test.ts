import { expect, test } from "vitest";
import { f } from "../src/m";
test("boundary", () => { expect(f(1)).toBe(true); });
