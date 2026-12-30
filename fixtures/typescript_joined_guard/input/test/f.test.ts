import { expect, it } from "vitest";
import { f } from "../src/f";
it("below the new limit", () => { expect(f(10)).toBe(0); });
