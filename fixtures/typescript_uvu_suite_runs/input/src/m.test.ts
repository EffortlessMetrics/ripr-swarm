import { suite } from "uvu";
import * as assert from "uvu/assert";
import { dequal } from "./m";

const scalars = suite("scalars");

scalars("mixed types", () => {
  assert.is(dequal(1, "1"), false);
});

scalars.run();
