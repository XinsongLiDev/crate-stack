import { defineStore } from 'pinia';
import { ref } from 'vue';

/** 一个正在流式落盘的下载任务。 */
export interface DownloadTask {
  id: string;
  fileName: string;
  receivedBytes: number;
  /** 服务端未提供 Content-Length 时为 undefined，进度条退化为不定态。 */
  totalBytes?: number;
  /** 取消回调：中断 fetch 并由写入方回滚半截文件。 */
  cancel?: () => void;
}

/** 下载进度状态，供布局层统一渲染进度浮层。 */
export const useDownloadStore = defineStore('download', () => {
  const tasks = ref<DownloadTask[]>([]);

  /** 登记一个下载任务。 */
  function start(task: DownloadTask): void {
    tasks.value.push(task);
  }

  /** 更新已接收字节数。 */
  function progress(id: string, receivedBytes: number, totalBytes?: number): void {
    const task = tasks.value.find((item) => item.id === id);
    if (!task) {
      return;
    }
    task.receivedBytes = receivedBytes;
    if (totalBytes !== undefined) {
      task.totalBytes = totalBytes;
    }
  }

  /** 移除已结束（成功、失败或取消）的下载任务。 */
  function finish(id: string): void {
    tasks.value = tasks.value.filter((item) => item.id !== id);
  }

  return { tasks, start, progress, finish };
});
