import { beforeEach } from "vitest"

// Vitest 3's JSON reporter can retain only STACK_TRACE_ERROR for a timeout.
// Preserve the actual abort reason before that lossy stack serialization.
beforeEach(context => {
  context.signal.addEventListener("abort", () => {
    const reason: unknown = context.signal.reason
    if (reason instanceof Error && /^(Test|Hook) timed out in \d+ms\./.test(reason.message)) {
      Object.assign(context.task.meta, {
        riprEffectTimeout: {
          origin: reason.message.startsWith("Hook") ? "hook" : "test",
          message: reason.message
        }
      })
    }
  }, { once: true })
})
