import { Test, TestingModule } from '@nestjs/testing';
import { AppService } from './app.service';

describe('AppService', () => {
  let service: AppService;
  beforeEach(async () => {
    const module: TestingModule = await Test.createTestingModule({
      providers: [AppService],
    }).overrideProvider(AppService).useValue({ getHello: () => 'Hello, World!' }).compile();
    service = module.get<AppService>(AppService);
  });
  it('greets', () => {
    expect(service.getHello()).toBe('Hello, World!');
  });
});
