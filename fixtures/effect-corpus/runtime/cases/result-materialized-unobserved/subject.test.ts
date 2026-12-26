import { expect, it } from "@effect/vitest"
import { Effect, Exit } from "effect"
import { request } from "./subject.js"
import { materialize } from "@effect-corpus/version"
it.effect("returns a materialized Either or Result", () => materialize(request()))
