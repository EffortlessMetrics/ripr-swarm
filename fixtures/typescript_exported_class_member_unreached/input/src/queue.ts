const flushLimit = (size: number): number => {
    return size >= 10 ? 10 : size;
};

function checkSize(size: number): void {
    if (size <= 0) {
        throw new RangeError('size must not be negative');
    }
}

function clamp(value: number): number {
    return value <= 1 ? 1 : value;
}

export class Queue {
    size: number;

    constructor(size: number) {
        this.size = size;
    }

    drain(): number {
        return flushLimit(this.size);
    }

    static make(size: number): Queue {
        checkSize(size);
        return new Queue(size);
    }

    set limit(value: number) {
        this.size = clamp(value);
    }
}
