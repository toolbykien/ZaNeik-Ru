//! Hệ thống giao diện và bảng màu chủ đề cho ZaNeik (GPUI).
//!
//! Hỗ trợ đầy đủ 2 bảng màu **Obsidian Dark** và **Light**, chuyển đổi tức thì
//! cùng với đồng bộ `gpui_component::ThemeMode`.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use gpui::{App, FontFallbacks, Hsla, Window, WindowAppearance};
use gpui_component::{Theme, ThemeMode};

/// Phông chữ hệ thống mặc định sắc nét chuẩn bản địa (giống Chrome / Antigravity):
/// - Windows: `"Segoe UI"` (TrueType hinting gốc cho DirectWrite / ClearType)
/// - macOS: `".AppleSystemUIFont"` (SF Pro)
/// - Linux: `"Inter"`
#[cfg(target_os = "windows")]
pub const NATIVE_UI_FONT_FAMILY: &str = "Segoe UI";
#[cfg(target_os = "macos")]
pub const NATIVE_UI_FONT_FAMILY: &str = ".AppleSystemUIFont";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const NATIVE_UI_FONT_FAMILY: &str = "Inter";

static SYSTEM_LIGHT_APPEARANCE: AtomicBool = AtomicBool::new(false);
// 0 = unsynced, 1 = dark, 2 = light
static SYNCED_THEME_STATE: AtomicU8 = AtomicU8::new(0);
// 0 = system (native), 1 = Inter, 2 = Be Vietnam Pro
static ACTIVE_FONT_PREF: AtomicU8 = AtomicU8::new(0);
/// Màu chủ đạo đang kích hoạt (`0x00RRGGBB`, `0xFF00_0000` = dùng mặc định Zalo Blue).
const DEFAULT_PRIMARY_SENTINEL: u32 = 0xFF00_0000;
static ACTIVE_PRIMARY_RGB: AtomicU32 = AtomicU32::new(DEFAULT_PRIMARY_SENTINEL);
static SYNCED_PRIMARY_RGB: AtomicU32 = AtomicU32::new(u32::MAX);

/// Bộ màu chủ đạo (Primary) dựng sẵn cho Thiết lập -> Giao diện & hiển thị.
pub const PRIMARY_PRESETS: &[(&str, &str, &str)] = &[
    ("#0b7cff", "Xanh Zalo", "Zalo Blue"),
    ("#10b981", "Ngọc lục bảo", "Emerald"),
    ("#8b5cf6", "Tím oải hương", "Violet"),
    ("#f97316", "Cam năng động", "Tangerine"),
    ("#e11d48", "Đỏ hồng", "Crimson Rose"),
    ("#06b6d4", "Xanh ngọc", "Cyan"),
    ("#eab308", "Vàng nắng", "Sunburst"),
];

/// Giải mã chuỗi mã màu hex (`#rrggbb`, `rrggbb`, `#rgb`) thành RGB 24-bit.
pub fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let s = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if s.len() == 6 {
        u32::from_str_radix(s, 16).ok()
    } else if s.len() == 3 {
        let mut out = 0u32;
        for ch in s.chars() {
            let d = ch.to_digit(16)?;
            out = (out << 8) | (d << 4) | d;
        }
        Some(out)
    } else {
        None
    }
}

/// Cập nhật màu chủ đạo toàn cục từ cấu hình (`"#0b7cff"` hoặc mã `#rrggbb` bất kỳ).
pub fn set_primary_color(raw: &str) {
    let next = match parse_hex_rgb(raw) {
        Some(rgb) if rgb != 0x0b7cff => rgb & 0x00ff_ffff,
        _ => DEFAULT_PRIMARY_SENTINEL,
    };
    ACTIVE_PRIMARY_RGB.store(next, Ordering::Relaxed);
}

/// Mã RGB 24-bit của màu chủ đạo hiện hành (trả về mặc định Zalo Blue nếu chưa tuỳ chỉnh).
#[inline]
pub fn current_primary_rgb(is_light: bool) -> u32 {
    let v = ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed);
    if v == DEFAULT_PRIMARY_SENTINEL {
        if is_light { 0x0068ff } else { 0x0b7cff }
    } else {
        v & 0x00ff_ffff
    }
}

/// Chuyển màu RGB 24-bit sang hệ HSV (`h`: `0.0..360.0`, `s`: `0.0..=1.0`, `v`: `0.0..=1.0`).
pub fn rgb_to_hsv(rgb: u32) -> (f32, f32, f32) {
    let r = (((rgb >> 16) & 0xff) as f32) / 255.0;
    let g = (((rgb >> 8) & 0xff) as f32) / 255.0;
    let b = ((rgb & 0xff) as f32) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let h = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

/// Chuyển hệ màu HSV (`h`: `0.0..360.0`, `s`: `0.0..=1.0`, `v`: `0.0..=1.0`) về RGB 24-bit.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = if h.is_finite() { h.rem_euclid(360.0) } else { 0.0 };
    let s = if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.0 };
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

/// Pha trộn tuyến tính hai màu RGB 24-bit (`t = 0.0 -> a`, `t = 1.0 -> b`).
#[inline]
pub fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let ar = ((a >> 16) & 0xff) as f32;
    let ag = ((a >> 8) & 0xff) as f32;
    let ab = (a & 0xff) as f32;
    let br = ((b >> 16) & 0xff) as f32;
    let bg = ((b >> 8) & 0xff) as f32;
    let bb = (b & 0xff) as f32;
    let r = (ar + (br - ar) * t).round().clamp(0.0, 255.0) as u32;
    let g = (ag + (bg - ag) * t).round().clamp(0.0, 255.0) as u32;
    let bl = (ab + (bb - ab) * t).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | bl
}

