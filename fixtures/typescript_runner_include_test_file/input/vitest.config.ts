import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["src/**/tests.ts", "test/**/*.test.ts"],
    isolate: false,
  },
});
