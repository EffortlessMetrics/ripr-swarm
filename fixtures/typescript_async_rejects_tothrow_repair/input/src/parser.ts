export async function parseAsync(input: number): Promise<number> {
    if (input < 0) {
        throw new TypeError("negative input");
    }
    return input;
}

export function parseSync(input: number): number {
    if (input < 0) {
        throw new TypeError("negative input");
    }
    return input;
}
