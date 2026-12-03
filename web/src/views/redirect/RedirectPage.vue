<template>
  <div />
</template>

<script setup lang="ts">
import { onMounted } from 'vue';
import { useRoute, useRouter } from 'vue-router';

defineOptions({ name: 'RedirectPage' });

const route = useRoute();
const router = useRouter();

onMounted(() => {
  const path = (route.query.path as string) || '/dashboard';
  router.replace(path);
});
</script>
