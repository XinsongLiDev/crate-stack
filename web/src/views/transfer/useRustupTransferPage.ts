/**
 * rustup 导入导出页面的页面级装配：在 useRustupTransfer 之上补充动作并发状态、
 * 多卷产物列表、导出命令分派与快照补拉对话框状态，页面只负责模板与解构。
 */
import { computed, ref, watch } from 'vue';
import { useRustupTransfer } from './useRustupTransfer';

export function useRustupTransferPage() {
  const transfer = useRustupTransfer();
  const supplementVisible = ref(false);
  const supplementSnapshotId = ref<number | null>(null);
  const exportAdvancedOpen = ref(false);

  /** 打开导入结果快照的补拉对话框。 */
  function openSupplement(snapshotId: number | null | undefined): void {
    if (!snapshotId) {
      return;
    }
    supplementSnapshotId.value = snapshotId;
    supplementVisible.value = true;
  }

  /** 多卷导出结果中的卷文件列表。 */
  const volumeArtifacts = computed(() =>
    (transfer.volumeResult.value?.volumeFileNames ?? []).map((name) => ({ name }))
  );

  /** 导出动作执行中：避免同时触发多个导出请求。 */
  const exportActionBusy = computed(
    () =>
      transfer.prechecking.value ||
      transfer.exporting.value ||
      transfer.exportingSelection.value ||
      transfer.voluming.value ||
      transfer.taskCreating.value
  );

  /** 导出更多动作；创建任务成功后切到任务跟踪页签。 */
  watch(transfer.activeTab, () => {
    transfer.formError.value = '';
  });

  async function handleExportCommand(command: string): Promise<void> {
    if (command === 'task') {
      const previousTaskId = transfer.exportTaskId.value;
      await transfer.createExportTask();
      if (transfer.exportTaskId.value && transfer.exportTaskId.value !== previousTaskId) {
        transfer.activeTab.value = 'task';
      }
      return;
    }
    if (command === 'precheck') {
      await transfer.runPrecheck();
      return;
    }
    if (command === 'multi') {
      await transfer.exportMultiVolume();
      return;
    }
    if (command === 'direct') {
      await transfer.exportDirect();
    }
  }

  return {
    ...transfer,
    supplementVisible,
    supplementSnapshotId,
    openSupplement,
    exportAdvancedOpen,
    volumeArtifacts,
    exportActionBusy,
    handleExportCommand
  };
}
