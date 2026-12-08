<template>
  <el-config-provider :locale="elementLocale">
    <router-view />
  </el-config-provider>
</template>

<script setup lang="ts">
import { computed, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { useRoute } from 'vue-router';
import { translate } from '@/i18n';
import zhCn from 'element-plus/es/locale/lang/zh-cn';
import enUs from 'element-plus/es/locale/lang/en';

defineOptions({ name: 'App' });

const { locale } = useI18n();
const route = useRoute();

/** Element Plus 自带组件的文案（分页、日期、空表格等）跟随应用语言。 */
const elementLocale = computed(() => (locale.value === 'en-US' ? enUs : zhCn));

/**
 * 浏览器标题跟着语言与当前路由一起变。
 *
 * 放在根组件而不是导航栏里：语言切换、路由跳转、登录跳转都会经过这里，
 * 页面组件无需再关心 document.title。
 */
watch(
  [locale, () => route.meta?.title],
  () => {
    const titleKey = (route.meta?.title as string) || '';
    document.title = titleKey ? translate('router.title', { title: translate(titleKey) }) : translate('router.appTitle');
  },
  { immediate: true }
);
</script>
