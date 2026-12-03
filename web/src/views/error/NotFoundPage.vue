<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <el-result icon="warning" title="页面不存在" sub-title="请从左侧菜单选择要访问的功能页面。">
        <template #extra>
          <el-button type="primary" @click="router.push('/dashboard')">返回运行概览</el-button>
        </template>
      </el-result>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { useRouter } from 'vue-router';

defineOptions({ name: 'NotFoundPage' });

const router = useRouter();
</script>
