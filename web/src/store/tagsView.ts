import { defineStore } from 'pinia';
import { ref } from 'vue';

const STORAGE_KEY = 'cratestack-tags-view';

/** 已访问页签。 */
export interface VisitedView {
  /** 路由路径，作为页签唯一键。 */
  path: string;
  /** 页签标题，来自路由 meta.title。 */
  title: string;
  /** 是否为常驻页签，常驻页签不可关闭。 */
  affix: boolean;
}

/** 读取本地会话缓存的页签。 */
function readPersisted(): VisitedView[] {
  try {
    const raw = sessionStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return [];
    }
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) {
      return [];
    }
    return parsed.filter(
      (item): item is VisitedView =>
        !!item && typeof item.path === 'string' && typeof item.title === 'string'
    );
  } catch {
    return [];
  }
}

/**
 * 页签状态。
 *
 * 页签集合持久化在 sessionStorage，刷新浏览器后仍保留已打开页面；
 * 常驻页签（路由 meta.affix 为 true）永远保留且不可关闭。
 */
export const useTagsViewStore = defineStore('tagsView', () => {
  const visitedViews = ref<VisitedView[]>(readPersisted());

  /** 写回会话缓存。 */
  function persist(): void {
    try {
      sessionStorage.setItem(STORAGE_KEY, JSON.stringify(visitedViews.value));
    } catch {
      // 会话缓存不可用时退化为内存态，不影响页面使用。
    }
  }

  /** 追加或更新页签。 */
  function addView(view: VisitedView): void {
    const existing = visitedViews.value.find((item) => item.path === view.path);
    if (existing) {
      existing.title = view.title;
      existing.affix = view.affix;
      persist();
      return;
    }
    visitedViews.value.push({ ...view });
    persist();
  }

  /** 关闭指定页签，返回是否发生关闭。 */
  function removeView(path: string): boolean {
    const index = visitedViews.value.findIndex((item) => item.path === path);
    if (index < 0 || visitedViews.value[index].affix) {
      return false;
    }
    visitedViews.value.splice(index, 1);
    persist();
    return true;
  }

  /** 关闭除指定页签外的其他页签，常驻页签保留。 */
  function removeOthers(path: string): void {
    visitedViews.value = visitedViews.value.filter((item) => item.affix || item.path === path);
    persist();
  }

  /** 关闭指定页签左侧的页签，常驻页签保留。 */
  function removeLeft(path: string): void {
    const index = visitedViews.value.findIndex((item) => item.path === path);
    if (index < 0) {
      return;
    }
    visitedViews.value = visitedViews.value.filter((item, position) => position >= index || item.affix);
    persist();
  }

  /** 关闭指定页签右侧的页签，常驻页签保留。 */
  function removeRight(path: string): void {
    const index = visitedViews.value.findIndex((item) => item.path === path);
    if (index < 0) {
      return;
    }
    visitedViews.value = visitedViews.value.filter((item, position) => position <= index || item.affix);
    persist();
  }

  /** 关闭全部可关闭页签，常驻页签保留。 */
  function removeAll(): void {
    visitedViews.value = visitedViews.value.filter((item) => item.affix);
    persist();
  }

  return { visitedViews, addView, removeView, removeOthers, removeLeft, removeRight, removeAll };
});
