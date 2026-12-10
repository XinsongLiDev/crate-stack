#!/usr/bin/env node
/**
 * 校验 zh-CN 与 en-US 语言包的键集合完全一致。
 *
 * 语言包由 src/i18n/index.ts 用 import.meta.glob 自动合并，缺键在运行时
 * 只会静默回退（missingWarn/fallbackWarn 关闭），必须在 CI 中提前拦截。
 * 本脚本只做静态文本解析，不引入前端构建依赖。
 */
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const localesDir = join(root, 'web', 'src', 'i18n', 'locales');

/** 从语言模块文本中提取扁平键：'key': 或 "key": 形式。 */
function extractKeys(text) {
  const keys = new Set();
  const pattern = /['"]((?:[^'".\s]+\.)+[^'".\s]+)['"]\s*:/g;
  let match;
  while ((match = pattern.exec(text)) !== null) {
    keys.add(match[1]);
  }
  return keys;
}

/** 汇总某语言全部模块的键。 */
function collect(locale) {
  const directory = join(localesDir, locale);
  const keys = new Set();
  for (const file of readdirSync(directory).filter((name) => name.endsWith('.ts'))) {
    for (const key of extractKeys(readFileSync(join(directory, file), 'utf8'))) {
      if (keys.has(key)) {
        throw new Error(`[${locale}] 重复键: ${key} (${file})`);
      }
      keys.add(key);
    }
  }
  return keys;
}

const zh = collect('zh-CN');
const en = collect('en-US');
const missingInEn = [...zh].filter((key) => !en.has(key));
const missingInZh = [...en].filter((key) => !zh.has(key));
if (missingInEn.length || missingInZh.length) {
  console.error('语言包键集合不一致：');
  if (missingInEn.length) console.error('  en-US 缺少:', missingInEn.join(', '));
  if (missingInZh.length) console.error('  zh-CN 缺少:', missingInZh.join(', '));
  process.exit(1);
}
console.log(`i18n 键一致：zh-CN/en-US 各 ${zh.size} 个键`);
