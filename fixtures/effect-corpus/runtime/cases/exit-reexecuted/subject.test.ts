import { it } from "@effect/vitest"
import { Effect } from "effect"
import { completion } from "./subject.js"
it.effect("an Exit returned directly is itself executed", () => Effect.runSyncExit(completion))
