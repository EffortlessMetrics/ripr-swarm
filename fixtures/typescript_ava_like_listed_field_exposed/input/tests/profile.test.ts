import test from "ava";
import { buildProfile } from "../src/profile";

test("profile records adulthood", (t) => {
  t.like(buildProfile("bo", 18), { name: "bo", adult: true });
});
