export class Swapped {
    rate = (total: number): number => {
        if (total >= 70) {
            return 3;
        }
        return 4;
    };

    constructor(rate: (total: number) => number) {
        this.rate = rate;
    }
}
