import { fileURLToPath, URL } from 'node:url';
import { defineConfig } from 'vitest/config';

/** 前端单元测试配置：纯逻辑模块在 node 环境运行，locale 在 setup 中初始化。 */
export default defineConfig({
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url))
    }
  },
  test: {
    environment: 'node',
    setupFiles: ['./tests/setup.ts'],
    include: ['src/**/*.test.ts']
  }
});
