<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <el-result icon="warning" :title="t('error.notFound.title')" :sub-title="t('error.notFound.description')">
        <template #extra>
          <el-button type="primary" @click="router.push('/dashboard')">{{ t('error.notFound.back') }}</el-button>
        </template>
      </el-result>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { useRouter } from 'vue-router';
import { useI18n } from 'vue-i18n';

defineOptions({ name: 'NotFoundPage' });

const { t } = useI18n();
const router = useRouter();
</script>
