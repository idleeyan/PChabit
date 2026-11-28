//! 键鼠采集：Rust 侧低层钩子（WH_KEYBOARD_LL / WH_MOUSE_LL）。
//!
//! 为什么搬这块：WPF 版把钩子回调跑在 UI 的 STA 消息循环里，UI 一卡就说漏键；
//! 这里每个钩子一个独立线程 + 自己的消息循环，回调里只做内存累加，落库交给
//! 宿主线程每 5 秒刷一次增量。
//!
//! 稳定性（4.12.56 起）：
//! - 钩子回调里**不做**任何进程查询：前台进程由守护线程每 150 ms 采一次写缓存，
//!   回调只读缓存。低层钩子回调超时（`LowLevelHooksTimeout`，默认 300 ms）会被系统
//!   静默摘钩，之前每条鼠标移动都 `OpenProcess`，正好踩在这条线上。
//! - 钩子线程自愈：安装失败重试；`GetMessageW` 出错不再直接退出线程。
//! - 守护线程每 6 秒对一次账：系统确实有输入（`GetLastInputInfo`）但两条钩子都很久
//!    没回调，就判定被系统摘除并让钩子线程重装。
//! - 落库失败（例如同时在做 `VACUUM INTO` 备份）不再丢增量，留到下一轮重试。
//!
//! 口径：
//! - 长按自动重复只计 `RepeatKeyPresses`，不进按键总数/分布/速度（3.87.0 定下的口径）；
//! - 修饰键不计入按键数；
//! - 每个键归属「当前前台进程」的映像名；
//! - 类型速度按「连续输入段」算：间隔 > 1 秒即封一段；段的中间状态跨落库窗口保留，
//!   否则一段连续输入会被每 5 秒切成好几段，「打字爆发」被放大。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::store::{KbDelta, MsDelta, Store};
use crate::timefmt;
use crate::win::*;

const REPEAT_STALE_MS: u64 = 1500;
const BURST_GAP_MS: u64 = 1000;
/// 守护线程两次强制重装的最小间隔（防误判来回重装）
const REINSTALL_MIN_GAP_SECS: u64 = 60;
/// 系统有输入、但一条钩子这么久没回调 → 判定被系统摘除
const HOOK_STALE_MS: u64 = 180_000;
/// 落库失败的重试缓冲上限（超过丢最旧的，防止库长期写不进去时无限涨）
const PENDING_CAP: usize = 4096;

/// 宿主日志回调（与 `host::LogFn` 同型，独立声明避免反向依赖）
pub type LogFn = Arc<dyn Fn(String) + Send + Sync>;

/// 分桶坐标：(日期, 小时, 前台进程)。用 `Arc<str>` 是为了鼠标移动这种每秒上千次的
/// 路径上不再反复拼 String —— 日期/进程名只在变化时换一次。
type Key = (Arc<str>, u32, Arc<str>);

static START: OnceLock<Instant> = OnceLock::new();

