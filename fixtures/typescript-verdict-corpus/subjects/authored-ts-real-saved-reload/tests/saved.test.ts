import { describe, expect, it, vi } from 'vitest'
import { saved } from '../src/index.ts'

describe('saved', () => {
  it('starts with the initial value', () => {
    const count = saved(0, { name: 'count', storage: { getItem: () => 5 } })
    expect(count.get()).toBe(0)
  })

  it('reads the stored value', async () => {
    const count = saved(0, { name: 'count', storage: { getItem: () => 5 } })
    await count.reload()
    expect(count.get()).toBe(5)
  })

  it('keeps the value when nothing is stored', async () => {
    const count = saved(3, { name: 'count', storage: { getItem: () => null } })
    await count.reload()
    expect(count.get()).toBe(3)
  })

  it('ignores a load that a newer one overtook', async () => {
    let release: (value: number) => void = () => {}
    const slow = new Promise<number>((resolve) => {
      release = resolve
    })
    const answers = [slow, Promise.resolve(2)]
    const count = saved(0, {
      name: 'count',
      storage: { getItem: () => answers.shift() ?? null },
    })
    const first = count.reload()
    await count.reload()
    release(1)
    await first
    expect(count.get()).toBe(2)
  })

  it('passes a storage error to the listener', async () => {
    const ended = vi.fn()
    const count = saved(0, {
      name: 'count',
      storage: { getItem: () => Promise.reject(new Error('disk')) },
      onLoad: () => ended,
    })
    await count.reload()
    expect(ended).toHaveBeenCalledWith(undefined, new Error('disk'))
  })
})
