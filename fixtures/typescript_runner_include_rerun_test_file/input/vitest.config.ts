import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    projects: [
      {
        test: {
          name: "main",
          dir: "src",
          include: ["**/test.ts"],
        },
      },
      {
        test: {
          name: "temporarily",
          dir: "src",
          include: ["**/test.tp.ts"],
        },
      },
    ],
  },
});