fn elapsed_ms() -> u64 {
    // +1：0 在下面被当作「从未发生」的哨兵，启动后的第一毫秒不能和它撞上
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// 日期/小时/进程名缓存：同一秒内复用，跨秒才重新格式化。
#[derive(Default)]
struct KeyCache {
    date: Arc<str>,
    hour: u32,
    proc_name: Arc<str>,
    second: u16,
}

impl KeyCache {
    fn key(&mut self, t: &SystemTime, proc: &Arc<str>) -> Key {
        if self.date.is_empty() || self.second != t.wSecond {
            self.second = t.wSecond;
            self.date = Arc::from(timefmt::date(t).as_str());
            self.hour = timefmt::hour(t);
        }
        if self.proc_name.is_empty() || self.proc_name.as_ref() != proc.as_ref() {
            self.proc_name = Arc::clone(proc);
        }
        (
            Arc::clone(&self.date),
            self.hour,
            Arc::clone(&self.proc_name),
        )
    }
}

#[derive(Default, Clone, Copy)]
struct Mods {
    shift: bool,
    ctrl: bool,
    alt: bool,
    win: bool,
}

/// 一段「连续输入」的进行中状态。**跨落库窗口保留**（`drain` 不清它），
/// 否则每落一次库就把一段输入截断成多段。
///
/// 间隔/时长一律用单调时钟算：墙钟的「当天毫秒」在过零点会归零，
/// 拿它做减法会把跨零点的间隔算成 0，一段输入会一直挂着不封口。
#[derive(Default)]
struct BurstState {
    /// 起始时刻在当天内的毫秒偏移（写库用）
    start_off: u64,
    start_mono: u64,
    last_mono: u64,
    count: i64,
}

/// 一个「(日期, 小时, 进程)」桶里的键盘累计（落库后整桶被取走）。
#[derive(Default, Clone)]
struct KbBucket {
    total: i64,
    repeat: i64,
    backspace: i64,
    delete: i64,
    undo: i64,
    freq: BTreeMap<i32, i64>,
    cats: BTreeMap<String, i64>,
    combos: BTreeMap<String, i64>,
    /// 本落库窗口内已封口的连续输入段：(起始毫秒偏移, 时长 ms, 键数)
    bursts: Vec<(u64, u64, i64)>,
    peak_speed: f64,
    seg_sum: f64,
    segs: i64,
}

impl KbBucket {
    fn avg_speed(&self) -> f64 {
        if self.segs > 0 {
            self.seg_sum / self.segs as f64
        } else {
            0.0
        }
    }

    /// 收口一段连续输入：记进 bursts，并更新平均/峰值速度。
    fn close_burst(&mut self, start_ms: u64, dur_ms: u64, count: i64) {
        let kpm = count as f64 / (dur_ms as f64 / 60_000.0).max(0.001);
        self.bursts.push((start_ms, dur_ms, count));
        if kpm > self.peak_speed {
            self.peak_speed = kpm;
        }
        self.seg_sum += kpm;
        self.segs += 1;
    }
}

/// 一个「(日期, 小时, 进程)」桶里的鼠标累计。
#[derive(Default, Clone)]
struct MsBucket {
    left: i64,
    right: i64,
    middle: i64,
    scroll: i64,
    dist: f64,
    move_events: i64,
    last_pt: Option<(i32, i32)>,
}

#[derive(Default)]
struct KbState {
    buckets: HashMap<Key, KbBucket>,
    burst: HashMap<Key, BurstState>,
    cache: KeyCache,
    pressed: HashSet<i32>,
    last_down: HashMap<i32, u64>,
    mods: Mods,
}

#[derive(Default)]
struct MsState {
    buckets: HashMap<Key, MsBucket>,
    cache: KeyCache,
}

/// 前台进程缓存：守护线程写，钩子回调只读。
#[derive(Default)]
struct FgCache {
    pid: u32,
    name: Arc<str>,
}

pub struct InputShared {
    kb: Mutex<KbState>,
    ms: Mutex<MsState>,
    fg: Mutex<FgCache>,
    /// 最近一次钩子回调时刻（相对进程启动的毫秒，0 = 从未），守护线程据此判断钩子是否还活着
    last_kb_ms: AtomicU64,
    last_ms_ms: AtomicU64,
    /// 落库失败的行留在这里，下一轮 flush 一起重试
    pending_kb: Mutex<Vec<KbDelta>>,
    pending_ms: Mutex<Vec<MsDelta>>,
}

impl Default for InputShared {
    fn default() -> Self {
        Self::new()
    }
}

impl InputShared {
    pub fn new() -> Self {
        Self {
            kb: Mutex::new(KbState::default()),
            ms: Mutex::new(MsState::default()),
            fg: Mutex::new(FgCache::default()),
            last_kb_ms: AtomicU64::new(0),
            last_ms_ms: AtomicU64::new(0),
            pending_kb: Mutex::new(Vec::new()),
            pending_ms: Mutex::new(Vec::new()),
        }
    }

    /// 前台进程名（映像名，不含扩展名）。只读缓存，真正的解析在 `refresh_foreground`。
    fn foreground(&self) -> Arc<str> {
        Arc::clone(&self.fg.lock().unwrap().name)
    }

    /// 守护线程调用：每 150 ms 采一次前台窗口，变化时才查进程名。
    /// 取不到（锁屏/UAC 切换瞬间）就保留上一次，与旧行为一致。
    fn refresh_foreground(&self) {
        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid: u32 = 0;
        if !hwnd.is_null() {
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        }
        if pid == 0 {
            return;
        }
        if self.fg.lock().unwrap().pid == pid {
            return;
        }
        // 先查进程名再进锁：OpenProcess 可能几毫秒，不能挡在钩子读取路径上
        let name = process_stem(pid);
        let mut fg = self.fg.lock().unwrap();
        fg.pid = pid;
        if !name.is_empty() {
            fg.name = Arc::from(name.as_str());
        }
    }

    /// 钩子重装后清按住状态：旧钩子错过的抬起事件不会再来了，
    /// 留着会把下一次真实按下误判成「长按重复」而漏计。
    fn reset_keys(&self) {
        let mut kb = self.kb.lock().unwrap();
        kb.pressed.clear();
        kb.last_down.clear();
        kb.mods = Mods::default();
    }

    fn day_ms(t: &SystemTime) -> u64 {
        (t.wHour as u64) * 3_600_000
            + (t.wMinute as u64) * 60_000
            + (t.wSecond as u64) * 1000
            + (t.wMilliseconds as u64)
    }

    fn on_key(&self, vk: i32, is_down: bool, is_up: bool) {
        self.last_kb_ms.store(elapsed_ms().max(1), Ordering::Relaxed);
        let t = timefmt::now();
        let proc = self.foreground();
        let mut guard = self.kb.lock().unwrap();
        let st = &mut *guard;

        // 修饰键
        let modifier = matches!(
            vk,
            0x10 | 0xA0 | 0xA1 | 0x11 | 0xA2 | 0xA3 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C
        );
        match vk {
            0x10 | 0xA0 | 0xA1 => st.mods.shift = is_down,
            0x11 | 0xA2 | 0xA3 => st.mods.ctrl = is_down,
            0x12 | 0xA4 | 0xA5 => st.mods.alt = is_down,
            0x5B | 0x5C => st.mods.win = is_down,
            _ => {}
        }
        if is_up {
            st.pressed.remove(&vk);
            st.last_down.remove(&vk);
            return;
        }
        if !is_down || modifier || vk <= 0 {
            return;
        }

        let now_ms = Self::day_ms(&t);
        let now_mono = elapsed_ms();
        let is_repeat = if st.pressed.insert(vk) {
            false
        } else {
            match st.last_down.get(&vk) {
                Some(prev) if now_mono.saturating_sub(*prev) <= REPEAT_STALE_MS => true,
                _ => false,
            }
        };
        st.last_down.insert(vk, now_mono);

        // 按 (日期, 小时, 前台进程) 分桶累加：不再有「每小时一行、进程被后者覆盖」的问题，
        // 也不会在整点把未落库的增量清掉。
        let key = st.cache.key(&t, &proc);
        let mods = st.mods;

        if is_repeat {
            st.buckets.entry(key).or_default().repeat += 1;
            return;
        }

        {
            let b = st.buckets.entry(key.clone()).or_default();
            b.total += 1;
            *b.freq.entry(vk).or_insert(0) += 1;
            let cat = key_category(vk);
            *b.cats.entry(cat.to_string()).or_insert(0) += 1;
            // 组合键：只有 Ctrl / Alt / Win 参与才算快捷键（Shift+字母是正常大写输入）
            if mods.ctrl || mods.alt || mods.win {
                let mut parts: Vec<&str> = Vec::new();
                if mods.ctrl {
                    parts.push("Ctrl");
                }
                if mods.alt {
                    parts.push("Alt");
                }
                if mods.shift {
                    parts.push("Shift");
                }
                if mods.win {
                    parts.push("Win");
                }
                let name = format!("{}+{}", parts.join("+"), key_name(vk));
                *b.combos.entry(name).or_insert(0) += 1;
            }
            match vk {
                0x08 => b.backspace += 1,
                0x2E => b.delete += 1,
                0x5A if mods.ctrl => b.undo += 1,
                _ => {}
            }
        }

        // 连续输入段：状态按 (日期, 小时, 进程) 保留在 burst 里，drain 只取走已封口的
        let bs = st.burst.entry(key.clone()).or_default();
        if bs.last_mono == 0 {
            bs.start_off = now_ms;
            bs.start_mono = now_mono;
        } else if now_mono.saturating_sub(bs.last_mono) > BURST_GAP_MS {
            if bs.count > 0 {
                let dur = bs.last_mono.saturating_sub(bs.start_mono);
                let count = bs.count;
                st.buckets
                    .entry(key)
                    .or_default()
                    .close_burst(bs.start_off, dur, count);
            }
            bs.start_off = now_ms;
            bs.start_mono = now_mono;
            bs.count = 0;
        }
        bs.count += 1;
        bs.last_mono = now_mono;
    }

    fn on_mouse(&self, msg: usize, point: (i32, i32), wheel: bool) {
        self.last_ms_ms.store(elapsed_ms().max(1), Ordering::Relaxed);
        let t = timefmt::now();
        // 每次事件都取当前前台进程（旧版整小时只取一次，后续切到别的应用也记在前一个头上）
        let proc = self.foreground();
        let mut guard = self.ms.lock().unwrap();
        let st = &mut *guard;
        let key = st.cache.key(&t, &proc);
        let b = st.buckets.entry(key).or_default();

        match msg {
            WM_LBUTTONDOWN => b.left += 1,
            WM_RBUTTONDOWN => b.right += 1,
            WM_MBUTTONDOWN => b.middle += 1,
            WM_MOUSEWHEEL if wheel => b.scroll += 1,
            WM_MOUSEMOVE => {
                if let Some((px, py)) = b.last_pt {
                    let dx = (point.0 - px) as f64;
                    let dy = (point.1 - py) as f64;
                    let d = (dx * dx + dy * dy).sqrt();
                    if d >= 1.0 {
                        b.dist += d;
                        b.move_events += 1;
                    }
                }
                b.last_pt = Some(point);
            }
            _ => {}
        }
    }

    /// 取走所有桶（落库后清空，下一次从零开始累加）。
    fn drain(&self) -> (Vec<KbDelta>, Vec<MsDelta>) {
        let now_mono = elapsed_ms();
        let mut kb_rows: Vec<KbDelta> = Vec::new();
        {
            let mut guard = self.kb.lock().unwrap();
            let st = &mut *guard;

            // 先把已经静止的连续输入段封口：一段输入跨落库窗口时不会被截断
            let mut closings: Vec<(Key, (u64, u64, i64))> = Vec::new();
            for (k, bs) in st.burst.iter_mut() {
                if bs.count > 0 && now_mono.saturating_sub(bs.last_mono) > BURST_GAP_MS {
                    closings.push((
                        k.clone(),
                        (
                            bs.start_off,
                            bs.last_mono.saturating_sub(bs.start_mono),
                            bs.count,
                        ),
                    ));
                    bs.count = 0;
                    bs.start_mono = 0;
                }
            }
            for (k, (start, dur, count)) in closings {
                st.buckets
                    .entry(k)
                    .or_default()
                    .close_burst(start, dur, count);
            }
            // 一小时没动静的空段状态清掉，避免长跑后 map 无限长
            st.burst.retain(|_, bs| {
                bs.count > 0 || now_mono.saturating_sub(bs.last_mono) <= 3_600_000
            });

            for ((date, hour, proc), b) in st.buckets.drain() {
                if b.total == 0
                    && b.repeat == 0
                    && b.freq.is_empty()
                    && b.combos.is_empty()
                    && b.bursts.is_empty()
                {
                    continue;
                }
                let avg = b.avg_speed();
                kb_rows.push(KbDelta {
                    date: date.to_string(),
                    hour,
                    process: proc.to_string(),
                    total: b.total,
                    repeat: b.repeat,
                    backspace: b.backspace,
                    delete: b.delete,
                    undo: b.undo,
                    freq: b.freq,
                    cats: b.cats,
                    combos: b.combos,
                    avg_speed: avg,
                    peak_speed: b.peak_speed,
                    bursts: b.bursts,
                });
            }
        }

        let mut ms_rows: Vec<MsDelta> = Vec::new();
        {
            let mut ms = self.ms.lock().unwrap();
            for ((date, hour, proc), b) in ms.buckets.drain() {
                if b.left == 0 && b.right == 0 && b.middle == 0 && b.scroll == 0 && b.dist < 0.5 {
                    continue;
                }
                ms_rows.push(MsDelta {
                    date: date.to_string(),
                    hour,
                    process: proc.to_string(),
                    left: b.left,
                    right: b.right,
                    middle: b.middle,
                    scroll: b.scroll,
                    dist: b.dist,
                    move_events: b.move_events,
                });
            }
        }
        (kb_rows, ms_rows)
    }

    fn take_pending_kb(&self) -> Vec<KbDelta> {
        std::mem::take(&mut *self.pending_kb.lock().unwrap())
    }

    fn take_pending_ms(&self) -> Vec<MsDelta> {
        std::mem::take(&mut *self.pending_ms.lock().unwrap())
    }

    fn stash_kb(&self, rows: Vec<KbDelta>) {
        if rows.is_empty() {
            return;
        }
        let mut p = self.pending_kb.lock().unwrap();
        p.extend(rows);
        if p.len() > PENDING_CAP {
            let drop_n = p.len() - PENDING_CAP;
            p.drain(0..drop_n);
        }
    }

    fn stash_ms(&self, rows: Vec<MsDelta>) {
        if rows.is_empty() {
            return;
        }
        let mut p = self.pending_ms.lock().unwrap();
        p.extend(rows);
        if p.len() > PENDING_CAP {
            let drop_n = p.len() - PENDING_CAP;
            p.drain(0..drop_n);
        }
    }
}

/// 落库：把这一轮的增量写进 KeyboardSessions / MouseSessions。
/// 统一口径：进程名一律去扩展名（WPF 的鼠标会话写的是 `xxx.exe`，键盘会话是 `xxx`，
/// 混在一张图里会把同一个应用拆成两行）。
///
/// 写失败的行（典型是同时在做 `VACUUM INTO` 备份、库被排他锁住）留在 pending 里，
/// 下一轮连新增量一起重试，不再整段丢。
pub fn flush(shared: &InputShared, store: &Store) -> Result<(i64, i64), String> {
    let (kb_rows, ms_rows) = shared.drain();
    let mut keys = 0i64;
    let mut clicks = 0i64;
    let mut failed = 0usize;
    let mut last_err = String::new();

    // 设置页的「记录键盘 / 记录鼠标」在这里生效：关掉就不再落库（增量照常丢弃）
    if crate::settings::bool_of("TrackKeyboard", true) {
        let mut rows = shared.take_pending_kb();
        rows.extend(kb_rows);
        let mut retry = Vec::new();
        for mut d in rows {
            d.process = norm_proc(&d.process);
            match store.kb_add(&d) {
                Ok(()) => keys += d.total,
                Err(e) => {
                    last_err = e;
                    retry.push(d);
                }
            }
        }
        failed += retry.len();
        shared.stash_kb(retry);
    } else {
        let _ = shared.take_pending_kb();
    }
    if crate::settings::bool_of("TrackMouse", true) {
        let mut rows = shared.take_pending_ms();
        rows.extend(ms_rows);
        let mut retry = Vec::new();
        for mut d in rows {
            d.process = norm_proc(&d.process);
            match store.mouse_add(&d) {
                Ok(()) => clicks += d.left + d.right + d.middle,
                Err(e) => {
                    last_err = e;
                    retry.push(d);
                }
            }
        }
        failed += retry.len();
        shared.stash_ms(retry);
    } else {
        let _ = shared.take_pending_ms();
    }

    if failed > 0 {
        return Err(format!("{last_err}（{failed} 行留待下次重试）"));
    }
    Ok((keys, clicks))
}

/// 去扩展名（不区分大小写），与 `win::process_stem` 的口径对齐。
fn norm_proc(name: &str) -> String {
    let t = name.trim();
    // 不能直接 `t[t.len()-4..]` 判断后缀：进程名可能含中文（如「某管理器」），
    // 按字节切会落在多字节字符中间直接 panic，而 panic = "abort" 会把整个壳进程带崩。
    // 先按字节比较尾部，确认是 ".exe"（纯 ASCII）后再切，切点必定落在字符边界上。
    let bytes = t.as_bytes();
    if bytes.len() > 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe") {
        t[..t.len() - 4].to_string()
    } else {
        t.to_string()
    }
}

