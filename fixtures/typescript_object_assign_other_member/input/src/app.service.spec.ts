import { AppService } from './app.service';

describe('AppService', () => {
  it('greets', () => {
    const service = new AppService();
    Object.assign(service, { label: "x" });
    expect(service.getHello()).toBe('Hello, World!');
  });
});
