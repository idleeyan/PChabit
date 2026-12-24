#requires -Version 7
<#
.SYNOPSIS
  发布 PChabit 便签 APK 到 NAS WebDAV，作为 App 内升级源。

.DESCRIPTION
  1. 读取桌面端 PChabit 的 WebDAV 配置（URL / 账号 / 密码），无需重复输入；
  2. 计算 APK 大小与 SHA256；
  3. 先上传带版本号的 APK，最后覆盖固定清单 pchabit-notes-update.json。
  手机端启动或在设置页手动检查时读取该清单，发现更高版本即提示下载并调起安装器。

  清单与便签文件 pchabit_notes.json 位于同一个 WebDAV 目录（桌面 WebDAVUrl 根）。

.EXAMPLE
  pwsh -File scripts/publish-update.ps1 -Notes "新增应用内自动升级（NAS 分发）"

.EXAMPLE
  pwsh -File scripts/publish-update.ps1 -Version 1.1.0 -ApkPath D:\x\app.apk -Notes "修复若干问题"
#>
param(
    # 不指定则取 src-tauri/tauri.conf.json 中的 version。
    [string]$Version,

    # 更新说明（会显示在手机更新弹窗里）。
    [string]$Notes = "",

    # 不指定则取 release 构建产物 universal/app-universal-release.apk。
    [string]$ApkPath,

    # 桌面端 PChabit 设置文件。
    [string]$SettingsPath = (Join-Path $env:LOCALAPPDATA 'PChabit\settings.json'),

    # 远端清单文件名（一般不用改，需与 App 内常量一致）。
    [string]$ManifestName = 'pchabit-notes-update.json'
)

$ErrorActionPreference = 'Stop'
$projectRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path

function Fail([string]$msg) {
    Write-Host "[X] $msg" -ForegroundColor Red
    exit 1
}

# 1) 版本号与 versionCode（与 Tauri/Android 规则保持一致：major*1e6 + minor*1e3 + patch）。
if (-not $Version) {
    $confPath = Join-Path $projectRoot 'src-tauri\tauri.conf.json'
    if (-not (Test-Path -LiteralPath $confPath)) { Fail "找不到 $confPath" }
    $Version = [string](Get-Content -LiteralPath $confPath -Raw | ConvertFrom-Json).version
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    Fail "版本号应为 x.y.z 纯数字点分格式，当前：$Version"
}
$vp = $Version.Split('.')
$versionCode = [int64]$vp[0] * 1000000 + [int64]$vp[1] * 1000 + [int64]$vp[2]

# 2) APK 与校验值。
if (-not $ApkPath) {
    $ApkPath = Join-Path $projectRoot `
        'src-tauri\gen\android\app\build\outputs\apk\universal\release\app-universal-release.apk'
}
if (-not (Test-Path -LiteralPath $ApkPath)) {
    Fail "找不到 APK：$ApkPath`n请先在加载安卓工具链后执行 release 构建：tauri android build --apk --target aarch64"
}
$ApkPath = (Resolve-Path -LiteralPath $ApkPath).Path
$apkName = "PChabitNotes-$Version.apk"

$size = (Get-Item -LiteralPath $ApkPath).Length
$sha256 = (Get-FileHash -LiteralPath $ApkPath -Algorithm SHA256).Hash.ToLower()
Write-Host ("APK    : {0} ({1:N2} MB)" -f $ApkPath, ($size / 1MB)) -ForegroundColor Cyan
Write-Host "SHA256 : $sha256" -ForegroundColor DarkGray

# 3) 读取桌面 WebDAV 配置。
if (-not (Test-Path -LiteralPath $SettingsPath)) { Fail "找不到桌面配置：$SettingsPath" }
$settings = Get-Content -LiteralPath $SettingsPath -Raw | ConvertFrom-Json
$base = [string]$settings.WebDAVUrl
$user = [string]$settings.WebDAVUsername
$pass = [string]$settings.WebDAVPassword
if (-not $base -or -not $user) { Fail "桌面配置缺少 WebDAVUrl / WebDAVUsername。" }
$base = $base.TrimEnd('/')
# 作为单个参数传给 curl，密码中的特殊字符不会被 shell 二次解析。
$auth = "$user`:$pass"

$manifest = [ordered]@{
    version     = $Version
    versionCode = $versionCode
    apk         = $apkName
    size        = $size
    sha256      = $sha256
    notes       = $Notes
    releasedAt  = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')
}
$json = $manifest | ConvertTo-Json -Depth 5
$tmpManifest = Join-Path $env:TEMP $ManifestName
[System.IO.File]::WriteAllText($tmpManifest, $json, (New-Object System.Text.UTF8Encoding($false)))

function WebDav-Put {
    param([string]$LocalFile, [string]$RemoteName, [string]$ContentType)

    $url = "$base/$RemoteName"
    Write-Host "上传   : $url" -ForegroundColor Cyan
    $curlArgs = @('-sS', '--fail', '--retry', '2', '-u', $auth, '-X', 'PUT')
    if ($ContentType) { $curlArgs += @('-H', "Content-Type: $ContentType") }
    $curlArgs += @('-T', $LocalFile, $url)

    & curl.exe @curlArgs
    if ($LASTEXITCODE -ne 0) { Fail "上传失败（curl exit $LASTEXITCODE）：$RemoteName" }
}

# 4) 先传 APK，全部成功后最后覆盖清单，避免清单提前指向未传完的包。
WebDav-Put -LocalFile $ApkPath -RemoteName $apkName `
    -ContentType 'application/vnd.android.package-archive'
WebDav-Put -LocalFile $tmpManifest -RemoteName $ManifestName `
    -ContentType 'application/json; charset=utf-8'

Remove-Item -LiteralPath $tmpManifest -Force -ErrorAction SilentlyContinue

Write-Host ""
Write-Host "[OK] 已发布 v$Version (versionCode=$versionCode)" -ForegroundColor Green
Write-Host "     APK  : $base/$apkName"
Write-Host "     清单 : $base/$ManifestName"
if ($Notes) { Write-Host "     说明 : $Notes" }
Write-Host ""
Write-Host "手机端打开 App 后会自动检查到该版本（需与 NAS 同一网络）。" -ForegroundColor DarkGray