/// Độ chói tương đối chuẩn WCAG 2.1 (`0.0` đen tuyệt đối .. `1.0` trắng tuyệt đối).
#[inline]
pub fn relative_luminance(rgb: u32) -> f32 {
    fn lin(c: u32) -> f32 {
        let s = (c as f32) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    let r = lin((rgb >> 16) & 0xff);
    let g = lin((rgb >> 8) & 0xff);
    let b = lin(rgb & 0xff);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Chọn màu chữ/icon đối lập tương phản cao trên nền `bg_rgb`:
/// nền sáng (`L > 0.24`) dùng mực tối `#0b1220`, nền đậm dùng trắng `#ffffff`.
#[inline]
pub fn contrast_ink_rgb(bg_rgb: u32) -> u32 {
    if relative_luminance(bg_rgb) > 0.24 {
        0x0b1220
    } else {
        0xffffff
    }
}

/// Trả về `Hsla` chữ/icon đối lập cho bất kỳ màu nền RGB 24-bit nào.
#[inline]
pub fn contrast_ink_for_rgb(bg_rgb: u32) -> Hsla {
    hex(contrast_ink_rgb(bg_rgb))
}

/// Tự động hiệu chỉnh sắc độ chữ/icon màu `rgb` để luôn rõ nét trên nền Dark hoặc Light.
pub fn readable_accent_fg_rgb(rgb: u32, is_dark: bool) -> u32 {
    let mut cur = rgb & 0x00ff_ffff;
    if is_dark {
        for _ in 0..8 {
            if relative_luminance(cur) >= 0.34 {
                break;
            }
            cur = mix_rgb(cur, 0xffffff, 0.22);
        }
    } else {
        for _ in 0..8 {
            if relative_luminance(cur) <= 0.22 {
                break;
            }
            cur = mix_rgb(cur, 0x0b1220, 0.22);
        }
    }
    cur
}

/// Cập nhật lựa chọn phông chữ toàn cục (`"system"` | `"inter"` | `"be_vietnam_pro"`).
pub fn set_ui_font_pref(pref: &str) {
    let code = match pref.trim() {
        "inter" => 1,
        "be_vietnam_pro" => 2,
        _ => 0,
    };
    ACTIVE_FONT_PREF.store(code, Ordering::Relaxed);
}

/// Tên họ phông chữ đang áp dụng cho mọi cửa sổ GPUI.
#[inline]
pub fn current_ui_font_family() -> &'static str {
    match ACTIVE_FONT_PREF.load(Ordering::Relaxed) {
        1 => "Inter",
        2 => "Be Vietnam Pro",
        _ => NATIVE_UI_FONT_FAMILY,
    }
}

/// Byte font Be Vietnam Pro Regular nhúng sẵn (dùng chung cho UI + rasterizer ảnh chụp).
pub const BE_VIETNAM_PRO_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/BeVietnamPro-Regular.ttf");

/// Byte font Be Vietnam Pro Bold nhúng sẵn (dùng chung cho UI + rasterizer ảnh chụp).
pub const BE_VIETNAM_PRO_BOLD: &[u8] =
    include_bytes!("../../assets/fonts/BeVietnamPro-Bold.ttf");

/// Nạp sẵn 8 face tĩnh OFL (4 Inter + 4 Be Vietnam Pro) để người dùng đổi phông tức thì
/// trong Cài đặt → Chung mà không phụ thuộc font cài sẵn trên máy.
pub fn bundled_ui_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Bold.ttf")),
        Cow::Borrowed(BE_VIETNAM_PRO_REGULAR),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BeVietnamPro-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/BeVietnamPro-SemiBold.ttf")),
        Cow::Borrowed(BE_VIETNAM_PRO_BOLD),
    ]
}

/// Shared emoji & symbol fallback chain prioritizing the synthesized Zalo Emoji `sbix` font.
pub fn emoji_font_fallbacks() -> FontFallbacks {
    FontFallbacks::from_fonts(vec![
        "Zalo Emoji".into(),
        "Segoe UI Emoji".into(),
        "Twemoji".into(),
        "Twitter Color Emoji".into(),
        "Apple Color Emoji".into(),
        "Noto Emoji".into(),
        "Noto Sans Symbols 2".into(),
        "Noto Sans Symbols".into(),
        "Symbola".into(),
    ])
}

/// Update the cached OS appearance so `"system"` theme resolves dynamically to light or dark.
pub fn sync_window_appearance(appearance: WindowAppearance) -> bool {
    let is_light = matches!(
        appearance,
        WindowAppearance::Light | WindowAppearance::VibrantLight
    );
    SYSTEM_LIGHT_APPEARANCE.swap(is_light, Ordering::Relaxed) != is_light
}

/// Chuyển mã màu RGB 24-bit (vd `0x070a10`) thành `gpui::Hsla` (alpha = 1.0).
#[inline]
pub fn hex(v: u32) -> Hsla {
    gpui::rgb(v).into()
}

/// Chuyển mã màu RGB 24-bit kèm độ mờ `a` (`0.0..=1.0`) thành `gpui::Hsla`.
#[inline]
pub fn hexa(v: u32, a: f32) -> Hsla {
    let mut c = gpui::rgb(v);
    c.a = a.clamp(0.0, 1.0);
    c.into()
}

