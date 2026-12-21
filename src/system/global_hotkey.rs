//! Bộ lắng nghe phím tắt chụp màn hình toàn hệ thống (chạy ngầm 0% CPU).
//!
//! - **Windows:** dùng Win32 `RegisterHotKey` trên luồng nền riêng với vòng lặp
//!   `GetMessageW` chuẩn; hỗ trợ tải lại tức thì khi người dùng đổi phím tắt
//!   trong Cài đặt và tạm gỡ trong lúc đang ghi phím tắt mới (`set_suspended`).
//! - **Linux (X11/XWayland):** dùng `x11rb` `grab_key` trên root window ở luồng
//!   nền riêng (bỏ qua yên lặng khi không có `DISPLAY`/Wayland thuần).
//! - **macOS:** giữ lối gọi sạch (kích hoạt chụp ngầm qua khay hệ thống hoặc
//!   phím tắt trong ứng dụng).

use std::sync::atomic::{AtomicBool, Ordering};

use crate::system::EventTx;
use crate::system::window_state::HotkeyPrefs;

static SUSPENDED: AtomicBool = AtomicBool::new(false);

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
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::json;
    use tracing::{info, warn};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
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

    static HOTKEY_TID: AtomicU32 = AtomicU32::new(0);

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

    unsafe fn register_current(event_tx: &EventTx, notify_on_fail: bool) {
        unregister_all();
        if SUSPENDED.load(Ordering::SeqCst) {
            // Win32 không gửi WM_KEYDOWN cho VK_SNAPSHOT (PrtSc), nên đăng ký tạm
            // trong lúc ghi phím tắt để người dùng bấm trực tiếp phím PrtSc được.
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
        for (id, combo, label) in [
            (HOTKEY_ID_WITH, cfg.hotkeys.screenshot_with_zaneik.as_str(), "with_zaneik"),
            (HOTKEY_ID_HIDE, cfg.hotkeys.screenshot_hide_zaneik.as_str(), "hide_zaneik"),
        ] {
            if let Some(parsed) = parse_hotkey_combo(combo, false) {
                if let Some((mods, vk)) = to_win32(&parsed) {
                    if RegisterHotKey(ptr::null_mut(), id, mods, vk) != 0 {
                        info!("[global-hotkey] đã đăng ký phím tắt chụp màn hình ({label}): {combo}");
                    } else {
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
                register_current(&event_tx, false);

                while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                    if crate::system::is_quitting() {
                        break;
                    }
                    if msg.message == WM_RELOAD_HOTKEYS {
                        register_current(&event_tx, true);
                    } else if msg.message == WM_HOTKEY {
                        let id = msg.wParam as i32;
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
                unregister_all();
                HOTKEY_TID.store(0, Ordering::SeqCst);
            });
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
                                            for &ex in &extra_masks {
                                                let _ = conn.grab_key(
                                                    false,
                                                    root,
                                                    ModMask::from(mask | ex),
                                                    kc,
                                                    GrabMode::ASYNC,
                                                    GrabMode::ASYNC,
                                                );
                                            }
                                            grabbed.push((kc, mask, exclude));
                                            info!("[global-hotkey] X11 grab phím chụp màn hình: {combo}");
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
