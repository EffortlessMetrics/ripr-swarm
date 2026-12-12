const validate = (interval: number, strict: boolean): void => {
    if (strict && interval === 0) {
        throw new TypeError('strict requires a nonzero interval');
    }
};

export default class Queue {
    interval: number;

    constructor(options: { interval: number; strict: boolean }) {
        validate(options.interval, options.strict);
        this.interval = options.interval;
    }
}