/// Bảng màu toàn cục ZaNeik (Obsidian Dark & Light).
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub is_dark: bool,
    pub control_track: Hsla,
    pub bg: Hsla,
    pub bg2: Hsla,
    pub rail: Hsla,
    pub rail_fg: Hsla,
    pub rail_ink_rgb: u32,
    pub rail_ink: Hsla,
    pub rail_hover: Hsla,
    pub rail_active: Hsla,
    pub panel2: Hsla,
    pub chat_bg: Hsla,
    pub surface: Hsla,
    pub surface2: Hsla,
    pub surface3: Hsla,
    pub glass: Hsla,
    pub border: Hsla,
    pub line_soft: Hsla,
    pub border_strong: Hsla,
    pub pinned_bg: Hsla,
    pub composer_bg: Hsla,
    pub hover_subtle: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub accent_rgb: u32,
    pub accent: Hsla,
    pub accent2: Hsla,
    pub accent_fg: Hsla,
    pub accent_soft: Hsla,
    pub accent_border: Hsla,
    pub accent_ink: Hsla,
    pub accent_grad_start: Hsla,
    pub accent_grad_end: Hsla,
    pub accent_grad_hover_start: Hsla,
    pub accent_grad_hover_end: Hsla,
    pub badge: Hsla,
    pub green: Hsla,
    pub mine: Hsla,
    pub mine_border: Hsla,
    pub danger: Hsla,
    pub star: Hsla,
    pub amber: Hsla,
    pub overlay: Hsla,
}

/// Alias tương thích cho các module tham chiếu `ThemePalette`.
#[allow(dead_code)]
pub type ThemePalette = Palette;

/// Bộ "Signature Themes" có cá tính riêng: (id, tên VI, tên EN, nền khung, nền thẻ, màu nhấn gợi ý).
pub const SIGNATURE_THEMES: &[(&str, &str, &str, u32, u32, u32)] = &[
    ("ocean", "ZaNeik Ocean", "ZaNeik Ocean", 0x061120, 0x0d2138, 0x0ea5e9),
    ("oled", "Obsidian OLED", "Obsidian OLED", 0x000000, 0x0d1016, 0x38bdf8),
    ("catppuccin", "Catppuccin Mocha", "Catppuccin Mocha", 0x181825, 0x24273a, 0x89b4fa),
    ("nord", "Nordic Frost", "Nordic Frost", 0x242933, 0x3b4252, 0x88c0d0),
    ("emerald", "Emerald Forest", "Emerald Forest", 0x041411, 0x0e2c25, 0x10b981),
    ("amethyst", "Midnight Amethyst", "Midnight Amethyst", 0x0f091a, 0x1d1430, 0xa855f7),
    ("sakura", "Sakura Sương", "Sakura Mist", 0xf7f0f5, 0xffffff, 0xdb2777),
];

/// Returns whether the configured theme resolves to light mode.
#[inline]
pub fn is_light_theme(theme: &str) -> bool {
    let t = theme.trim();
    t.eq_ignore_ascii_case("light")
        || t.eq_ignore_ascii_case("sakura")
        || (t.eq_ignore_ascii_case("system") && SYSTEM_LIGHT_APPEARANCE.load(Ordering::Relaxed))
}

/// Bảng màu Obsidian Dark (mặc định).
pub fn dark_palette() -> Palette {
    let is_default = ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed) == DEFAULT_PRIMARY_SENTINEL;
    let acc_rgb = current_primary_rgb(false);
    let acc2_rgb = if is_default {
        0x3f9bff
    } else {
        mix_rgb(acc_rgb, 0xffffff, 0.20)
    };
    let acc_fg_rgb = if is_default {
        0x7cb9ff
    } else {
        readable_accent_fg_rgb(acc_rgb, true)
    };
    let ink_rgb = contrast_ink_rgb(acc_rgb);
    let mine_rgb = if is_default {
        0x173e73
    } else {
        mix_rgb(0x0d1524, acc_rgb, 0.30)
    };
    let mine_bd_rgb = if is_default {
        0x60a8ff
    } else {
        mix_rgb(acc_rgb, 0xffffff, 0.25)
    };
    let (g0, g1, gh0, gh1) = if is_default {
        (0x1fa2ff, 0x1d4ed8, 0x38b6ff, 0x2563eb)
    } else {
        (
            mix_rgb(acc_rgb, 0xffffff, 0.16),
            mix_rgb(acc_rgb, 0x0b1220, 0.22),
            mix_rgb(acc_rgb, 0xffffff, 0.26),
            mix_rgb(acc_rgb, 0x0b1220, 0.12),
        )
    };

    Palette {
        is_dark: true,
        control_track: hexa(0x080c14, 0.55),
        bg: hex(0x070a10),
        bg2: hex(0x0b0f17),
        rail: hex(if is_default {
            0x07090f
        } else {
            mix_rgb(0x07090f, acc_rgb, 0.12)
        }),
        rail_fg: hex(if is_default {
            0x8a97ad
        } else {
            mix_rgb(0x8a97ad, acc_rgb, 0.18)
        }),
        rail_ink_rgb: 0xffffff,
        rail_ink: hex(0xffffff),
        rail_hover: hexa(acc_rgb, 0.12),
        rail_active: hexa(acc_rgb, 0.22),
        panel2: hex(0x121826),
        chat_bg: hex(0x080c13),
        surface: hex(0x111622),
        surface2: hex(0x161d2b),
        surface3: hex(0x1e283b),
        glass: hexa(0x0e131e, 0.96),
        border: hexa(0xffffff, 0.085),
        line_soft: hexa(0xffffff, 0.055),
        border_strong: hexa(0xffffff, 0.16),
        pinned_bg: hexa(0x101724, 0.82),
        composer_bg: hexa(0x121927, 0.86),
        hover_subtle: hexa(0xffffff, 0.065),
        text: hex(0xeef3fb),
        text2: hex(0xbcc7d9),
        muted: hex(0x8a97ad),
        faint: hex(0x6f7c93),
        accent_rgb: acc_rgb,
        accent: hex(acc_rgb),
        accent2: hex(acc2_rgb),
        accent_fg: hex(acc_fg_rgb),
        accent_soft: hexa(acc_rgb, 0.16),
        accent_border: hexa(acc2_rgb, 0.32),
        accent_ink: hex(ink_rgb),
        accent_grad_start: hex(g0),
        accent_grad_end: hex(g1),
        accent_grad_hover_start: hex(gh0),
        accent_grad_hover_end: hex(gh1),
        badge: hex(0xff3b3b),
        green: hex(0x22c55e),
        mine: hex(mine_rgb),
        mine_border: hexa(mine_bd_rgb, 0.30),
        danger: hex(0xf05d67),
        star: hex(0xeab954),
        amber: hex(0xf59e0b),
        overlay: hexa(0x03060c, 0.68),
    }
}

