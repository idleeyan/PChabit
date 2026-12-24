# PChabit 便签（安卓端）

PChabit 桌面便签的安卓手机端，独立 Tauri 2 工程，通过现有 WebDAV 与桌面端双向同步。
包名 `com.idleeyan.pchabit.notes`，应用名「PChabit便签」，当前版本 **1.1.3**。

## 功能

- 新建 / 编辑便签，五色卡片（黄、绿、粉、蓝、紫，非法颜色回落黄色）。
- 两种列表布局可切换并自动记住：默认瀑布流（卡片高度随内容），另提供等宽等高的固定格子视图（长文截断，点开看全文）；顶栏布局按钮切换，偏好存浏览器本地 `localStorage`。
- 置顶、删除（软删除 + 墓碑，同步后其他端不会让已删便签「复活」）。
- 手动同步；配置好 WebDAV 后启动自动同步一次。
- 归档字段与桌面端协议互通（手机端暂不提供归档管理入口，仅保证不丢字段）。
- 应用内升级：启动 / 手动检查 NAS 上的新版本，带下载进度与 SHA256 校验，完成后调起系统安装器覆盖安装。
- 数据保存在应用私有目录：`settings.json`（连接配置）、`notes-cache.json`（含墓碑的全集缓存）。

## 同步协议

- 远端文件固定为 WebDAV 目录下的 `pchabit_notes.json`。
- 协议版本 `2`：`{version,count,items,tombstones}`，字段为 camelCase。
- 冲突策略为 LWW（最后写入获胜）：比较版本时间，删除项以 `deletedAt` 为准，否则用 `updatedAt`，严格更新才覆盖；远端数组里缺失的 id 不视为删除。
- 合并/序列化逻辑由共享 crate `rust/pchabit-notes-core` 提供，桌面（PChabit 4.12.89+）与安卓共用同一份实现和单元测试。
- 仅支持 **HTTP Basic Auth**（与桌面 `webdav.rs` 一致），因此手机必须与 WebDAV 服务在同一可信局域网（默认 `http://192.168.31.89:5005/PChabit`）。App 已允许明文流量，请勿在不可信网络使用，密码仅保存在本机应用私有存储。

## 目录

```
pchabit-notes/
├─ dist/index.html              # 单文件前端（无构建步骤，Tauri 直接内嵌）
├─ scripts/
│  ├─ setup-android.ps1         # 一键安装 JDK17 / Android SDK35 / NDK27 到 E:\android-toolchain
│  └─ publish-update.ps1        # 发布 APK + 更新清单到 NAS WebDAV
└─ src-tauri/
   ├─ Cargo.toml                # 依赖 pchabit-notes-core / jni + ndk-context（APK 安装）/ sha2
   ├─ tauri.conf.json
   ├─ src/                      # lib.rs(命令) dav.rs(WebDAV) store.rs(存储) update.rs(升级)
   └─ gen/android/              # tauri android init 生成的 Gradle 工程（含签名/明文/安装权限定制）
```

## 构建

工具链只装一次（默认根目录 `E:\android-toolchain`，结束生成 `env.ps1`）：

```powershell
pwsh -File scripts/setup-android.ps1
```

每个新终端先加载环境变量，再构建：

```powershell
. E:\android-toolchain\env.ps1
# Debug（自动用 debug 密钥签名，可直接安装）
tauri android build --apk --debug --target aarch64
# Release（读取 gen/android/keystore/keystore.properties 自签名）
tauri android build --apk --target aarch64
```

产物：

- Debug：`src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk`
- Release：`src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk`

只构建 arm64（`--target aarch64`）即可覆盖绝大多数真机；需要模拟器或老设备再补
`armv7-linux-androideabi`、`i686-linux-android`、`x86_64-linux-android`。

## 签名

Release 签名材料位于 `src-tauri/gen/android/keystore/`（已被 `.gitignore` 忽略，不入库）：

