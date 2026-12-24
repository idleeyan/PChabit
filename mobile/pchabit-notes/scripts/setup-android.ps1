# PChabit 便签安卓构建链一键安装（免管理员，全部落 E:\android-toolchain）。
# 用法： pwsh -File setup-android.ps1
$ProgressPreference = 'SilentlyContinue'
$root = 'E:\android-toolchain'
$dl   = Join-Path $root 'downloads'
$sdk  = Join-Path $root 'sdk'
$jdk  = Join-Path $root 'jdk17'
$ndkVer = '27.1.12297006'
New-Item -ItemType Directory -Force -Path $root,$dl,$sdk | Out-Null

function Log($m){ "[$(Get-Date -Format 'HH:mm:ss')] $m" }

# ---------- JDK 17（Adoptium 永久链接，zip 免安装） ----------
if(-not (Test-Path "$jdk\bin\java.exe")){
  $zip = Join-Path $dl 'jdk17.zip'
  if(-not (Test-Path $zip) -or (Get-Item $zip).Length -lt 100MB){
    Log '下载 JDK17（华为云 OpenJDK 17.0.2）...'
    curl.exe -L --fail --retry 3 --retry-delay 2 -sS -o $zip 'https://mirrors.huaweicloud.com/openjdk/17.0.2/openjdk-17.0.2_windows-x64_bin.zip'
    if($LASTEXITCODE -ne 0){ throw 'JDK 下载失败' }
  }
  Log '解压 JDK ...'
  $tmp = Join-Path $dl 'jdk-extract'
  if(Test-Path $tmp){ Remove-Item $tmp -Recurse -Force }
  Expand-Archive $zip -DestinationPath $tmp -Force
  $top = Get-ChildItem $tmp -Directory | Select-Object -First 1
  if(Test-Path $jdk){ Remove-Item $jdk -Recurse -Force }
  Move-Item $top.FullName $jdk
}
Log ("JDK: " + ((& "$jdk\bin\java.exe" -version 2>&1 | Select-Object -First 1)))

# ---------- Android cmdline-tools ----------
$sm = "$sdk\cmdline-tools\latest\bin\sdkmanager.bat"
if(-not (Test-Path $sm)){
  $zip = Join-Path $dl 'cmdline-tools.zip'
  if(-not (Test-Path $zip) -or (Get-Item $zip).Length -lt 50MB){
    Log '下载 cmdline-tools ...'
    curl.exe -L --fail --retry 3 --retry-delay 2 -sS -o $zip 'https://dl.google.com/android/repository/commandlinetools-win-11076708_latest.zip'
    if($LASTEXITCODE -ne 0){ throw 'cmdline-tools 下载失败' }
  }
  $tmp = Join-Path $dl 'cmd-extract'
  if(Test-Path $tmp){ Remove-Item $tmp -Recurse -Force }
  Expand-Archive $zip -DestinationPath $tmp -Force
  New-Item -ItemType Directory -Force -Path "$sdk\cmdline-tools" | Out-Null
  $latest = "$sdk\cmdline-tools\latest"
  if(Test-Path $latest){ Remove-Item $latest -Recurse -Force }
  Move-Item "$tmp\cmdline-tools" $latest
}

$env:JAVA_HOME = $jdk
$env:ANDROID_HOME = $sdk
$env:ANDROID_SDK_ROOT = $sdk
$env:PATH = "$jdk\bin;$sdk\platform-tools;$env:PATH"

# ---------- 许可 + SDK 包 ----------
$yes = 1..80 | ForEach-Object { 'y' }
Log '接受 SDK licenses ...'
$yes | & $sm --sdk_root="$sdk" --licenses

Log "安装 platform-tools / android-35 / build-tools / NDK $ndkVer ..."
$yes | & $sm --sdk_root="$sdk" `
  'platform-tools' `
  'platforms;android-35' `
  'build-tools;35.0.0' `
  "ndk;$ndkVer"

# ---------- 环境脚本 ----------
$envPs1 = Join-Path $root 'env.ps1'
@"
`$env:JAVA_HOME = '$jdk'
`$env:ANDROID_HOME = '$sdk'
`$env:ANDROID_SDK_ROOT = '$sdk'
`$env:NDK_HOME = '$sdk\ndk\$ndkVer'
`$env:PATH = "$jdk\bin;$sdk\platform-tools;`$env:PATH"
"@ | Set-Content -Encoding UTF8 $envPs1

Log '已安装包：'
& $sm --sdk_root="$sdk" --list_installed 2>$null | Select-String 'Path|ndk|build-tools|platforms'
if(Test-Path "$sdk\ndk\$ndkVer"){ Log "ALL_DONE（环境脚本 $envPs1）" } else { Log 'NDK 未就位，请检查上面的 sdkmanager 输出' }