/// Bảng màu giao diện Sáng (Light Theme).
pub fn light_palette() -> Palette {
    let is_default = ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed) == DEFAULT_PRIMARY_SENTINEL;
    let acc_rgb = current_primary_rgb(true);
    let acc2_rgb = if is_default {
        0x1877ff
    } else {
        mix_rgb(acc_rgb, 0x0b1220, 0.10)
    };
    let acc_fg_rgb = if is_default {
        0x005ae0
    } else {
        readable_accent_fg_rgb(acc_rgb, false)
    };
    let ink_rgb = contrast_ink_rgb(acc_rgb);
    let rail_rgb = if is_default {
        0x0068ff
    } else {
        mix_rgb(acc_rgb, 0x0b1220, 0.06)
    };
    let rail_ink = contrast_ink_rgb(rail_rgb);
    let mine_rgb = if is_default {
        0xe5f1ff
    } else {
        mix_rgb(0xffffff, acc_rgb, 0.13)
    };
    let (g0, g1, gh0, gh1) = if is_default {
        (0x1fa2ff, 0x1d4ed8, 0x38b6ff, 0x2563eb)
    } else {
        (
            mix_rgb(acc_rgb, 0xffffff, 0.14),
            mix_rgb(acc_rgb, 0x0b1220, 0.20),
            mix_rgb(acc_rgb, 0xffffff, 0.24),
            mix_rgb(acc_rgb, 0x0b1220, 0.10),
        )
    };

    Palette {
        is_dark: false,
        control_track: hex(0xf4f4f2),
        bg: hex(0xf4f4f2),
        bg2: hex(0xffffff),
        rail: hex(rail_rgb),
        rail_fg: hexa(rail_ink, 0.86),
        rail_ink_rgb: rail_ink,
        rail_ink: hex(rail_ink),
        rail_hover: hexa(rail_ink, 0.14),
        rail_active: hexa(rail_ink, 0.22),
        panel2: hex(0xf7f7f5),
        chat_bg: hex(0xecebe7),
        surface: hex(0xffffff),
        surface2: hex(0xf4f4f2),
        surface3: hex(0xe8e8e5),
        glass: hexa(0xffffff, 0.96),
        border: hexa(0x0f172a, 0.10),
        line_soft: hexa(0x0f172a, 0.06),
        border_strong: hexa(0x0f172a, 0.18),
        pinned_bg: hex(0xf1f5f9),
        composer_bg: hex(0xffffff),
        hover_subtle: hexa(0x0f172a, 0.06),
        text: hex(0x111827),
        text2: hex(0x374151),
        muted: hex(0x6b7280),
        faint: hex(0x8c95a3),
        accent_rgb: acc_rgb,
        accent: hex(acc_rgb),
        accent2: hex(acc2_rgb),
        accent_fg: hex(acc_fg_rgb),
        accent_soft: hexa(acc_rgb, 0.11),
        accent_border: hexa(acc_rgb, 0.26),
        accent_ink: hex(ink_rgb),
        accent_grad_start: hex(g0),
        accent_grad_end: hex(g1),
        accent_grad_hover_start: hex(gh0),
        accent_grad_hover_end: hex(gh1),
        badge: hex(0xff3b3b),
        green: hex(0x16a34a),
        mine: hex(mine_rgb),
        mine_border: hexa(acc_rgb, 0.20),
        danger: hex(0xd92d20),
        star: hex(0xd97706),
        amber: hex(0xd97706),
        overlay: hexa(0x0f172a, 0.42),
    }
}

/// Đồng bộ màu thanh điều hướng trái (Rail) & màu nhấn mặc định theo Signature Theme.
fn apply_signature_rail_and_accent(
    p: &mut Palette,
    rail_bg: u32,
    rail_fg: u32,
    sig_accent: u32,
) {
    let custom_primary = ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed) != DEFAULT_PRIMARY_SENTINEL;
    let eff_acc = if custom_primary { p.accent_rgb } else { sig_accent };
    p.rail = hex(if custom_primary {
        mix_rgb(rail_bg, eff_acc, 0.14)
    } else {
        rail_bg
    });
    p.rail_fg = hex(rail_fg);
    p.rail_hover = hexa(eff_acc, 0.14);
    p.rail_active = hexa(eff_acc, 0.24);
    if !custom_primary {
        let acc2 = mix_rgb(eff_acc, 0xffffff, 0.20);
        let acc_fg = readable_accent_fg_rgb(eff_acc, true);
        let ink = contrast_ink_rgb(eff_acc);
        let mine = mix_rgb(eff_acc, 0x0b1220, 0.56);
        let g0 = mix_rgb(eff_acc, 0xffffff, 0.16);
        let g1 = mix_rgb(eff_acc, 0x0b1220, 0.22);
        let gh0 = mix_rgb(eff_acc, 0xffffff, 0.26);
        let gh1 = mix_rgb(eff_acc, 0x0b1220, 0.12);
        p.accent_rgb = eff_acc;
        p.accent = hex(eff_acc);
        p.accent2 = hex(acc2);
        p.accent_fg = hex(acc_fg);
        p.accent_soft = hexa(eff_acc, 0.18);
        p.accent_border = hexa(acc2, 0.34);
        p.accent_ink = hex(ink);
        p.accent_grad_start = hex(g0);
        p.accent_grad_end = hex(g1);
        p.accent_grad_hover_start = hex(gh0);
        p.accent_grad_hover_end = hex(gh1);
        p.mine = hex(mine);
        p.mine_border = hexa(acc2, 0.32);
    }
}