- `pchabit-notes.jks`：RSA 2048、有效期 10000 天、alias `pchabit`。
- `keystore.properties`：`storeFile/storePassword/keyAlias/keyPassword`，Gradle 读取。

**keystore 与密码需自行备份且只能保留一份**；丢失后将无法对同一包名发布可覆盖安装的升级包，只能卸载重装。
若需重建：用 `keytool -genkeypair` 重新生成并覆盖上述两个文件。

## 安装与使用

1. 把 APK 传到安卓手机（微信/USB/网盘均可），允许「安装未知来源应用」后安装。
2. 确保手机连到与 NAS 相同的 WiFi，打开 App → 设置。
3. 服务器地址、用户名已预填；输入 WebDAV 密码后保存，点「立即同步」。
4. 桌面端需为 **4.12.89 或更新版本**：旧版便签同步会跳过已存在便签的远端修改、不识别删除墓碑与归档。

## 应用内升级（NAS 分发）

App 启动约 2 秒后静默检查一次，也可在「设置 → 应用更新」手动检查。更新源与便签共用同一个
WebDAV 目录（桌面 `WebDAVUrl` 根），无需额外服务或端口。

- 清单固定名 `pchabit-notes-update.json`，字段为 camelCase：
  `version`、`versionCode`、`apk`、`size`、`sha256`、`notes`、`releasedAt`。
- `apk` 为同目录下带版本号的安装包文件名（如 `PChabitNotes-1.1.0.apk`）。
- 版本按数字点分段比较，仅当远端 `version` 更高才弹窗；下载落在应用缓存目录，
  校验 `size` 与 `sha256`（不符立即删除），再通过系统包安装器覆盖安装。
- 首次安装升级包时，Android 会要求允许本应用「安装未知应用」，按提示授权即可；
  普通应用无法静默安装，最后一步必须由本人在系统弹窗确认。

release 构建成功后一键发布（脚本自动读取桌面 `settings.json` 的 WebDAV 账号密码）：

```powershell
pwsh -File scripts/publish-update.ps1 -Notes "新增应用内自动升级（NAS 分发）"
```

脚本先上传 APK、全部成功后最后覆盖清单，避免清单提前指向未传完的包；
可用 `-Version`、`-ApkPath`、`-Notes` 覆盖默认值。发布后手机端下次检查即可收到。

> 升级包必须与已安装版本使用同一把 release keystore 签名，否则 Android 拒绝覆盖安装（见「签名」）。

## 已知坑

- **Kotlin 增量缓存跨盘符崩溃**：工程在 E: 盘、Tauri/Kotlin 源码在 C: 盘 cargo registry 时，
  Kotlin daemon 会在 `RelocatableFileToPathConverter` 抛 `different roots`。
  已在 `gen/android/gradle.properties` 设置 `kotlin.incremental=false`；若重新 `tauri android init`
  覆盖了该文件，需重新加回。
- **明文 HTTP**：`gen/android/app/build.gradle.kts` 的 `defaultConfig` 已把
  `usesCleartextTraffic` 占位符置为 `true`（仅 debug 时会导致 release 无法访问局域网 HTTP）。
- **不要随意重新 `tauri android init`**：会重置 `gen/android` 下的明文、签名 Gradle 定制与 `app/proguard-rules.pro` 的 FileProvider keep 规则；如必须重建，按本 README 与该 proguard 文件注释重新应用。
- **JNI 反射调用的库方法必须 keep**：Rust 侧通过 JNI 按名调用 `androidx.core.content.FileProvider.getUriForFile`，R8 会将其混淆改名导致 release 运行时 `NoSuchMethodError`；`proguard-rules.pro` 中的 `-keep class androidx.core.content.FileProvider { *; }` 不可删除。验证可查 `app/build/outputs/mapping/universalRelease/mapping.txt`，应保留 `getUriForFile -> getUriForFile`。
- 首次 Gradle 构建会下载 Gradle 发行包、AGP 与 AndroidX 依赖；SDK 组件缺失时构建会自动补装对应 platform/build-tools。

