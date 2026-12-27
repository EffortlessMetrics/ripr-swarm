import { expect, it } from "@effect/vitest"
import { Effect, Exit } from "effect"
import { request } from "./subject.js"
it.effect("returns a materialized Exit without inspecting it", () => Effect.exit(request()))
