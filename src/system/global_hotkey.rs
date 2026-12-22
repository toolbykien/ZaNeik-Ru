//! Bộ lắng nghe phím tắt chụp màn hình toàn hệ thống (chạy ngầm 0% CPU).
//!
//! - **Windows:** dùng Win32 `RegisterHotKey` trên luồng nền riêng với vòng lặp
//!   `GetMessageW` chuẩn; hỗ trợ tải lại tức thì khi người dùng đổi phím tắt
//!   trong Cài đặt và tạm gỡ trong lúc đang ghi phím tắt mới (`set_suspended`).
//! - **Linux (X11/XWayland):** dùng `x11rb` `grab_key` trên root window ở luồng
//!   nền riêng (bỏ qua yên lặng khi không có `DISPLAY`/Wayland thuần).
//! - **macOS:** giữ lối gọi sạch (kích hoạt chụp ngầm qua khay hệ thống hoặc
//!   phím tắt trong ứng dụng).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::system::EventTx;
use crate::system::window_state::HotkeyPrefs;

static SUSPENDED: AtomicBool = AtomicBool::new(false);
/// Trạng thái đăng ký thực tế của 2 phím tắt chụp màn hình toàn cục (`0=chưa rõ, 1=sẵn sàng, 2=bị chiếm`).
static HOTKEY_WITH_STATE: AtomicU8 = AtomicU8::new(0);
static HOTKEY_HIDE_STATE: AtomicU8 = AtomicU8::new(0);

/// Trạng thái khả dụng của một tổ hợp phím tắt (kiểu ShareX):
/// - `Available` (xanh lá): sẵn sàng / đã đăng ký thành công bởi ZaNeik.
/// - `Occupied` (đỏ): đang bị ứng dụng khác chiếm trên hệ thống (vd Zalo PC giữ `Ctrl+Alt+S`).
/// - `LocalOnly` (vàng): chỉ dùng trong ứng dụng hoặc nền tảng không hỗ trợ thăm dò toàn cục (Wayland/macOS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyStatus {
    Available,
    Occupied,
    LocalOnly,
}

/// Thăm dò nhẹ 1 lần (không chạy daemon nền) trạng thái khả dụng của toàn bộ 9 phím tắt.
pub fn probe_all_hotkeys(prefs: &HotkeyPrefs) -> HashMap<String, HotkeyStatus> {
    let mut out = HashMap::with_capacity(9);
    let fields = [
        ("find_in_chat", prefs.find_in_chat.as_str(), false, false),
        ("find_global", prefs.find_global.as_str(), false, false),
        ("quick_switch", prefs.quick_switch.as_str(), false, false),
        ("toggle_sidebar", prefs.toggle_sidebar.as_str(), false, false),
        ("open_settings", prefs.open_settings.as_str(), false, false),
        ("lock_app", prefs.lock_app.as_str(), false, false),
        (
            "screenshot_with_zaneik",
            prefs.screenshot_with_zaneik.as_str(),
            true,
            false,
        ),
        (
            "screenshot_hide_zaneik",
            prefs.screenshot_hide_zaneik.as_str(),
            true,
            true,
        ),
        ("quit_app", prefs.quit_app.as_str(), false, false),
    ];
    for (key, combo, is_global_shot, is_hide_slot) in fields {
        let status = probe_single_hotkey(combo, is_global_shot, is_hide_slot);
        out.insert(key.to_string(), status);
    }
    out
}

pub fn probe_single_hotkey(
    combo: &str,
    is_global_screenshot: bool,
    is_hide_slot: bool,
) -> HotkeyStatus {
    if is_global_screenshot {
        let live = if is_hide_slot {
            HOTKEY_HIDE_STATE.load(Ordering::Relaxed)
        } else {
            HOTKEY_WITH_STATE.load(Ordering::Relaxed)
        };
        if live == 1 {
            return HotkeyStatus::Available;
        }
        if live == 2 {
            return HotkeyStatus::Occupied;
        }
    }
    #[cfg(target_os = "windows")]
    {
        return win_impl::probe_combo_once(combo, is_global_screenshot);
    }
    #[cfg(target_os = "linux")]
    {
        return linux_impl::probe_combo_once(combo);
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = combo;
        HotkeyStatus::LocalOnly
    }
}

/// Tổ hợp phím đã phân tích từ chuỗi chuẩn hoá của [`HotkeyPrefs`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub key: String,
}

