import { expect, it } from "vitest";
import { f } from "../src/f";
it("above both limits", () => { expect(f(12)).toBe(1); });