/// Trả về bảng màu ứng với `shell_settings.theme`
/// (`"light"` | `"dark"` | `"system"` | `"sakura"` | `"ocean"` | `"oled"` | `"catppuccin"` | `"nord"` | `"emerald"` | `"amethyst"`).
pub fn palette(theme: &str) -> Palette {
    match theme.trim().to_ascii_lowercase().as_str() {
        "sakura" => {
            let mut p = light_palette();
            p.control_track = hex(0xf5ebf2);
            p.bg = hex(0xf7f0f5);
            p.bg2 = hex(0xfdfafc);
            p.panel2 = hex(0xfaf3f8);
            p.chat_bg = hex(0xf3eaf1);
            p.surface = hex(0xffffff);
            p.surface2 = hex(0xf5ebf2);
            p.surface3 = hex(0xebdce7);
            p.glass = hexa(0xfdfafc, 0.96);
            p.border = hexa(0x4a1d3d, 0.11);
            p.line_soft = hexa(0x4a1d3d, 0.065);
            p.border_strong = hexa(0x4a1d3d, 0.20);
            p.pinned_bg = hex(0xfaf0f6);
            p.composer_bg = hex(0xffffff);
            p.hover_subtle = hexa(0xdb2777, 0.065);
            p.text = hex(0x1f1224);
            p.text2 = hex(0x4a354f);
            p.muted = hex(0x7c6382);
            p.faint = hex(0xa28aa8);
            if ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed) == DEFAULT_PRIMARY_SENTINEL {
                let acc_rgb = 0xdb2777;
                let acc2_rgb = 0xbe185d;
                let acc_fg_rgb = 0xbe185d;
                let ink_rgb = contrast_ink_rgb(acc_rgb);
                let rail_rgb = 0xd93878;
                let rail_ink = contrast_ink_rgb(rail_rgb);
                p.rail = hex(rail_rgb);
                p.rail_fg = hexa(rail_ink, 0.88);
                p.rail_ink_rgb = rail_ink;
                p.rail_ink = hex(rail_ink);
                p.rail_hover = hexa(rail_ink, 0.14);
                p.rail_active = hexa(rail_ink, 0.22);
                p.accent_rgb = acc_rgb;
                p.accent = hex(acc_rgb);
                p.accent2 = hex(acc2_rgb);
                p.accent_fg = hex(acc_fg_rgb);
                p.accent_soft = hexa(acc_rgb, 0.11);
                p.accent_border = hexa(acc_rgb, 0.28);
                p.accent_ink = hex(ink_rgb);
                p.accent_grad_start = hex(0xf472b6);
                p.accent_grad_end = hex(0xdb2777);
                p.accent_grad_hover_start = hex(0xf9a8d4);
                p.accent_grad_hover_end = hex(0xbe185d);
                p.mine = hex(0xfce7f3);
                p.mine_border = hexa(acc_rgb, 0.22);
            }
            p
        }
        "ocean" => {
            let mut p = dark_palette();
            p.bg = hex(0x050e1a);
            p.bg2 = hex(0x081526);
            p.panel2 = hex(0x0a1c30);
            p.chat_bg = hex(0x071322);
            p.surface = hex(0x0d2036);
            p.surface2 = hex(0x132b46);
            p.surface3 = hex(0x1a385a);
            p.glass = hexa(0x0a1a2e, 0.88);
            p.border = hexa(0x7dd3fc, 0.13);
            p.line_soft = hexa(0x7dd3fc, 0.08);
            p.border_strong = hexa(0x7dd3fc, 0.24);
            p.composer_bg = hex(0x0b1c30);
            p.pinned_bg = hexa(0x0ea5e9, 0.11);
            p.hover_subtle = hexa(0x38bdf8, 0.08);
            p.text = hex(0xf0f7ff);
            p.text2 = hex(0xcbe0f5);
            p.muted = hex(0x88a8c9);
            p.faint = hex(0x5b7da0);
            apply_signature_rail_and_accent(&mut p, 0x09203b, 0x93c5fd, 0x0ea5e9);
            p
        }
        "oled" => {
            let mut p = dark_palette();
            p.control_track = hex(0x000000);
            p.bg = hex(0x000000);
            p.bg2 = hex(0x050608);
            p.panel2 = hex(0x080a0e);
            p.chat_bg = hex(0x000000);
            p.surface = hex(0x0b0d12);
            p.surface2 = hex(0x13161e);
            p.surface3 = hex(0x1b202b);
            p.glass = hexa(0x080a0e, 0.92);
            p.border = hexa(0xffffff, 0.11);
            p.line_soft = hexa(0xffffff, 0.07);
            p.border_strong = hexa(0xffffff, 0.22);
            p.composer_bg = hex(0x090b10);
            p.hover_subtle = hexa(0xffffff, 0.06);
            p.text = hex(0xffffff);
            p.text2 = hex(0xd6dce6);
            p.muted = hex(0x8e98a8);
            p.faint = hex(0x5e6775);
            apply_signature_rail_and_accent(&mut p, 0x05070a, 0xa1b0c4, 0x38bdf8);
            p
        }
        "catppuccin" => {
            let mut p = dark_palette();
            p.bg = hex(0x11111b);
            p.bg2 = hex(0x181825);
            p.panel2 = hex(0x181825);
            p.chat_bg = hex(0x1e1e2e);
            p.surface = hex(0x24273a);
            p.surface2 = hex(0x313244);
            p.surface3 = hex(0x45475a);
            p.glass = hexa(0x1e1e2e, 0.88);
            p.border = hexa(0xcdd6f4, 0.11);
            p.line_soft = hexa(0xcdd6f4, 0.07);
            p.border_strong = hexa(0xcdd6f4, 0.22);
            p.composer_bg = hex(0x181825);
            p.hover_subtle = hexa(0xcdd6f4, 0.06);
            p.text = hex(0xcdd6f4);
            p.text2 = hex(0xbac2de);
            p.muted = hex(0xa6adc8);
            p.faint = hex(0x6c7086);
            apply_signature_rail_and_accent(&mut p, 0x181828, 0xb4befe, 0x89b4fa);
            p
        }
        "nord" => {
            let mut p = dark_palette();
            p.bg = hex(0x20252e);
            p.bg2 = hex(0x242933);
            p.panel2 = hex(0x282e39);
            p.chat_bg = hex(0x2e3440);
            p.surface = hex(0x353c4a);
            p.surface2 = hex(0x3b4252);
            p.surface3 = hex(0x434c5e);
            p.glass = hexa(0x2e3440, 0.88);
            p.border = hexa(0xd8dee9, 0.12);
            p.line_soft = hexa(0xd8dee9, 0.07);
            p.border_strong = hexa(0xd8dee9, 0.24);
            p.composer_bg = hex(0x282e39);
            p.hover_subtle = hexa(0x88c0d0, 0.08);
            p.text = hex(0xeceff4);
            p.text2 = hex(0xd8dee9);
            p.muted = hex(0xa5b1c2);
            p.faint = hex(0x7b88a1);
            apply_signature_rail_and_accent(&mut p, 0x252d3a, 0x9ec5d6, 0x88c0d0);
            p
        }
        "emerald" => {
            let mut p = dark_palette();
            p.bg = hex(0x04120f);
            p.bg2 = hex(0x071a16);
            p.panel2 = hex(0x09211c);
            p.chat_bg = hex(0x081d18);
            p.surface = hex(0x0e2b24);
            p.surface2 = hex(0x143830);
            p.surface3 = hex(0x1c493f);
            p.glass = hexa(0x081d18, 0.88);
            p.border = hexa(0x6ee7b7, 0.13);
            p.line_soft = hexa(0x6ee7b7, 0.08);
            p.border_strong = hexa(0x6ee7b7, 0.24);
            p.composer_bg = hex(0x0b241e);
            p.pinned_bg = hexa(0x10b981, 0.12);
            p.hover_subtle = hexa(0x34d399, 0.08);
            p.text = hex(0xecfdf5);
            p.text2 = hex(0xc7ebd9);
            p.muted = hex(0x88baa5);
            p.faint = hex(0x5a8c78);
            apply_signature_rail_and_accent(&mut p, 0x07231c, 0x86efac, 0x10b981);
            p
        }
        "amethyst" => {
            let mut p = dark_palette();
            p.bg = hex(0x0d0817);
            p.bg2 = hex(0x120c20);
            p.panel2 = hex(0x171028);
            p.chat_bg = hex(0x140e23);
            p.surface = hex(0x1e1633);
            p.surface2 = hex(0x281e42);
            p.surface3 = hex(0x342855);
            p.glass = hexa(0x140e23, 0.88);
            p.border = hexa(0xd8b4fe, 0.13);
            p.line_soft = hexa(0xd8b4fe, 0.08);
            p.border_strong = hexa(0xd8b4fe, 0.25);
            p.composer_bg = hex(0x1a132c);
            p.pinned_bg = hexa(0xa855f7, 0.13);
            p.hover_subtle = hexa(0xc084fc, 0.08);
            p.text = hex(0xf5f0ff);
            p.text2 = hex(0xdccff5);
            p.muted = hex(0xa896c9);
            p.faint = hex(0x766599);
            apply_signature_rail_and_accent(&mut p, 0x19102e, 0xd8b4fe, 0xa855f7);
            p
        }
        _ => {
            if is_light_theme(theme) {
                light_palette()
            } else {
                dark_palette()
            }
        }
    }
}

