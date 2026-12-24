#!/usr/bin/env node
/**
 * 游戏门户数据同步器（4.12.87 起）
 *
 * 唯一手工数据源：projects.json（数组）。
 * 本脚本把它同步到三处消费端：
 *   1. projects.js                —— 独立门户 file:// 下用 <script src> 载入（绕开 fetch CORS）
 *   2. 游戏项目门户.html           —— RAW_DATA 的内联兜底数组（window.PORTAL_DATA 优先）
 *   3. ../../rust/pchabit-shell/dist/pages/portal.html
 *                                  —— PChabit 壳门户页首屏兜底；运行时 portal_data
 *                                     命令返回编译期 include_str! 的同一份 JSON 并覆盖
 *
 * 注意：Rust 端通过 include_str!("../../../integrations/game-portal/projects.json")
 * 在编译期内嵌数据，因此改完 JSON 跑本脚本后，还必须重新构建 pchabit-shell 才会在壳内生效。
 *
 * 用法：node sync-data.cjs
 */
const fs = require('fs');
const path = require('path');

const here = __dirname;
const jsonPath = path.join(here, 'projects.json');
const standaloneHtml = path.join(here, '游戏项目门户.html');
const distHtml = path.join(here, '..', '..', 'rust', 'pchabit-shell', 'dist', 'pages', 'portal.html');

const data = JSON.parse(fs.readFileSync(jsonPath, 'utf8'));
if (!Array.isArray(data) || data.length === 0) {
  console.error('projects.json 必须是非空数组');
  process.exit(1);
}
const json2 = JSON.stringify(data, null, 2);

// 1) projects.js
fs.writeFileSync(
  path.join(here, 'projects.js'),
  `window.PORTAL_DATA = ${json2};\n`,
  'utf8',
);
console.log('[1/3] projects.js 已写入');

// 2) 独立门户 HTML：替换 RAW_DATA 三元表达式末尾的内联兜底数组
{
  let html = fs.readFileSync(standaloneHtml, 'utf8');
  const indented = json2.split('\n').map((line, i) => (i === 0 ? line : `    ${line}`)).join('\n');
  const re = /const RAW_DATA = \(window\.PORTAL_DATA[\s\S]*?\? window\.PORTAL_DATA : \[[\s\S]*?\n\s*\];/;
  if (!re.test(html)) {
    console.error('未在独立门户 HTML 中匹配到 RAW_DATA 内联数组，未改动。');
    process.exit(2);
  }
  html = html.replace(
    re,
    `const RAW_DATA = (window.PORTAL_DATA && window.PORTAL_DATA.length) ? window.PORTAL_DATA : ${indented};`,
  );
  fs.writeFileSync(standaloneHtml, html, 'utf8');
  // 回读校验：抽出内联 JSON 解析
  const check = fs.readFileSync(standaloneHtml, 'utf8');
  const m = check.match(/: (\[[\s\S]*?\n\s*\]);/);
  JSON.parse(m[1]);
  console.log('[2/3] 游戏项目门户.html 内联兜底已更新并通过解析校验');
}

// 3) PChabit dist 门户页：替换 let DATA = [ ... ];
{
  const target = path.resolve(distHtml);
  if (!fs.existsSync(target)) {
    console.warn(`[3/3] 跳过：${target} 不存在`);
  } else {
    let html = fs.readFileSync(target, 'utf8');
    const re = /let DATA = \[[\s\S]*?\n\s*\];/;
    if (!re.test(html)) {
      console.error('未在 dist portal.html 中匹配到 let DATA 内联数组，未改动。');
      process.exit(3);
    }
    html = html.replace(re, `let DATA = ${json2};`);
    fs.writeFileSync(target, html, 'utf8');
    const check = fs.readFileSync(target, 'utf8');
    const m = check.match(/let DATA = (\[[\s\S]*?\n\s*\]);/);
    JSON.parse(m[1]);
    console.log('[3/3] dist/pages/portal.html 首屏兜底已更新并通过解析校验');
  }
}

console.log(`完成，共 ${data.length} 个项目。`);
