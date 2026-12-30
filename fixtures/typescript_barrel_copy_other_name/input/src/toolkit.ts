import * as compat from "./compat";

export const toolkit = ((value: unknown) => value) as unknown as typeof compat;

Object.assign(toolkit, compat);
