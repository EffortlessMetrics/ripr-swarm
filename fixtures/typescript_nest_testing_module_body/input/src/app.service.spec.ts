import { Test, TestingModule } from '@nestjs/testing';
import { AppService } from './app.service';

describe('AppService', () => {
  it('greets', async () => {
    const module: TestingModule = await Test.createTestingModule({
      providers: [AppService],
    }).compile();
    const service = module.get<AppService>(AppService);
    expect(service.getHello()).toBe('Hello, World!');
  });
});
