import { expect, test, vi } from "vitest";
import { remoteCount } from "./view";

vi.mock("./kinds", () => ({ normalize: (kind: string) => kind }));

test("counts remote kinds through the normalizer mock", () => {
  expect(remoteCount()).toBe(1);
});
