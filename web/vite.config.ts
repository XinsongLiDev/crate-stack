import { fileURLToPath, URL } from 'node:url';
import vue from '@vitejs/plugin-vue';
import UnoCSS from 'unocss/vite';
import { defineConfig, loadEnv } from 'vite';

/**
 * Vite 构建配置。
 *
 * 开发态通过 dev server 代理转发到后端，生产态由同源反向代理托管，避免浏览器跨域。
 * 前端统一以 VITE_APP_BASE_API 作为前缀，代理负责把它改写为后端真实前缀 /api。
 */
export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, process.cwd(), '');
  const baseApi = env.VITE_APP_BASE_API || '/dev-api';
  const target = env.VITE_APP_PROXY_TARGET || 'http://localhost:8080';
  return {
    base: env.VITE_APP_CONTEXT_PATH || '/',
    resolve: {
      alias: {
        '@': fileURLToPath(new URL('./src', import.meta.url))
      }
    },
    // UnoCSS 在构建期扫描模板与脚本，按需生成工具类与 shortcuts 的 CSS。
    plugins: [vue(), UnoCSS()],
    server: {
      host: '0.0.0.0',
      port: Number(env.VITE_APP_PORT || 8090),
      proxy: {
        [baseApi]: {
          target,
          changeOrigin: true,
          ws: true,
          rewrite: (path: string) => path.replace(new RegExp('^' + baseApi), '/api')
        }
      }
    },
    build: {
      outDir: 'dist',
      chunkSizeWarningLimit: 1500
    }
  };
});
