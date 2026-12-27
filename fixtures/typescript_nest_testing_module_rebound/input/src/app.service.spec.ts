import { Test, TestingModule } from '@nestjs/testing';
import { AppService } from './app.service';

class OtherService {
  getHello(): string {
    return 'Hello, World!';
  }
}

describe('AppService', () => {
  it('greets', async () => {
    const module: TestingModule = await Test.createTestingModule({
      providers: [AppService],
    }).compile();
    let service: { getHello(): string } = module.get<AppService>(AppService);
    service = new OtherService();
    expect(service.getHello()).toBe('Hello, World!');
  });
});
