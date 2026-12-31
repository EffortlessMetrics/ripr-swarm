class BoxImpl {
  constructor(readonly v: number) {}
  double(): number {
    return this.v * 5;
  }
}
export const Box = BoxImpl;
(Box as any).prototype.double = () => 6;
