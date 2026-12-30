import { it } from "@effect/vitest"
import { Effect } from "effect"
import { completion } from "./subject.js"
it.effect("an Exit nested inside succeed remains a value", () => Effect.succeed(Effect.runSyncExit(completion)))
