#!/usr/bin/env node
/**
 * 守卫前端样式纪律：样式只能来自 UnoCSS。
 *
 * 规则来源 web/AGENTS.md 的「UnoCSS 约定」：
 * 1. .vue 里不允许出现 <style> / <style scoped>；
 * 2. web/src 下除 styles/index.css 外不允许有 .css / .scss 文件；
 * 3. 模板里不允许出现字面色值（#fff、rgb(...)），必须用语义色。
 *
 * 只做静态文本扫描，不依赖前端构建，可在 CI 的任意阶段执行。
 */
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const srcDir = join(root, 'web', 'src');
const allowedCss = new Set(['styles/index.css']);

/** 递归收集源文件。 */
function walk(dir, out = []) {
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) {
      walk(full, out);
    } else {
      out.push(full);
    }
  }
  return out;
}

const violations = [];
for (const file of walk(srcDir)) {
  const rel = relative(srcDir, file).split('\\').join('/');

  if (/\.(css|scss|sass|less)$/.test(rel)) {
    if (!allowedCss.has(rel)) {
      violations.push(`${rel}: 不允许新增样式文件，样式请写进 web/uno.config.ts`);
    }
    continue;
  }

  if (!rel.endsWith('.vue')) {
    continue;
  }

  const text = readFileSync(file, 'utf8');
  if (/<style[\s>]/.test(text)) {
    violations.push(`${rel}: 不允许 <style> 块，请改用 UnoCSS 类名或 shortcuts`);
  }
  // 只看模板部分，脚本里的正则与注释不算。
  const template = text.split(/<script/)[0];
  const literal = template.match(/#[0-9a-fA-F]{3,8}\b|\brgba?\(/);
  if (literal) {
    violations.push(`${rel}: 模板中出现字面色值 ${literal[0]}，请改用 text-app-* / bg-app-* 等语义色`);
  }
  // 静态 style 属性等于绕过 UnoCSS：宽度用 w-*、间距用 mt/mb/p-*。
  // 动态 :style 绑定（运行时算出的坐标等）不受限制，故只看不带冒号的写法。
  const staticStyle = template.match(/\sstyle="([^"]*)"/);
  if (staticStyle) {
    violations.push(
      `${rel}: 模板中出现静态 style="${staticStyle[1]}"，请改用 UnoCSS 类名（如 w-[220px]、mb-3）`,
    );
  }
}

if (violations.length > 0) {
  console.error('前端样式纪律检查未通过：');
  for (const item of violations) {
    console.error('  - ' + item);
  }
  process.exit(1);
}
console.log('前端样式纪律检查通过：无 <style> 块、无额外样式文件、无字面色值、无静态 style 属性');
