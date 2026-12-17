import { vi } from 'vitest';

/** Node 环境没有 localStorage 与 window，测试前提供内存实现，供 i18n 与上传工具使用。 */
class MemoryStorage implements Storage {
  private readonly store = new Map<string, string>();

  get length(): number {
    return this.store.size;
  }

  clear(): void {
    this.store.clear();
  }

  getItem(key: string): string | null {
    return this.store.get(key) ?? null;
  }

  key(index: number): string | null {
    return [...this.store.keys()][index] ?? null;
  }

  removeItem(key: string): void {
    this.store.delete(key);
  }

  setItem(key: string, value: string): void {
    this.store.set(key, value);
  }
}

const storage = new MemoryStorage();
vi.stubGlobal('localStorage', storage);
vi.stubGlobal('window', {
  localStorage: storage,
  setTimeout: (handler: () => void, timeout?: number) => setTimeout(handler, timeout),
  clearTimeout: (handle?: ReturnType<typeof setTimeout>) => clearTimeout(handle)
});
