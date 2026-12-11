import { defineConfig, mergeConfig } from "vitest/config";
import base from "./vitest.shared";

export default mergeConfig(
  base,
  defineConfig({
    test: {
      include: ["src/**/tests.ts", "test/**/*.test.ts"],
    },
  }),
);