fn key_category(vk: i32) -> &'static str {    match vk {
        0x41..=0x5A => "字母",
        0x30..=0x39 => "数字",
        0x70..=0x87 => "功能键",
        0x20 => "空格",
        0x0D => "回车",
        0x08 => "退格",
        0x2E => "删除",
        0x09 => "Tab",
        0x1B => "Esc",
        0x25..=0x28 => "方向键",
        _ => "其他",
    }
}

static SHARED: OnceLock<Arc<InputShared>> = OnceLock::new();

/// VK 码 → 给人看的键名（组合键显示、页面排行都用这套口径）。
pub fn key_name(vk: i32) -> String {
    match vk {
        0x41..=0x5A => ((b'A' + (vk as u8 - 0x41)) as char).to_string(),
        0x30..=0x39 => ((b'0' + (vk as u8 - 0x30)) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("小键盘{}", vk - 0x60),
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x2E => "Delete".into(),
        0x25 => "←".into(),
        0x26 => "↑".into(),
        0x27 => "→".into(),
        0x28 => "↓".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x2D => "-".into(),
        0x2B => "+".into(),
        0xBD => "-".into(),
        0xBB => "+".into(),
        0xBC => ",".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xBA => ";".into(),
        0xDE => "'".into(),
        0xDB => "[".into(),
        0xDD => "]".into(),
        0xDC => "\\".into(),
        0xC0 => "`".into(),
        0xFC => "输入法(未定义)".into(),
        other => format!("VK_{other:02X}"),
    }
}

unsafe extern "system" fn kb_hook(code: i32, w: usize, l: isize) -> isize {
    if code >= 0 {
        if let Some(shared) = SHARED.get() {
            let info = &*(l as *const KbdLlHookStruct);
            let down = w == WM_KEYDOWN || w == WM_SYSKEYDOWN;
            let up = w == WM_KEYUP || w == WM_SYSKEYUP;
            // 钩子回调里绝不能 panic（会静默卸载钩子，键数统计全停）
            let guard = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                shared.on_key(info.vkCode as i32, down, up);
            }));
            let _ = guard;
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w, l) }
}

