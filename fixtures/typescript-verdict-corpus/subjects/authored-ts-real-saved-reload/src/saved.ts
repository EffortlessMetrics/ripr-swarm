export interface TextStorage<T> {
  getItem: (name: string) => T | null | Promise<T | null>
}

export interface SavedOptions<T> {
  /** Name of the saved value */
  name: string
  storage: TextStorage<T>
  /** Called when a load starts. The returned function is called when it ends. */
  onLoad?: () => ((value?: T, error?: unknown) => void) | void
}

export interface Saved<T> {
  get: () => T
  reload: () => Promise<void>
}

type CreateSaved = <T>(initial: T, options: SavedOptions<T>) => Saved<T>

type SavedImpl = (initial: unknown, options: SavedOptions<unknown>) => Saved<unknown>

const savedImpl: SavedImpl = (initial, options) => {
  let value = initial
  let loadVersion = 0

  const load = () => {
    // Count the loads, so that an older one can see that it was overtaken
    const currentVersion = ++loadVersion
    const afterLoad = options.onLoad?.() || undefined

    return Promise.resolve()
      .then(() => options.storage.getItem(options.name))
      .then((stored) => {
        // Stop if a newer load has started
        if (currentVersion !== loadVersion) {
          return
        }
        if (stored !== null) {
          value = stored
        }
        afterLoad?.(value, undefined)
      })
      .catch((e: Error) => {
        // Stop if a newer load has started
        if (currentVersion !== loadVersion) {
          return
        }
        afterLoad?.(undefined, e)
      })
  }

  return {
    get: () => value,
    reload: async () => load(),
  }
}

export const saved = savedImpl as unknown as CreateSaved
