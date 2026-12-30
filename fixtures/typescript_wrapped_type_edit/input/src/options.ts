export interface Options {
    key: string;
    wait: number;
    maxWait: number;
}

export const defaults: Omit<
    Required<Options>,
    'key' | 'maxWait'
> = {
    wait: 2,
};

export function remaining(options: Options, now: number): number {
    return Math.max(options.wait - now, 1);
}
