import { fileURLToPath, URL } from 'node:url';
import vue from '@vitejs/plugin-vue';
import UnoCSS from 'unocss/vite';
import { defineConfig, loadEnv } from 'vite';

/**
 * Vite 构建配置。
 *
 * 开发态通过 dev server 代理转发到后端，生产态由同源反向代理托管，避免浏览器跨域。
 * 前端统一以 VITE_APP_BASE_API 作为前缀，代理负责把它改写为后端真实前缀 /api。
 * 另外直通后端自带的 /swagger-ui（静态资源随二进制内嵌），让「接口文档」页能在开发态内嵌调试。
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
        },
        // Swagger UI 由后端直接提供，路径无需改写；生产环境由反向代理转发同一前缀。
        '/swagger-ui': {
          target,
          changeOrigin: true
        },
        // Swagger UI 的 swagger-initializer.js 用绝对路径 /api/openapi.json 拉取文档，
        // 开发态必须把 /api 也转发到后端，否则该请求会命中 SPA 回退拿到 index.html。
        '/api': {
          target,
          changeOrigin: true
        }
      }
    },
    build: {
      outDir: 'dist',
      // 供 scripts/check-web-bundle.mjs 按入口与分包预算校验产物。
      manifest: true,
      chunkSizeWarningLimit: 1500,
      rolldownOptions: {
        output: {
          codeSplitting: {
            groups: [
              {
                name: 'element-plus-icons',
                test: /node_modules[\\/]@element-plus[\\/]/,
                priority: 40
              },
              {
                name: 'element-plus',
                test: /node_modules[\\/]element-plus[\\/]/,
                priority: 30
              },
              {
                name: 'vue-vendor',
                test: /node_modules[\\/](?:@vue|vue|vue-router|vue-i18n|pinia|@intlify|@vueuse)[\\/]/,
                priority: 20
              },
              {
                name: 'vendor',
                test: /node_modules[\\/]/,
                priority: 10
              }
            ]
          }
        }
      }
    }
  };
});
