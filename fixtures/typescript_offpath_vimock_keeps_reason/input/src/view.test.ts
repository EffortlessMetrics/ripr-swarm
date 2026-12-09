import { expect, test, vi } from "vitest";
import { remoteCount } from "./view";

vi.mock("./store", () => ({ loadKinds: () => ["remote", "remote", "onsite"] }));

test("counts remote kinds from the store", () => {
  expect(remoteCount()).toBe(2);
});