/// Đồng bộ màu nền & chữ thanh tiêu đề Windows (Titlebar) theo đúng màu chủ đề hiện hành
/// qua DWM API (`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_CAPTION_COLOR`, `DWMWA_TEXT_COLOR`).
#[cfg(target_os = "windows")]
fn sync_windows_titlebar_theme(theme: &str, pal: Palette) {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *const core::ffi::c_void,
            cbattribute: u32,
        ) -> i32;
    }

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;

    #[inline]
    fn rgb_to_colorref(rgb: u32) -> u32 {
        let r = (rgb >> 16) & 0xff;
        let g = (rgb >> 8) & 0xff;
        let b = rgb & 0xff;
        r | (g << 8) | (b << 16)
    }

    let (cap_rgb, txt_rgb) = match theme.trim().to_ascii_lowercase().as_str() {
        "sakura" => (0xf7f0f5, 0x1f1224),
        "ocean" => (0x050e1a, 0xf0f7ff),
        "oled" => (0x000000, 0xffffff),
        "catppuccin" => (0x11111b, 0xcdd6f4),
        "nord" => (0x20252e, 0xeceff4),
        "emerald" => (0x04120f, 0xecfdf5),
        "amethyst" => (0x0d0817, 0xf5f0ff),
        _ => {
            if pal.is_dark {
                (0x070a10, 0xeef3fb)
            } else {
                (0xf3f6fb, 0x0f172a)
            }
        }
    };

    struct Ctx {
        pid: u32,
        dark: i32,
        caption: u32,
        text: u32,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &*(lparam as *const Ctx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == ctx.pid {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &ctx.dark as *const i32 as *const core::ffi::c_void,
                core::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                &ctx.caption as *const u32 as *const core::ffi::c_void,
                core::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TEXT_COLOR,
                &ctx.text as *const u32 as *const core::ffi::c_void,
                core::mem::size_of::<u32>() as u32,
            );
        }
        1
    }

    unsafe {
        let ctx = Ctx {
            pid: GetCurrentProcessId(),
            dark: if pal.is_dark { 1 } else { 0 },
            caption: rgb_to_colorref(cap_rgb),
            text: rgb_to_colorref(txt_rgb),
        };
        EnumWindows(Some(enum_cb), &ctx as *const Ctx as LPARAM);
    }
}

