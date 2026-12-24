# ============================================================
#  模型对比报告 · 生图模型对比 v5 构建脚本
# ============================================================
#  用法（在项目根目录 E:\work\模型对比报告 下执行）：
#     pwsh -File 构建源\build.ps1
#     pwsh -File 构建源\build.ps1 -ExtractEcharts    # 重新从 v2 提取 ECharts 库
#
#  原理：把正文按章节拆成分块，与内嵌 ECharts 库按序拼接，
#        生成自包含单文件 HTML（约 1.2 MB，离线双击即开、无需联网）。
#        这样拆的目的：正文与 1 MB 图表库分开存放，改数据时只需编辑
#        对应分块，大库文件也不必反复经过 AI 上下文。
#
#  分块说明（均在 构建源\ 下）：
#    p1_head.html       <head> + 全部 CSS + header + v4 更新摘要 + 第 1 章 26 维参数总表
#    p2_bench.html      第 2 章 能力矩阵（15 项）+ 第 3 章 AA 双榜全量表格 + 图 3-1~3-6
#    p3_hw.html         第 4 章 硬件与速度实测（GPU 秒数 / 显存阶梯 / 量化 / 生态矩阵）
#    p4_profiles.html   第 5 章 五款模型档案 + 第 6 章 可视化中心容器 + 发布上榜时间线
#    p5c_ming.html      第 8 章 Ming-Image-0.2-Design 增补（规格 / 能力 / 评分 / 本地文件）
#    p5b_local.html     第 9 章 本地模型资产盘点（51 个文件 / 参数量 / 量化 / 配套 / 删减决策）
#    p5_select.html     第 7 章 选型建议 / 决策矩阵 / 组合方案
#    p5_heat.html       第 10 章 社区与生态热度（四维评分 / 热度总榜 / 本机社区产物）
#    p5_sources.html    第 11 章 数据来源与附录
#    echarts_block.html ECharts 内嵌库（<script>…</script>，约 1.0 MB，由 -ExtractEcharts 生成）
#    p6_charts.html     20 个 ECharts 实例配置（含单图错误隔离）+ </body></html>
#
#  输出：
#     ..\生图模型对比_Flux3Klein_QwenImage2.1_Fibo2_Krea2_MOSS-Image_v5.html  ← 交付物
#     构建源\preview.html                                                     ← 图表总览（仅供目检）
# ============================================================

param(
  [switch]$ExtractEcharts,       # 从 历史版本\ 的 v2 重新提取 ECharts 库
  [string]$V2Path = ""           # 可选：手动指定 v2 路径
)

$ErrorActionPreference = 'Stop'
$enc = New-Object System.Text.UTF8Encoding($false)   # UTF-8 无 BOM
$dir = $PSScriptRoot                                  # 构建源\
$root = Split-Path $dir -Parent                       # 模型对比报告\
$target = Join-Path $root '生图模型对比_Flux3Klein_QwenImage2.1_Fibo2_Krea2_MOSS-Image_v5.html'

# ---------- 可选：从 v2 重新提取内嵌 ECharts 库 ----------
if ($ExtractEcharts) {
  if (-not $V2Path) {
    $V2Path = Join-Path $root '历史版本\生图模型对比_Flux3Klein_QwenImage2.1_Fibo2_Krea2_MOSS-Image_v2.html'
  }
  if (-not (Test-Path $V2Path)) { throw "找不到 v2 源文件: $V2Path" }
  $lines = [System.IO.File]::ReadAllLines($V2Path, [System.Text.Encoding]::UTF8)
  # v2 里 ECharts 库位于第 333~380 行（<script> 开头、</script> 结尾，含 echarts 与 zrender）
  $start = -1; $end = -1
  for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($start -lt 0) {
      if ($i -gt 300 -and $lines[$i] -match '^\s*<script>\s*$') { $start = $i }
      continue
    }
    if ($lines[$i] -match '^\s*</script>\s*$') { $end = $i; break }
  }
  if ($start -lt 0 -or $end -lt 0) { throw "未能在 v2 中定位 ECharts 库所在的 <script> 块" }
  $block = $lines[$start..$end]
  $blockFile = Join-Path $dir 'echarts_block.html'
  [System.IO.File]::WriteAllLines($blockFile, $block, $enc)
  Write-Host ("已重新提取 ECharts 库：第 {0}~{1} 行，共 {2} 行 / {3:N0} 字节" -f `
    ($start + 1), ($end + 1), $block.Count, (Get-Item $blockFile).Length)
}

# ---------- 拼接主交付文件 ----------
$parts = @(
  'p1_head.html', 'p2_bench.html', 'p3_hw.html', 'p4_profiles.html',
  'p5_select.html', 'p5c_ming.html', 'p5d_ideo.html', 'p5b_local.html', 'p5_heat.html', 'p5_sources.html', 'echarts_block.html', 'p6_charts.html'
)
$sb = New-Object System.Text.StringBuilder
foreach ($p in $parts) {
  $f = Join-Path $dir $p
  if (-not (Test-Path $f)) { throw "缺少分块文件: $p" }
  [void]$sb.Append([System.IO.File]::ReadAllText($f, [System.Text.Encoding]::UTF8))
  [void]$sb.Append("`n")
}
[System.IO.File]::WriteAllText($target, $sb.ToString(), $enc)

$fi = Get-Item $target
Write-Host ("`n交付物：{0}" -f $fi.FullName)
Write-Host ("  大小 {0:N0} 字节    修改于 {1}" -f $fi.Length, $fi.LastWriteTime)

# 自检
$txt = [System.IO.File]::ReadAllText($target, [System.Text.Encoding]::UTF8)
$containers = ([regex]::Matches($txt, 'id="ch-')).Count
$renderer = if ($txt -match 'renderer:\s*RENDERER') { 'canvas 默认（可切 SVG）' } else { '未识别' }
Write-Host ("  自检：图表容器 {0} 个 | 渲染器 {1} | 支持 ?svg=1：{2} | ECharts 内嵌：{3}" -f `
  $containers, $renderer, $txt.Contains('svg=1'), $txt.Contains('echarts'))

# ---------- 图表总览页（仅供目检） ----------
$preview = Join-Path $dir 'preview.html'
$sb2 = New-Object System.Text.StringBuilder
foreach ($p in @('preview_head.html', 'echarts_block.html', 'p6_charts.html')) {
  $f = Join-Path $dir $p
  if (Test-Path $f) {
    [void]$sb2.Append([System.IO.File]::ReadAllText($f, [System.Text.Encoding]::UTF8))
    [void]$sb2.Append("`n")
  }
}
[System.IO.File]::WriteAllText($preview, $sb2.ToString(), $enc)
Write-Host ("图表总览：{0}（浏览器打开可一次性目检全部图表）" -f $preview)