## 更新记录

- **1.1.7**：代码巡检加固，用于验证 1.1.6 修复后的 OTA 全流程。更新下载改为先写 `.part` 临时文件，大小 / SHA256 / APK 文件头（`PK`）全部校验通过后再原子改名为正式包，避免半成品或错误页被当作安装包；更新清单的 `apk` 字段强制为单文件名（拒绝路径分隔与 `..`）；新建和编辑统一拒绝空白内容落库（清空请走删除）；同步增加前端重入锁，避免启动自动同步与手动同步并发合并 / 写盘。
- **1.1.6**：修复 release 包应用内安装报 `NoSuchMethodError: ... FileProvider.getUriForFile(...)`。根因是 R8 把仅被 Rust JNI 按名调用的 `getUriForFile` 混淆改名（mapping 中变为 `a`）；在 `gen/android/app/proguard-rules.pro` 增加 `-keep class androidx.core.content.FileProvider { *; }` 保留原始方法名。**1.1.4/1.1.5 的安装链路仍受此影响，需手动侧载一次 1.1.6，之后 OTA 才恢复。**
- **1.1.5**：交互改为小米笔记式预览——点击卡片先进入只读预览页（沿用便签纸配色、显示完整正文与更新时间，不自动聚焦弹键盘，避免误改），点「编辑」按钮或正文才进入全屏编辑器；从编辑器取消会返回预览。预览页保留置顶与二次确认删除；右下角 `+` 新建仍直接进入编辑。
- **1.1.4**：修复应用内更新在 `FileProvider.getUriForFile` 阶段抛 Java 异常（“FileProvider 授权失败：Java exception was thrown”）。安装前先把 APK 复制到框架内部 `Context.getCacheDir()` 下的固定文件，与 `file_paths.xml` 的 `cache-path` 根严格同源，规避 Tauri 缓存目录（可能为外部存储 / 带 identifier 子目录）及 `/data`、`/storage` 符号链接规范化导致的根路径不匹配；`file_paths.xml` 补全 `files-path`、`external-cache-path`、`external-files-path`、`external-path`；JNI 错误改为回传真实 Java 异常类名与 message 及目标路径，不再只显示笼统的 Java exception。
- **1.1.3**：编辑页改为全屏极简布局——移除颜色选择行、底部双按钮行与提示文字，置顶 / 删除收进顶部图标，保存为顶栏主按钮，输入区占满剩余空间并适配键盘；编辑时沿用便签原色（新建默认黄色），不丢颜色字段。
- **1.1.2**：修复下载完成后调不起系统安装器的问题。弃用在 Android 上参数协议不匹配、且无法授权私有目录 APK 的 opener 插件，改为通过 `ndk-context` + JNI 使用应用自带 FileProvider 生成 `content://` URI 并调起包安装器；安装失败时提示授权「安装未知应用」后重试。
- **1.1.1**：新增固定尺寸格子显示方案，与原瀑布流并存，顶栏一键切换并记住选择；格子内长内容截断，点开查看全文。
- **1.1.0**：新增应用内升级。从同一 WebDAV 读取 `pchabit-notes-update.json`，更新弹窗展示版本说明 / 包大小 / 下载进度，下载后做大小与 SHA256 校验并调起系统安装器；新增 `scripts/publish-update.ps1` 一键发布 APK 与清单。
- **1.0.1**：编辑页由底部小框改为近全屏弹性输入区（输入框填满剩余空间、字号与触控按钮加大、操作区固定），并适配软键盘弹起自动抬升，避免输入内容和保存按钮被遮挡。
- **1.0.0**：首版，五色 / 置顶 / 删除 / WebDAV 双向同步（LWW + 墓碑 + 归档字段）。
