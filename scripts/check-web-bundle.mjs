#!/usr/bin/env node
/**
 * 校验前端构建产物的体积预算与入口依赖。
 *
 * 依赖 web/vite.config.ts 开启 build.manifest 并使用 Rolldown codeSplitting 分包；
 * 构建后读取 web/dist/.vite/manifest.json，失败时列出超限项并以非零退出码结束。
 *
 * 预算（2026-12 基线：入口 204.74 kB、最大分包 element-plus 905.54 kB、入口静态依赖
 * 合计 1376.64 kB / gzip 438.93 kB）：
 * - 入口 JS 不得大于 500 kB；
 * - 任意 JS 分包不得大于 1000 kB；
 * - 入口静态依赖（入口 + 递归静态 imports）原始体积合计不得大于 1600 kB；
 * - 入口静态依赖 gzip 后合计不得大于 500 kB。
 */
import { readFileSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const distDir = join(root, 'web', 'dist');
const manifestPath = join(distDir, '.vite', 'manifest.json');

const BUDGETS = {
  entryBytes: 500 * 1024,
  anyChunkBytes: 1000 * 1024,
  initialRawBytes: 1600 * 1024,
  initialGzipBytes: 500 * 1024
};

function formatBytes(bytes) {
  return bytes >= 1024 * 1024
    ? (bytes / (1024 * 1024)).toFixed(2) + ' MiB'
    : (bytes / 1024).toFixed(2) + ' KiB';
}

let manifest;
try {
  manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
} catch (error) {
  console.error('读取 Vite manifest 失败，请先执行 npm run build --prefix web：' + error.message);
  process.exit(1);
}

const entries = Object.entries(manifest).filter(([, record]) => record.isEntry);
if (entries.length !== 1) {
  console.error('期望恰好一个入口 chunk，实际找到 ' + entries.length + ' 个');
  process.exit(1);
}

const violations = [];
const chunks = new Map();

function readChunk(record) {
  if (!record.file || !record.file.endsWith('.js')) {
    return null;
  }
  if (!chunks.has(record.file)) {
    const path = join(distDir, record.file);
    const size = statSync(path).size;
    const gzip = gzipSync(readFileSync(path)).length;
    chunks.set(record.file, { size, gzip });
  }
  return { file: record.file, ...chunks.get(record.file) };
}

function collectImports(key, seen = new Set()) {
  if (seen.has(key)) {
    return seen;
  }
  seen.add(key);
  const record = manifest[key];
  if (!record) {
    return seen;
  }
  for (const imported of record.imports ?? []) {
    collectImports(imported, seen);
  }
  return seen;
}

const [entryKey, entryRecord] = entries[0];
const entry = readChunk(entryRecord);
if (!entry) {
  console.error('入口 chunk 不是 JS 文件：' + entryRecord.file);
  process.exit(1);
}
if (entry.size > BUDGETS.entryBytes) {
  violations.push('入口 ' + entry.file + ' ' + formatBytes(entry.size) + ' 超过预算 ' + formatBytes(BUDGETS.entryBytes));
}

for (const [key, record] of Object.entries(manifest)) {
  const chunk = readChunk(record);
  if (!chunk) {
    continue;
  }
  if (chunk.size > BUDGETS.anyChunkBytes) {
    violations.push('分包 ' + chunk.file + ' (' + key + ') ' + formatBytes(chunk.size) + ' 超过预算 ' + formatBytes(BUDGETS.anyChunkBytes));
  }
}

const initialFiles = new Set();
for (const key of collectImports(entryKey)) {
  const chunk = readChunk(manifest[key]);
  if (chunk) {
    initialFiles.add(chunk.file);
  }
}
let initialRaw = 0;
let initialGzip = 0;
for (const file of initialFiles) {
  const chunk = chunks.get(file);
  initialRaw += chunk.size;
  initialGzip += chunk.gzip;
}
if (initialRaw > BUDGETS.initialRawBytes) {
  violations.push('入口静态依赖原始体积合计 ' + formatBytes(initialRaw) + ' 超过预算 ' + formatBytes(BUDGETS.initialRawBytes));
}
if (initialGzip > BUDGETS.initialGzipBytes) {
  violations.push('入口静态依赖 gzip 合计 ' + formatBytes(initialGzip) + ' 超过预算 ' + formatBytes(BUDGETS.initialGzipBytes));
}

if (violations.length > 0) {
  console.error('前端构建体积预算未通过：');
  for (const item of violations) {
    console.error('  - ' + item);
  }
  process.exit(1);
}

console.log(
  '前端构建体积预算通过：入口 ' +
    formatBytes(entry.size) +
    '，最大分包 ' +
    formatBytes(Math.max(...[...chunks.values()].map((chunk) => chunk.size))) +
    '，入口静态依赖 ' +
    initialFiles.size +
    ' 个文件合计 ' +
    formatBytes(initialRaw) +
    ' / gzip ' +
    formatBytes(initialGzip)
);
