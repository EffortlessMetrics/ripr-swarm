import { fileURLToPath } from "node:url"
import { defineConfig } from "vitest/config"

export default defineConfig({
  resolve: {
    alias: {
      "@effect-corpus/version": fileURLToPath(new URL("./version.ts", import.meta.url))
    }
  },
  test: {
    include: ["cases/**/*.test.ts"],
    setupFiles: ["./timeout-observer.ts"],
    testTimeout: 2_000,
    hookTimeout: 3_000,
    fileParallelism: false,
    maxWorkers: 1,
    isolate: true,
    retry: 0
  }
})