#[cfg(not(target_os = "windows"))]
fn sync_windows_titlebar_theme(_theme: &str, _pal: Palette) {}

/// Áp dụng ngay màu thanh tiêu đề Windows cho mọi cửa sổ đang hiển thị theo chủ đề `theme`.
pub fn refresh_windows_titlebar(theme: &str) {
    sync_windows_titlebar_theme(theme, palette(theme));
}

/// Đồng bộ chế độ sáng/tối của `gpui_component::Theme` khớp với `shell_settings.theme`.
///
/// An toàn để gọi nhiều lần: chỉ gọi `Theme::change` khi `mode` thực sự thay đổi
/// nhằm tránh làm mới cửa sổ thừa mỗi frame.
pub fn sync_gpui_component_theme(theme: &str, window: Option<&mut Window>, cx: &mut App) {
    if let Some(win) = window.as_deref() {
        sync_window_appearance(win.appearance());
    }
    let light = is_light_theme(theme);
    let target = if light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    let target_tag: u8 = match theme.trim().to_ascii_lowercase().as_str() {
        "ocean" => 3,
        "oled" => 4,
        "catppuccin" => 5,
        "nord" => 6,
        "emerald" => 7,
        "amethyst" => 8,
        "sakura" => 9,
        _ => if light { 2 } else { 1 },
    };
    let mode_changed = cx
        .try_global::<Theme>()
        .map(|t| t.mode != target)
        .unwrap_or(true);
    if mode_changed {
        Theme::change(target, window, cx);
    }
    let active_font = current_ui_font_family();
    let active_primary = ACTIVE_PRIMARY_RGB.load(Ordering::Relaxed);
    if cx.has_global::<Theme>()
        && (mode_changed
            || SYNCED_THEME_STATE.load(Ordering::Relaxed) != target_tag
            || SYNCED_PRIMARY_RGB.load(Ordering::Relaxed) != active_primary
            || Theme::global(cx).font_family.as_ref() != active_font
            || Theme::global(cx).font_size != super::zoom::px(16.0))
    {
        let pal = palette(theme);
        Theme::update(cx, |th| {
            th.font_family = active_font.into();
            th.font_size = super::zoom::px(16.0);
            th.mono_font_size = super::zoom::px(13.0);
            apply_component_palette(th, pal);
        });
        sync_windows_titlebar_theme(theme, pal);
        SYNCED_THEME_STATE.store(target_tag, Ordering::Relaxed);
        SYNCED_PRIMARY_RGB.store(active_primary, Ordering::Relaxed);
    }
}

