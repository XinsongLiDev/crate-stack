import { createApp } from 'vue';
import { createPinia } from 'pinia';
import ElementPlus from 'element-plus';
import * as ElementPlusIconsVue from '@element-plus/icons-vue';
import 'element-plus/dist/index.css';
import 'element-plus/theme-chalk/dark/css-vars.css';
import 'nprogress/nprogress.css';
// UnoCSS 生成层放在组件库之后，工具类才能覆盖 Element Plus 的默认值。
import 'virtual:uno.css';
import './styles/index.scss';
import App from './App.vue';
import router from './router';
import { i18n } from './i18n';
import { applyTheme, readThemeMode } from './utils/theme';

// 挂载前先落主题，避免深色用户看到一帧白屏。
applyTheme(readThemeMode());

const app = createApp(App);

for (const [key, component] of Object.entries(ElementPlusIconsVue)) {
  app.component(key, component);
}

app.use(createPinia());
app.use(i18n);
app.use(router);
// 组件库语言由 App.vue 的 el-config-provider 按当前语言下发，这里只给默认值兜底。
app.use(ElementPlus, { size: 'default' });
app.mount('#app');
