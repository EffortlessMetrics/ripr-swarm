import { expect, test } from "vitest";
import { f } from "../src/f";
test("doubles a negative input", () => expect(f(-8)).toBe(-16));
