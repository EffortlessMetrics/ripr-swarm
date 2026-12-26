import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { resource } from "./subject.js"
it.scoped("the registration supplies Scope", () =>
  Effect.map(resource, value => expect(value).toBe(42)))
