import { Stream } from "effect"
export const values = Stream.fromIterable([1, 2, 3]).pipe(Stream.map(value => value * 2))
