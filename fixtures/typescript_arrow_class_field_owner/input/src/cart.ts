export class Cart {
    fee = (total: number): number => {
        if (total >= 50) {
            return 0;
        }
        return 5;
    };

    points = (total: number): number => {
        if (total >= 20) {
            return 2;
        }
        return 1;
    };
}