/// Phân tích chuỗi phím tắt dạng `"mod+shift+s"` theo hệ điều hành hiện hành.
pub fn parse_hotkey_combo(raw: &str, is_macos: bool) -> Option<ParsedHotkey> {
    let norm = HotkeyPrefs::normalize_combo(raw)?;
    let mut parts = norm.split('+');
    let key = parts.next_back()?.trim().to_string();
    if key.is_empty() {
        return None;
    }
    let (mut ctrl, mut alt, mut shift, mut meta) = (false, false, false, false);
    for tok in parts {
        match tok {
            "mod" => {
                if is_macos {
                    meta = true;
                } else {
                    ctrl = true;
                }
            }
            "ctrl" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            _ => {}
        }
    }
    if !ctrl && !alt && !shift && !meta && !HotkeyPrefs::is_standalone_key(&key) {
        return None;
    }
    Some(ParsedHotkey {
        ctrl,
        alt,
        shift,
        meta,
        key,
    })
}

/// Khởi động trình lắng nghe phím tắt chụp màn hình toàn hệ thống (gọi 1 lần lúc khởi động).
pub fn install(event_tx: EventTx) {
    #[cfg(target_os = "windows")]
    win_impl::install(event_tx);
    #[cfg(target_os = "linux")]
    linux_impl::install(event_tx);
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = event_tx;
    }
}

/// Tải lại phím tắt chụp màn hình toàn hệ thống sau khi người dùng đổi trong Cài đặt.
pub fn reload() {
    #[cfg(target_os = "windows")]
    win_impl::notify_reload();
    #[cfg(target_os = "linux")]
    linux_impl::notify_reload();
}

