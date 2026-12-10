import { constantRoutes } from './index';
import type { RouteRecordRaw } from 'vue-router';
import {
  LEVEL_ANONYMOUS,
  LEVEL_VIEWER,
  LEVEL_OPERATOR,
  LEVEL_SUPER_ADMIN
} from '@/store/session';

export { LEVEL_ANONYMOUS, LEVEL_VIEWER, LEVEL_OPERATOR, LEVEL_SUPER_ADMIN };

/** 菜单项。 */
export interface MenuItem {
  path: string;
  /** 标题的 i18n 键（menu.* 域），渲染时用 t(title) 求值，切换语言即时生效。 */
  title: string;
  icon?: string;
  /** 进入该菜单所需的最低访问级别，缺省为匿名可见。 */
  level?: number;
  children?: MenuItem[];
}

/** 拼接父子路径。 */
function joinPath(parent: string, child: string): string {
  if (child.startsWith('/')) {
    return child;
  }
  return `${parent.replace(/\/$/, '')}/${child}`;
}

/** 把路由表转换为菜单树。 */
function toMenu(routes: RouteRecordRaw[], parentPath = ''): MenuItem[] {
  const items: MenuItem[] = [];
  for (const route of routes) {
    const meta = (route.meta ?? {}) as { title?: string; icon?: string; hidden?: boolean; level?: number };
    if (meta.hidden) {
      continue;
    }
    const fullPath = route.path.startsWith('/') ? route.path : joinPath(parentPath, route.path);
    if (route.children && route.children.length > 0) {
      const children = toMenu(route.children, fullPath).filter((child) => child.title);
      if (children.length === 1 && !meta.title) {
        items.push(children[0]);
        continue;
      }
      if (children.length > 0) {
        items.push({ path: fullPath, title: meta.title ?? '', icon: meta.icon, level: meta.level, children });
      }
      continue;
    }
    if (meta.title) {
      items.push({ path: fullPath, title: meta.title, icon: meta.icon, level: meta.level });
    }
  }
  return items;
}

/** 侧边栏菜单数据。 */
export const menuItems: MenuItem[] = toMenu(constantRoutes);

/** 按访问级别裁剪菜单：子项全被过滤的分组也一并隐藏。 */
export function filterMenu(items: MenuItem[], level: number): MenuItem[] {
  const result: MenuItem[] = [];
  for (const item of items) {
    if ((item.level ?? LEVEL_ANONYMOUS) > level) {
      continue;
    }
    if (item.children && item.children.length > 0) {
      const children = filterMenu(item.children, level);
      if (children.length === 0) {
        continue;
      }
      result.push({ ...item, children });
      continue;
    }
    result.push(item);
  }
  return result;
}