unsafe extern "system" fn mouse_hook(code: i32, w: usize, l: isize) -> isize {
    if code >= 0 {
        if let Some(shared) = SHARED.get() {
            // 鼠标钩子收所有鼠标消息（移动占绝大多数）：先按类型筛掉不统计的，
            // 不进锁、不取时间，避免在钩子回调里做无用功。
            if w == WM_MOUSEMOVE
                || w == WM_LBUTTONDOWN
                || w == WM_RBUTTONDOWN
                || w == WM_MBUTTONDOWN
                || w == WM_MOUSEWHEEL
            {
                let info = &*(l as *const MsLlHookStruct);
                let wheel = info.mouseData != 0;
                let guard = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    shared.on_mouse(w, (info.pt.x, info.pt.y), wheel);
                }));
                let _ = guard;
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w, l) }
}

/// 一条钩子线程的状态：线程 id（守护线程据此投递重装消息）、安装次数。
struct HookCtl {
    kind: &'static str,
    id: std::os::raw::c_int,
    proc: HookProc,
    tid: AtomicU32,
    installs: AtomicU32,
}

/// 钩子线程：装钩子 → 跑消息循环 → 收到重装消息或退出消息就卸钩，再决定是否重装。
fn spawn_hook(shared: Arc<InputShared>, ctl: Arc<HookCtl>, log: LogFn) {
    std::thread::spawn(move || unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let mut failures: u32 = 0;
        loop {
            let hook = SetWindowsHookExW(ctl.id, ctl.proc, module, 0);
            if hook.is_null() {
                failures += 1;
                // 长期装不上时别刷屏：首次 + 之后每分钟一条
                if failures == 1 || failures % 12 == 0 {
                    log(format!(
                        "{}钩子安装失败（错误码 {}，第 {} 次），5 秒后重试",
                        ctl.kind,
                        GetLastError(),
                        failures
                    ));
                }
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            failures = 0;
            ctl.installs.fetch_add(1, Ordering::Relaxed);
            ctl.tid.store(GetCurrentThreadId(), Ordering::Relaxed);
            shared.reset_keys();

            let mut msg = Msg::default();
            let mut quit = false;
            loop {
                let r = GetMessageW(&mut msg, 0, 0, 0);
                if r == 0 {
                    quit = true;
                    break;
                }
                if r < 0 {
                    // 取消息出错（不是 WM_QUIT）：别退线程，稍等再取，否则整轮不再记录
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                if msg.message == WM_APP_REINSTALL {
                    break;
                }
            }
            UnhookWindowsHookEx(hook);
            ctl.tid.store(0, Ordering::Relaxed);
            if quit {
                break;
            }
            if ctl.installs.load(Ordering::Relaxed) > 1 {
                log(format!(
                    "{}钩子自愈：已重新安装（第 {} 次）",
                    ctl.kind,
                    ctl.installs.load(Ordering::Relaxed)
                ));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    });
}

/// 系统范围「最后一次输入」距今多久（毫秒）。取不到返回 None。
fn system_idle_ms() -> Option<u64> {
    let mut info = LastInputInfo {
        cbSize: std::mem::size_of::<LastInputInfo>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return None;
    }
    let now = unsafe { GetTickCount() };
    Some(now.wrapping_sub(info.dwTime) as u64)
}

fn request_reinstall(ctl: &HookCtl) {
    let tid = ctl.tid.load(Ordering::Relaxed);
    if tid != 0 {
        unsafe {
            PostThreadMessageW(tid, WM_APP_REINSTALL, 0, 0);
        }
    }
}

fn age(now: u64, at: u64) -> u64 {
    if at == 0 {
        u64::MAX
    } else {
        now.saturating_sub(at)
    }
}

/// 守护线程：刷前台进程缓存 + 对账钩子是否还活着。
fn housekeeping(shared: Arc<InputShared>, kb: Arc<HookCtl>, ms: Arc<HookCtl>, log: LogFn) {
    let mut tick: u64 = 0;
    let mut last_reinstall = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(150));
        shared.refresh_foreground();
        tick += 1;
        if tick % 40 != 0 {
            continue;
        }
        if last_reinstall.elapsed().as_secs() < REINSTALL_MIN_GAP_SECS {
            continue;
        }
        // 系统最近 10 秒没有任何输入时，钩子没回调是正常的，不判死
        if system_idle_ms().map_or(true, |idle| idle > 10_000) {
            continue;
        }
        let now = elapsed_ms();
        if now < HOOK_STALE_MS {
            continue;
        }
        let kb_age = age(now, shared.last_kb_ms.load(Ordering::Relaxed));
        let ms_age = age(now, shared.last_ms_ms.load(Ordering::Relaxed));
        if kb_age < HOOK_STALE_MS || ms_age < HOOK_STALE_MS {
            continue;
        }
        // 系统有输入、两条钩子却都很久没回调：大概率被系统按 LowLevelHooksTimeout 摘掉了
        log(format!(
            "键鼠钩子疑似被系统摘除（键盘 {:.0}s / 鼠标 {:.0}s 无回调），触发重装",
            kb_age as f64 / 1000.0,
            ms_age as f64 / 1000.0
        ));
        request_reinstall(&kb);
        request_reinstall(&ms);
        last_reinstall = Instant::now();
    }
}

/// 装钩子：两条独立线程各自跑消息循环，另起一条守护线程刷新前台缓存并看护钩子。
/// 返回 false 表示安装失败（权限或其它钩子冲突）。
pub fn start(shared: Arc<InputShared>, log: LogFn) -> bool {
    let _ = SHARED.set(Arc::clone(&shared));

    let kb = Arc::new(HookCtl {
        kind: "键盘",
        id: WH_KEYBOARD_LL,
        proc: kb_hook,
        tid: AtomicU32::new(0),
        installs: AtomicU32::new(0),
    });
    let ms = Arc::new(HookCtl {
        kind: "鼠标",
        id: WH_MOUSE_LL,
        proc: mouse_hook,
        tid: AtomicU32::new(0),
        installs: AtomicU32::new(0),
    });

    spawn_hook(Arc::clone(&shared), Arc::clone(&kb), Arc::clone(&log));
    spawn_hook(Arc::clone(&shared), Arc::clone(&ms), Arc::clone(&log));
    {
        let (s, k, m) = (Arc::clone(&shared), Arc::clone(&kb), Arc::clone(&ms));
        std::thread::spawn(move || housekeeping(s, k, m, log));
    }

    std::thread::sleep(Duration::from_millis(200));
    kb.installs.load(Ordering::Relaxed) > 0 && ms.installs.load(Ordering::Relaxed) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 回归：进程名含中文时去 `.exe` 不能按字节切在字符中间 panic。
    /// 旧实现直接 `t[t.len()-4..]`，切点落在汉字中间会 panic，`panic="abort"` 把整壳带崩（0xc0000409）。
    #[test]
    fn norm_proc_handles_non_ascii() {
        assert_eq!(norm_proc("chrome.exe"), "chrome");
        assert_eq!(norm_proc("CHROME.EXE"), "CHROME");
        assert_eq!(norm_proc(".exe"), ".exe", "长度不足时保持原样");
        assert_eq!(norm_proc("某管理器"), "某管理器");
        // 总长 11 字节，len-4 = 7 正落在「器」（6..9）中间——旧实现必 panic
        assert_eq!(norm_proc("管理器ab"), "管理器ab");
    }

    /// 计数口径回归：普通键按下计 1；修饰键不计；按住不放只进 repeat；左右中键各计 1。
    #[test]
    fn key_and_click_counting() {
        let s = InputShared::new();
        // 10 个字母，每个都成对按下/抬起
        for _ in 0..10 {
            s.on_key(0x41, true, false);
            s.on_key(0x41, false, true);
        }
        // Ctrl 按下不计入总数，但随后 C 要算进组合键
        s.on_key(0x11, true, false);
        s.on_key(0x43, true, false);
        s.on_key(0x43, false, true);
        s.on_key(0x11, false, true);
        // 按住不放（没有抬起）→ 只进 repeat
        s.on_key(0x42, true, false);
        s.on_key(0x42, true, false);

        let (kb_rows, _) = s.drain();
        let total: i64 = kb_rows.iter().map(|d| d.total).sum();
        let repeat: i64 = kb_rows.iter().map(|d| d.repeat).sum();
        let combos: i64 = kb_rows.iter().map(|d| d.combos.values().sum::<i64>()).sum();
        assert_eq!(total, 12, "10 个字母 + C 一次 + B 首次按下");
        assert_eq!(repeat, 1, "B 的第二次按下算长按重复");
        assert_eq!(combos, 1, "Ctrl+C 应进组合键");

        // 左键 3 次、右键 1 次、中键 1 次
        for _ in 0..3 {
            s.on_mouse(WM_LBUTTONDOWN, (0, 0), false);
        }
        s.on_mouse(WM_RBUTTONDOWN, (0, 0), false);
        s.on_mouse(WM_MBUTTONDOWN, (0, 0), false);
        let (_, ms_rows) = s.drain();
        let l: i64 = ms_rows.iter().map(|d| d.left).sum();
        let r: i64 = ms_rows.iter().map(|d| d.right).sum();
        let m: i64 = ms_rows.iter().map(|d| d.middle).sum();
        assert_eq!(l, 3);
        assert_eq!(r, 1);
        assert_eq!(m, 1);
    }

    /// 连续输入段跨落库窗口不能被切碎：落一次库后接着敲，仍只封一段。
    #[test]
    fn burst_survives_flush_window() {
        let s = InputShared::new();
        for _ in 0..5 {
            s.on_key(0x41, true, false);
            s.on_key(0x41, false, true);
        }
        let (rows, _) = s.drain();
        assert_eq!(
            rows.iter().map(|d| d.bursts.len()).sum::<usize>(),
            0,
            "还没静止的连续输入段不该在落库时被切断写出去"
        );

        std::thread::sleep(Duration::from_millis(1100));
        for _ in 0..5 {
            s.on_key(0x42, true, false);
            s.on_key(0x42, false, true);
        }
        let (rows, _) = s.drain();
        let segs: Vec<(u64, u64, i64)> = rows.iter().flat_map(|d| d.bursts.clone()).collect();
        assert_eq!(segs.len(), 1, "间隔 >1 s 只应封一段");
        assert_eq!(segs[0].2, 5, "前 5 个键应完整体现在这一段里");
        assert_eq!(rows.iter().map(|d| d.total).sum::<i64>(), 5);
    }
}
