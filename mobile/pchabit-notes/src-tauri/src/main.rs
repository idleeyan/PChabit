// 桌面调试入口；安卓/iOS 走 lib.rs 的 `run()`（移动端由 Tauri 运行时加载）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    pchabit_notes_mobile_lib::run()
}