/// Tạm dừng / khôi phục phím tắt toàn hệ thống (vd khi đang ghi phím tắt trong Hotkey Studio).
pub fn set_suspended(suspended: bool) {
    if SUSPENDED.swap(suspended, Ordering::SeqCst) != suspended {
        reload();
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use std::ptr;
    use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};

    use serde_json::json;
    use tracing::{info, warn};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
        UnregisterHotKey, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, PM_NOREMOVE,
        PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
        WM_APP, WM_HOTKEY, WM_KEYDOWN, WM_SYSKEYDOWN,
    };

    use super::{ParsedHotkey, SUSPENDED, parse_hotkey_combo};
    use crate::system::{EventTx, window_state};

    const HOTKEY_ID_WITH: i32 = 1;
    const HOTKEY_ID_HIDE: i32 = 2;
    const HOTKEY_ID_REC_PRTSC: i32 = 101;
    const HOTKEY_ID_REC_CTRL_PRTSC: i32 = 102;
    const HOTKEY_ID_REC_ALT_PRTSC: i32 = 103;
    const HOTKEY_ID_REC_SHIFT_PRTSC: i32 = 104;
    const VK_SNAPSHOT: u32 = 0x2C;
    const WM_RELOAD_HOTKEYS: u32 = WM_APP + 1;
    const WM_HOOK_HOTKEY: u32 = WM_APP + 2;

    /// Bitmask modifier (`0x01=Ctrl, 0x02=Alt, 0x04=Shift, 0x08=Win`) + `0x10=active`
    /// cho các phím tắt dùng `VK_SNAPSHOT` (PrtSc) để `WH_KEYBOARD_LL` bắt chính xác
    /// trên mọi cửa sổ Windows 10/11 (kể cả khi `RegisterHotKey(VK_SNAPSHOT)` bị chiếm/chặn).
    const PRTSC_HOOK_ACTIVE: u32 = 0x10;
    static PRTSC_WITH_MASK: AtomicU32 = AtomicU32::new(0);
    static PRTSC_HIDE_MASK: AtomicU32 = AtomicU32::new(0);
    static LAST_TRIGGER_MS: AtomicI64 = AtomicI64::new(0);
    static HOTKEY_TID: AtomicU32 = AtomicU32::new(0);

    fn parsed_mod_mask(parsed: &ParsedHotkey) -> u32 {
        let mut m = 0u32;
        if parsed.ctrl {
            m |= 0x01;
        }
        if parsed.alt {
            m |= 0x02;
        }
        if parsed.shift {
            m |= 0x04;
        }
        if parsed.meta {
            m |= 0x08;
        }
        m
    }

    unsafe fn current_mod_mask() -> u32 {
        let mut m = 0u32;
        if (GetAsyncKeyState(VK_CONTROL as i32) as u16) & 0x8000 != 0 {
            m |= 0x01;
        }
        if (GetAsyncKeyState(VK_MENU as i32) as u16) & 0x8000 != 0 {
            m |= 0x02;
        }
        if (GetAsyncKeyState(VK_SHIFT as i32) as u16) & 0x8000 != 0 {
            m |= 0x04;
        }
        if ((GetAsyncKeyState(VK_LWIN as i32) as u16) & 0x8000 != 0)
            || ((GetAsyncKeyState(VK_RWIN as i32) as u16) & 0x8000 != 0)
        {
            m |= 0x08;
        }
        m
    }

    unsafe extern "system" fn ll_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 && (wparam == WM_KEYDOWN as WPARAM || wparam == WM_SYSKEYDOWN as WPARAM) {
            let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
            if kb.vkCode == VK_SNAPSHOT && (kb.flags & LLKHF_INJECTED) == 0 {
                let tid = HOTKEY_TID.load(Ordering::Relaxed);
                if tid != 0 {
                    let mods = current_mod_mask();
                    if SUSPENDED.load(Ordering::Relaxed) {
                        let rec_id = match mods {
                            0x00 => Some(HOTKEY_ID_REC_PRTSC),
                            0x01 => Some(HOTKEY_ID_REC_CTRL_PRTSC),
                            0x02 => Some(HOTKEY_ID_REC_ALT_PRTSC),
                            0x04 => Some(HOTKEY_ID_REC_SHIFT_PRTSC),
                            _ => None,
                        };
                        if let Some(id) = rec_id {
                            PostThreadMessageW(tid, WM_HOOK_HOTKEY, id as WPARAM, 0);
                            return 1;
                        }
                    } else {
                        let with_m = PRTSC_WITH_MASK.load(Ordering::Relaxed);
                        if (with_m & PRTSC_HOOK_ACTIVE) != 0 && (with_m & 0x0f) == mods {
                            PostThreadMessageW(tid, WM_HOOK_HOTKEY, HOTKEY_ID_WITH as WPARAM, 0);
                            return 1;
                        }
                        let hide_m = PRTSC_HIDE_MASK.load(Ordering::Relaxed);
                        if (hide_m & PRTSC_HOOK_ACTIVE) != 0 && (hide_m & 0x0f) == mods {
                            PostThreadMessageW(tid, WM_HOOK_HOTKEY, HOTKEY_ID_HIDE as WPARAM, 0);
                            return 1;
                        }
                    }
                }
            }
        }
        CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
    }

    fn key_to_vk(key: &str) -> Option<u32> {
        let k = key.trim().to_ascii_lowercase();
        if k.len() == 1 {
            let b = k.as_bytes()[0];
            if b.is_ascii_lowercase() {
                return Some((b - b'a' + 0x41) as u32);
            }
            if b.is_ascii_digit() {
                return Some(b as u32);
            }
        }
        match k.as_str() {
            "f1" => Some(0x70),
            "f2" => Some(0x71),
            "f3" => Some(0x72),
            "f4" => Some(0x73),
            "f5" => Some(0x74),
            "f6" => Some(0x75),
            "f7" => Some(0x76),
            "f8" => Some(0x77),
            "f9" => Some(0x78),
            "f10" => Some(0x79),
            "f11" => Some(0x7A),
            "f12" => Some(0x7B),
            "printscreen" | "snapshot" | "prtsc" => Some(0x2C),
            "insert" => Some(0x2D),
            "delete" => Some(0x2E),
            "home" => Some(0x24),
            "end" => Some(0x23),
            "pageup" => Some(0x21),
            "pagedown" => Some(0x22),
            "space" => Some(0x20),
            "tab" => Some(0x09),
            "enter" | "return" => Some(0x0D),
            "backspace" => Some(0x08),
            "," => Some(0xBC),
            "." => Some(0xBE),
            "/" => Some(0xBF),
            ";" => Some(0xBA),
            "'" => Some(0xDE),
            "[" => Some(0xDB),
            "]" => Some(0xDD),
            "\\" => Some(0xDC),
            "-" => Some(0xBD),
            "=" => Some(0xBB),
            "`" => Some(0xC0),
            _ => None,
        }
    }

    fn to_win32(parsed: &ParsedHotkey) -> Option<(u32, u32)> {
        let vk = key_to_vk(&parsed.key)?;
        let mut mods = MOD_NOREPEAT;
        if parsed.ctrl {
            mods |= MOD_CONTROL;
        }
        if parsed.alt {
            mods |= MOD_ALT;
        }
        if parsed.shift {
            mods |= MOD_SHIFT;
        }
        if parsed.meta {
            mods |= MOD_WIN;
        }
        Some((mods, vk))
    }

    unsafe fn unregister_all() {
        UnregisterHotKey(ptr::null_mut(), HOTKEY_ID_WITH);
        UnregisterHotKey(ptr::null_mut(), HOTKEY_ID_HIDE);
        UnregisterHotKey(ptr::null_mut(), HOTKEY_ID_REC_PRTSC);
        UnregisterHotKey(ptr::null_mut(), HOTKEY_ID_REC_CTRL_PRTSC);
        UnregisterHotKey(ptr::null_mut(), HOTKEY_ID_REC_ALT_PRTSC);
        UnregisterHotKey(ptr::null_mut(), HOTKEY_ID_REC_SHIFT_PRTSC);
    }

    unsafe fn sync_prtsc_hook(hook: &mut HHOOK, need_hook: bool) {
        if need_hook && hook.is_null() {
            let h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), ptr::null_mut(), 0);
            if !h.is_null() {
                *hook = h;
                info!("[global-hotkey] đã bật WH_KEYBOARD_LL cho phím PrtSc");
            } else {
                warn!("[global-hotkey] không bật được WH_KEYBOARD_LL cho phím PrtSc");
            }
        } else if !need_hook && !hook.is_null() {
            UnhookWindowsHookEx(*hook);
            *hook = ptr::null_mut();
        }
    }

    unsafe fn register_current(event_tx: &EventTx, notify_on_fail: bool, hook: &mut HHOOK) {
        unregister_all();
        PRTSC_WITH_MASK.store(0, Ordering::SeqCst);
        PRTSC_HIDE_MASK.store(0, Ordering::SeqCst);
        if SUSPENDED.load(Ordering::SeqCst) {
            // Win32 không gửi WM_KEYDOWN cho VK_SNAPSHOT (PrtSc), nên bật cả hook +
            // RegisterHotKey tạm trong lúc ghi phím tắt để bấm trực tiếp phím PrtSc được.
            sync_prtsc_hook(hook, true);
            let _ = RegisterHotKey(ptr::null_mut(), HOTKEY_ID_REC_PRTSC, MOD_NOREPEAT, VK_SNAPSHOT);
            let _ = RegisterHotKey(
                ptr::null_mut(),
                HOTKEY_ID_REC_CTRL_PRTSC,
                MOD_NOREPEAT | MOD_CONTROL,
                VK_SNAPSHOT,
            );
            let _ = RegisterHotKey(
                ptr::null_mut(),
                HOTKEY_ID_REC_ALT_PRTSC,
                MOD_NOREPEAT | MOD_ALT,
                VK_SNAPSHOT,
            );
            let _ = RegisterHotKey(
                ptr::null_mut(),
                HOTKEY_ID_REC_SHIFT_PRTSC,
                MOD_NOREPEAT | MOD_SHIFT,
                VK_SNAPSHOT,
            );
            return;
        }
        let cfg = window_state::settings();
        let mut need_prtsc_hook = false;
        for (id, combo, label) in [
            (HOTKEY_ID_WITH, cfg.hotkeys.screenshot_with_zaneik.as_str(), "with_zaneik"),
            (HOTKEY_ID_HIDE, cfg.hotkeys.screenshot_hide_zaneik.as_str(), "hide_zaneik"),
        ] {
            if let Some(parsed) = parse_hotkey_combo(combo, false) {
                if let Some((mods, vk)) = to_win32(&parsed) {
                    let is_prtsc = vk == VK_SNAPSHOT;
                    if is_prtsc {
                        need_prtsc_hook = true;
                        let mask = PRTSC_HOOK_ACTIVE | parsed_mod_mask(&parsed);
                        if id == HOTKEY_ID_WITH {
                            PRTSC_WITH_MASK.store(mask, Ordering::SeqCst);
                        } else {
                            PRTSC_HIDE_MASK.store(mask, Ordering::SeqCst);
                        }
                    }
                    let slot_atomic = if id == HOTKEY_ID_WITH {
                        &super::HOTKEY_WITH_STATE
                    } else {
                        &super::HOTKEY_HIDE_STATE
                    };
                    if RegisterHotKey(ptr::null_mut(), id, mods, vk) != 0 {
                        slot_atomic.store(1, Ordering::Relaxed);
                        info!("[global-hotkey] đã đăng ký phím tắt chụp màn hình ({label}): {combo}");
                    } else if is_prtsc {
                        // Windows 11 Snipping Tool thường giữ RegisterHotKey(VK_SNAPSHOT);
                        // WH_KEYBOARD_LL phía dưới vẫn bắt PrtSc ổn định trên mọi cửa sổ.
                        slot_atomic.store(1, Ordering::Relaxed);
                        info!("[global-hotkey] RegisterHotKey({combo}) bị chiếm; dùng WH_KEYBOARD_LL cho ({label})");
                    } else {
                        slot_atomic.store(2, Ordering::Relaxed);
                        warn!("[global-hotkey] không đăng ký được phím tắt {combo} ({label}) — có thể đang bị ứng dụng khác chiếm");
                        if notify_on_fail {
                            let _ = event_tx.send((
                                "system-event".to_string(),
                                json!({
                                    "action": "hotkey-register-failed",
                                    "combo": combo,
                                }),
                            ));
                        }
                    }
                }
            }
        }
        sync_prtsc_hook(hook, need_prtsc_hook);
    }

    pub fn install(event_tx: EventTx) {
        if HOTKEY_TID.load(Ordering::SeqCst) != 0 {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("zaneik-global-hotkey".to_string())
            .spawn(move || unsafe {
                let mut msg: MSG = core::mem::zeroed();
                // Tạo hàng đợi thông điệp Win32 trước khi công bố thread ID.
                PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);
                let tid = GetCurrentThreadId();
                HOTKEY_TID.store(tid, Ordering::SeqCst);
                let mut hook: HHOOK = ptr::null_mut();
                register_current(&event_tx, false, &mut hook);

                while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                    if crate::system::is_quitting() {
                        break;
                    }
                    if msg.message == WM_RELOAD_HOTKEYS {
                        register_current(&event_tx, true, &mut hook);
                    } else if msg.message == WM_HOTKEY || msg.message == WM_HOOK_HOTKEY {
                        let id = msg.wParam as i32;
                        let now_ms = crate::system::unix_ms();
                        let prev = LAST_TRIGGER_MS.load(Ordering::Relaxed);
                        if now_ms.saturating_sub(prev) < 220 {
                            continue;
                        }
                        LAST_TRIGGER_MS.store(now_ms, Ordering::Relaxed);
                        if SUSPENDED.load(Ordering::SeqCst) {
                            let recorded = match id {
                                HOTKEY_ID_REC_PRTSC => Some("printscreen"),
                                HOTKEY_ID_REC_CTRL_PRTSC => Some("mod+printscreen"),
                                HOTKEY_ID_REC_ALT_PRTSC => Some("alt+printscreen"),
                                HOTKEY_ID_REC_SHIFT_PRTSC => Some("shift+printscreen"),
                                _ => None,
                            };
                            if let Some(combo) = recorded {
                                let _ = event_tx.send((
                                    "system-event".to_string(),
                                    json!({
                                        "action": "hotkey-record",
                                        "combo": combo,
                                    }),
                                ));
                            }
                            continue;
                        }
                        if id != HOTKEY_ID_WITH && id != HOTKEY_ID_HIDE {
                            continue;
                        }
                        let exclude = id == HOTKEY_ID_HIDE;
                        let _ = event_tx.send((
                            "system-event".to_string(),
                            json!({
                                "action": "screenshot",
                                "exclude_zaneik": exclude,
                            }),
                        ));
                    }
                }
                sync_prtsc_hook(&mut hook, false);
                unregister_all();
                HOTKEY_TID.store(0, Ordering::SeqCst);
            });
    }

    pub fn probe_combo_once(combo: &str, is_global_screenshot: bool) -> super::HotkeyStatus {
        let Some(parsed) = parse_hotkey_combo(combo, false) else {
            return super::HotkeyStatus::LocalOnly;
        };
        let Some((mods, vk)) = to_win32(&parsed) else {
            return super::HotkeyStatus::LocalOnly;
        };
        if vk == VK_SNAPSHOT && is_global_screenshot {
            return super::HotkeyStatus::Available;
        }
        const PROBE_ID: i32 = 9001;
        unsafe {
            if RegisterHotKey(ptr::null_mut(), PROBE_ID, mods, vk) != 0 {
                let _ = UnregisterHotKey(ptr::null_mut(), PROBE_ID);
                super::HotkeyStatus::Available
            } else {
                super::HotkeyStatus::Occupied
            }
        }
    }

    pub fn notify_reload() {
        let tid = HOTKEY_TID.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_RELOAD_HOTKEYS, 0, 0);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    use serde_json::json;
    use tracing::info;
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};

    use super::{ParsedHotkey, SUSPENDED, parse_hotkey_combo};
    use crate::system::{EventTx, window_state};

    static STARTED: AtomicBool = AtomicBool::new(false);
    static RELOAD_GEN: AtomicU64 = AtomicU64::new(1);

    fn key_to_keysym(key: &str) -> Option<u32> {
        let k = key.trim().to_ascii_lowercase();
        if k.len() == 1 {
            let b = k.as_bytes()[0];
            if b.is_ascii_lowercase() || b.is_ascii_digit() {
                return Some(b as u32);
            }
        }
        match k.as_str() {
            "f1" => Some(0xffbe),
            "f2" => Some(0xffbf),
            "f3" => Some(0xffc0),
            "f4" => Some(0xffc1),
            "f5" => Some(0xffc2),
            "f6" => Some(0xffc3),
            "f7" => Some(0xffc4),
            "f8" => Some(0xffc5),
            "f9" => Some(0xffc6),
            "f10" => Some(0xffc7),
            "f11" => Some(0xffc8),
            "f12" => Some(0xffc9),
            "printscreen" | "snapshot" | "prtsc" => Some(0xff61),
            _ => None,
        }
    }

    fn resolve_keycode<C: Connection>(conn: &C, setup: &x11rb::protocol::xproto::Setup, keysym: u32) -> Option<u8> {
        let min_kc = setup.min_keycode;
        let max_kc = setup.max_keycode;
        let count = max_kc.saturating_sub(min_kc).saturating_add(1);
        let reply = conn.get_keyboard_mapping(min_kc, count).ok()?.reply().ok()?;
        let per = reply.keysyms_per_keycode as usize;
        if per == 0 {
            return None;
        }
        for (i, chunk) in reply.keysyms.chunks(per).enumerate() {
            if chunk.contains(&keysym) {
                return Some(min_kc.saturating_add(i as u8));
            }
        }
        None
    }

    fn x11_mod_mask(parsed: &ParsedHotkey) -> u16 {
        let mut m = 0u16;
        if parsed.ctrl {
            m |= u16::from(ModMask::CONTROL);
        }
        if parsed.alt {
            m |= u16::from(ModMask::M1);
        }
        if parsed.shift {
            m |= u16::from(ModMask::SHIFT);
        }
        if parsed.meta {
            m |= u16::from(ModMask::M4);
        }
        m
    }

    pub fn install(event_tx: EventTx) {
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("zaneik-global-hotkey".to_string())
            .spawn(move || {
                let Ok((conn, screen_num)) = x11rb::connect(None) else {
                    return;
                };
                let setup = conn.setup().clone();
                let root = setup.roots[screen_num].root;
                let extra_masks: [u16; 4] = [
                    0,
                    u16::from(ModMask::LOCK),
                    u16::from(ModMask::M2),
                    u16::from(ModMask::LOCK) | u16::from(ModMask::M2),
                ];

                let mut grabbed: Vec<(u8, u16, bool)> = Vec::new();
                let mut applied_gen = 0u64;

                loop {
                    if crate::system::is_quitting() {
                        break;
                    }
                    let cur_gen = RELOAD_GEN.load(Ordering::SeqCst);
                    if cur_gen != applied_gen {
                        for &(kc, mask, _) in &grabbed {
                            for &ex in &extra_masks {
                                let _ = conn.ungrab_key(kc, root, ModMask::from(mask | ex));
                            }
                        }
                        grabbed.clear();
                        if !SUSPENDED.load(Ordering::SeqCst) {
                            let cfg = window_state::settings();
                            for (combo, exclude) in [
                                (cfg.hotkeys.screenshot_with_zaneik.as_str(), false),
                                (cfg.hotkeys.screenshot_hide_zaneik.as_str(), true),
                            ] {
                                if let Some(parsed) = parse_hotkey_combo(combo, false) {
                                    if let Some(ks) = key_to_keysym(&parsed.key) {
                                        if let Some(kc) = resolve_keycode(&conn, &setup, ks) {
                                            let mask = x11_mod_mask(&parsed);
                                            let mut ok = true;
                                            for &ex in &extra_masks {
                                                let grabbed_ok = conn
                                                    .grab_key(
                                                        false,
                                                        root,
                                                        ModMask::from(mask | ex),
                                                        kc,
                                                        GrabMode::ASYNC,
                                                        GrabMode::ASYNC,
                                                    )
                                                    .ok()
                                                    .is_some_and(|cookie| cookie.check().is_ok());
                                                if !grabbed_ok {
                                                    ok = false;
                                                }
                                            }
                                            let slot_atomic = if exclude {
                                                &super::HOTKEY_HIDE_STATE
                                            } else {
                                                &super::HOTKEY_WITH_STATE
                                            };
                                            slot_atomic.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
                                            if ok {
                                                grabbed.push((kc, mask, exclude));
                                                info!("[global-hotkey] X11 grab phím chụp màn hình: {combo}");
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        let _ = conn.flush();
                        applied_gen = cur_gen;
                    }

                    match conn.poll_for_event() {
                        Ok(Some(Event::KeyPress(ev))) => {
                            if SUSPENDED.load(Ordering::SeqCst) {
                                continue;
                            }
                            let clean_state =
                                u16::from(ev.state) & !(u16::from(ModMask::LOCK) | u16::from(ModMask::M2));
                            if let Some(&(_, _, exclude)) = grabbed
                                .iter()
                                .find(|&&(kc, mask, _)| kc == ev.detail && mask == clean_state)
                            {
                                let _ = event_tx.send((
                                    "system-event".to_string(),
                                    json!({
                                        "action": "screenshot",
                                        "exclude_zaneik": exclude,
                                    }),
                                ));
                            }
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => std::thread::sleep(Duration::from_millis(35)),
                        Err(_) => break,
                    }
                }
            });
    }

    pub fn probe_combo_once(combo: &str) -> super::HotkeyStatus {
        let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let has_display = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
        if has_wayland || !has_display {
            return super::HotkeyStatus::LocalOnly;
        }
        let Some(parsed) = parse_hotkey_combo(combo, false) else {
            return super::HotkeyStatus::LocalOnly;
        };
        let Some(ks) = key_to_keysym(&parsed.key) else {
            return super::HotkeyStatus::LocalOnly;
        };
        let Ok((conn, screen_num)) = x11rb::connect(None) else {
            return super::HotkeyStatus::LocalOnly;
        };
        let setup = conn.setup().clone();
        let Some(screen) = setup.roots.get(screen_num) else {
            return super::HotkeyStatus::LocalOnly;
        };
        let root = screen.root;
        let Some(kc) = resolve_keycode(&conn, &setup, ks) else {
            return super::HotkeyStatus::LocalOnly;
        };
        let mask = x11_mod_mask(&parsed);
        let ok = conn
            .grab_key(
                false,
                root,
                ModMask::from(mask),
                kc,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .ok()
            .is_some_and(|cookie| cookie.check().is_ok());
        if ok {
            let _ = conn.ungrab_key(kc, root, ModMask::from(mask));
            let _ = conn.flush();
            super::HotkeyStatus::Available
        } else {
            super::HotkeyStatus::Occupied
        }
    }

    pub fn notify_reload() {
        RELOAD_GEN.fetch_add(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hotkey_combo_handles_os_mod_and_modifiers() {
        let win = parse_hotkey_combo("mod+shift+s", false).unwrap();
        assert!(win.ctrl && win.shift && !win.alt && !win.meta);
        assert_eq!(win.key, "s");

        let mac = parse_hotkey_combo("mod+alt+s", true).unwrap();
        assert!(!mac.ctrl && mac.alt && !mac.shift && mac.meta);
        assert_eq!(mac.key, "s");

        assert!(parse_hotkey_combo("s", false).is_none());
        assert!(parse_hotkey_combo("", false).is_none());

        let prtsc = parse_hotkey_combo("PrtSc", false).unwrap();
        assert!(!prtsc.ctrl && !prtsc.alt && !prtsc.shift && !prtsc.meta);
        assert_eq!(prtsc.key, "printscreen");

        let alt_prtsc = parse_hotkey_combo("alt+printscreen", false).unwrap();
        assert!(!alt_prtsc.ctrl && alt_prtsc.alt && !alt_prtsc.shift && !alt_prtsc.meta);
        assert_eq!(alt_prtsc.key, "printscreen");
    }
}