fn apply_component_palette(th: &mut Theme, pal: Palette) {
    let c = &mut th.colors;
    c.background = pal.bg;
    c.foreground = pal.text;
    c.border = pal.border;
    c.input = pal.border_strong;
    c.ring = pal.accent;
    c.caret = pal.accent_fg;
    c.selection = pal.accent_soft;
    c.accent = pal.surface3;
    c.accent_foreground = pal.text;
    c.muted = pal.surface2;
    c.muted_foreground = pal.muted;
    c.popover = pal.surface;
    c.popover_foreground = pal.text;
    c.primary = pal.accent;
    c.primary_hover = pal.accent2;
    c.primary_active = pal.accent;
    c.primary_foreground = pal.accent_ink;
    c.secondary = pal.surface2;
    c.secondary_hover = pal.surface3;
    c.secondary_active = pal.surface3;
    c.secondary_foreground = pal.text2;
    c.danger = pal.danger;
    c.danger_hover = pal.danger;
    c.danger_active = pal.danger;
    c.danger_foreground = hex(0xffffff);
    c.link = pal.accent_fg;
    c.link_hover = pal.accent2;
    c.link_active = pal.accent;
    c.list = pal.bg2;
    c.list_hover = pal.hover_subtle;
    c.list_active = pal.accent_soft;
    c.list_active_border = pal.accent;
    c.sidebar = pal.bg2;
    c.sidebar_foreground = pal.text;
    c.sidebar_border = pal.border;
    c.sidebar_accent = pal.surface2;
    c.sidebar_accent_foreground = pal.text;
    c.scrollbar = gpui::transparent_black();
    c.scrollbar_thumb = if pal.is_dark {
        hexa(0x94a3b8, 0.28)
    } else {
        hexa(0x0f172a, 0.22)
    };
    c.scrollbar_thumb_hover = if pal.is_dark {
        hexa(0xb8c5d9, 0.44)
    } else {
        hexa(0x0f172a, 0.38)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_switches_dark_and_light() {
        let d = palette("dark");
        let l = palette("light");
        assert!(d.is_dark);
        assert!(!l.is_dark);
        assert_ne!(d.bg, l.bg);
        assert_ne!(d.chat_bg, l.chat_bg);
        assert_ne!(d.mine, l.mine);
    }

    #[test]
    fn hex_and_hexa_preserve_alpha() {
        let opaque = hex(0x0b7cff);
        assert!((opaque.a - 1.0).abs() < 1e-4);
        let soft = hexa(0x0b7cff, 0.16);
        assert!((soft.a - 0.16).abs() < 1e-4);
    }

    #[test]
    fn system_theme_follows_window_appearance() {
        sync_window_appearance(WindowAppearance::Light);
        assert!(is_light_theme("system"));
        assert!(!palette("system").is_dark);

        sync_window_appearance(WindowAppearance::Dark);
        assert!(!is_light_theme("system"));
        assert!(palette("system").is_dark);
    }

    #[test]
    fn bundled_ui_fonts_are_valid_ttf_faces() {
        set_ui_font_pref("system");
        assert_eq!(current_ui_font_family(), NATIVE_UI_FONT_FAMILY);
        set_ui_font_pref("inter");
        assert_eq!(current_ui_font_family(), "Inter");
        set_ui_font_pref("be_vietnam_pro");
        assert_eq!(current_ui_font_family(), "Be Vietnam Pro");
        set_ui_font_pref("system");
        let fonts = bundled_ui_fonts();
        assert_eq!(fonts.len(), 8);
        for data in fonts {
            assert!(data.len() > 32_768);
            assert!(data.starts_with(&[0x00, 0x01, 0x00, 0x00]));
        }
    }

    #[test]
    fn primary_color_contrast_ink_switches_for_bright_and_dark_hues() {
        assert_eq!(parse_hex_rgb("#0b7cff"), Some(0x0b7cff));
        assert_eq!(parse_hex_rgb("eab308"), Some(0xeab308));
        assert_eq!(parse_hex_rgb("#fff"), Some(0xffffff));
        assert_eq!(parse_hex_rgb("xyz"), None);

        // Màu đậm dùng chữ/icon trắng; màu sáng (kể cả Cam năng động #f97316) dùng mực tối đối lập.
        assert_eq!(contrast_ink_rgb(0x0b7cff), 0xffffff);
        assert_eq!(contrast_ink_rgb(0x8b5cf6), 0xffffff);
        assert_eq!(contrast_ink_rgb(0xe11d48), 0xffffff);
        assert_eq!(contrast_ink_rgb(0xf97316), 0x0b1220);
        assert_eq!(contrast_ink_rgb(0x10b981), 0x0b1220);
        assert_eq!(contrast_ink_rgb(0xeab308), 0x0b1220);
        assert_eq!(contrast_ink_rgb(0x06b6d4), 0x0b1220);
        assert_eq!(contrast_ink_rgb(0xffffff), 0x0b1220);

        // Chặn chuỗi hex giả dạng có dấu `+` hoặc nhiều `#`.
        assert_eq!(parse_hex_rgb("#+12345"), None);
        assert_eq!(parse_hex_rgb("###0b7cff"), None);
        assert_eq!(parse_hex_rgb("+00000"), None);

        // NaN / Inf không làm lệch màu hoặc panic.
        assert_eq!(hsv_to_rgb(f32::NAN, f32::INFINITY, f32::NEG_INFINITY), 0x000000);
        assert_eq!(mix_rgb(0x112233, 0xaabbcc, f32::NAN), 0x112233);

        // Mọi preset màu chủ đạo phải có tỉ lệ tương phản >= 3.5:1 với contrast_ink_rgb.
        for (hex_str, _, _) in PRIMARY_PRESETS {
            let bg = parse_hex_rgb(hex_str).expect("valid preset");
            let ink = contrast_ink_rgb(bg);
            let l1 = relative_luminance(bg);
            let l2 = relative_luminance(ink);
            let ratio = (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05);
            assert!(ratio >= 3.5, "preset {hex_str} contrast ratio too low: {ratio:.2}");
        }

        // Chữ accent trên nền tối luôn đủ sáng, trên nền sáng luôn đủ đậm.
        assert!(relative_luminance(readable_accent_fg_rgb(0x1e3a8a, true)) >= 0.34);
        assert!(relative_luminance(readable_accent_fg_rgb(0xeab308, false)) <= 0.22);

        // Chuyển đổi RGB <-> HSV khứ hồi chính xác.
        for sample in [0x0b7cff, 0x10b981, 0xeab308, 0xe11d48, 0x8b5cf6, 0x06b6d4] {
            let (h, s, v) = rgb_to_hsv(sample);
            let back = hsv_to_rgb(h, s, v);
            let dr = (((sample >> 16) & 0xff) as i32 - ((back >> 16) & 0xff) as i32).abs();
            let dg = (((sample >> 8) & 0xff) as i32 - ((back >> 8) & 0xff) as i32).abs();
            let db = ((sample & 0xff) as i32 - (back & 0xff) as i32).abs();
            assert!(dr <= 1 && dg <= 1 && db <= 1, "hsv roundtrip mismatch: {sample:#08x} vs {back:#08x}");
        }
    }
}
