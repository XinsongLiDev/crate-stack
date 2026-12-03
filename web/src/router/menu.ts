import { constantRoutes } from './index';
import type { RouteRecordRaw } from 'vue-router';

/** 菜单项。 */
export interface MenuItem {
  path: string;
  title: string;
  icon?: string;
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
    const meta = (route.meta ?? {}) as { title?: string; icon?: string; hidden?: boolean };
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
        items.push({ path: fullPath, title: meta.title ?? '', icon: meta.icon, children });
      }
      continue;
    }
    if (meta.title) {
      items.push({ path: fullPath, title: meta.title, icon: meta.icon });
    }
  }
  return items;
}

/** 侧边栏菜单数据。 */
export const menuItems: MenuItem[] = toMenu(constantRoutes);
