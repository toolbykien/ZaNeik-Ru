use super::*;
use super::social::{is_internal_test_pack, sanitize_pack_url};

/// Chi tiết 1 bộ sticker chưa có trong catalog phổ biến (chữa tên `"Bộ {id}"` & cover rỗng).
pub async fn sticker_pack_detail(cat_id: i64) -> Option<StickerPack> {
    let v = core().sticker_pack_detail(cat_id).await.ok()?;
    let obj = v.get("cate").or_else(|| v.get("category")).unwrap_or(&v);
    let name = str_of(obj, "name").trim().to_string();
    let cover = sanitize_pack_url(&str_of(obj, "thumbImg"));
    let icon = sanitize_pack_url(&str_of(obj, "iconUrl"));
    if name.is_empty() && cover.is_empty() && icon.is_empty() {
        return None;
    }
    Some(StickerPack {
        id: cat_id,
        name: if name.is_empty() { format!("Bộ {cat_id}") } else { name },
        icon,
        cover,
        price: num_of(obj, "price"),
        total: num_of(obj, "totalImage"),
    })
}

pub async fn sync_personalized_pack(cat_id: i64, add: bool) -> Result<(), String> {
    core()
        .update_personalized_stickers(cat_id, add)
        .await
        .map(|_| ())
}

pub async fn sync_personalized_order(cat_ids: Vec<i64>) -> Result<(), String> {
    core()
        .set_personalized_stickers_order(&cat_ids)
        .await
        .map(|_| ())
}

/// Kho sticker (có cache 1 ngày trong data dir). Giữ nguyên thứ tự kho Zalo;
/// encode dấu cách URL, ưu tiên `thumbImg` (`cover`), bỏ các bộ test nội bộ Zalo.
pub async fn sticker_store() -> Vec<StickerPack> {
    let Ok(v) = core().sticker_store().await else {
        return Vec::new();
    };
    arr_of(&v, "packs")
        .iter()
        .filter_map(|p| {
            let id = num_of(p, "id");
            if id <= 0 {
                return None;
            }
            let name = str_of(p, "name").trim().to_string();
            if is_internal_test_pack(&name) {
                return None;
            }
            let cover = sanitize_pack_url(&str_of(p, "cover"));
            let icon = sanitize_pack_url(&str_of(p, "icon"));
            Some(StickerPack {
                id,
                name: if name.is_empty() { format!("Bộ {id}") } else { name },
                icon: if icon.is_empty() { cover.clone() } else { icon },
                cover,
                price: num_of(p, "price"),
                total: num_of(p, "total"),
            })
        })
        .collect()
}

pub(super) trait StrNonEmpty {
    fn non_empty(self) -> Option<String>;
}
impl StrNonEmpty for String {
    fn non_empty(self) -> Option<String> {
        let t = self.trim();
        if t.is_empty() { None } else { Some(t.to_string()) }
    }
}

pub(super) fn parse_gif_items(v: &Value) -> Vec<GifItem> {
    let list = v
        .as_array()
        .cloned()
        .or_else(|| v.get("data_list").and_then(|x| x.as_array()).cloned())
        .or_else(|| v.pointer("/data/data_list").and_then(|x| x.as_array()).cloned())
        .or_else(|| v.get("items").and_then(|x| x.as_array()).cloned())
        .or_else(|| v.get("gifs").and_then(|x| x.as_array()).cloned())
        .or_else(|| v.get("data").and_then(|x| x.as_array()).cloned())
        .or_else(|| v.pointer("/data/items").and_then(|x| x.as_array()).cloned())
        .unwrap_or_default();
    let mut out = Vec::new();
    for (idx, it) in list.iter().enumerate() {
        let url = str_of(it, "gifUrl")
            .non_empty()
            .or_else(|| str_of(it, "gif_url").non_empty())
            .or_else(|| str_of(it, "url").non_empty())
            .or_else(|| str_of(it, "href").non_empty())
            .or_else(|| {
                it.pointer("/original/url")
                    .or_else(|| it.pointer("/hd/url"))
                    .or_else(|| it.pointer("/normal/url"))
                    .or_else(|| it.pointer("/images/original/url"))
                    .or_else(|| it.pointer("/images/fixed_width/url"))
                    .or_else(|| it.pointer("/images/downsized/url"))
                    .or_else(|| it.pointer("/media_formats/gif/url"))
                    .and_then(|x| x.as_str())
                    .map(String::from)
            })
            .unwrap_or_default();
        let preview = str_of(it, "thumbUrl")
            .non_empty()
            .or_else(|| str_of(it, "thumb_url").non_empty())
            .or_else(|| str_of(it, "preview_url").non_empty())
            .or_else(|| str_of(it, "thumb").non_empty())
            .or_else(|| str_of(it, "preview").non_empty())
            .or_else(|| {
                it.pointer("/normal/url")
                    .or_else(|| it.pointer("/small/url"))
                    .or_else(|| it.pointer("/preview/url"))
                    .or_else(|| it.pointer("/original/url"))
                    .or_else(|| it.pointer("/images/fixed_width_small/url"))
                    .or_else(|| it.pointer("/images/fixed_height_small/url"))
                    .or_else(|| it.pointer("/images/fixed_width/url"))
                    .or_else(|| it.pointer("/media_formats/tinygif/url"))
                    .and_then(|x| x.as_str())
                    .map(String::from)
            })
            .unwrap_or_else(|| url.clone());
        let url = sanitize_pack_url(&url);
        let preview = sanitize_pack_url(&preview);
        if url.is_empty() {
            continue;
        }
        let id = str_of(it, "id")
            .non_empty()
            .unwrap_or_else(|| format!("gif-{idx}"));
        let width = num_of(it, "width")
            .max(it.pointer("/original/width").and_then(|x| x.as_i64()).unwrap_or(0))
            .max(it.pointer("/normal/width").and_then(|x| x.as_i64()).unwrap_or(0))
            .max(
                it.pointer("/images/fixed_width/width")
                    .and_then(|x| x.as_str().and_then(|s| s.parse().ok()).or_else(|| x.as_i64()))
                    .unwrap_or(0),
            );
        let height = num_of(it, "height")
            .max(it.pointer("/original/height").and_then(|x| x.as_i64()).unwrap_or(0))
            .max(it.pointer("/normal/height").and_then(|x| x.as_i64()).unwrap_or(0))
            .max(
                it.pointer("/images/fixed_width/height")
                    .and_then(|x| x.as_str().and_then(|s| s.parse().ok()).or_else(|| x.as_i64()))
                    .unwrap_or(0),
            );
        let width = if width > 0 { width } else { 240 };
        let height = if height > 0 { height } else { 180 };
        let title = str_of(it, "title");
        out.push(GifItem {
            id,
            url,
            preview,
            width,
            height,
            title,
        });
    }
    out
}

pub async fn gif_trending() -> Result<Vec<GifItem>, String> {
    let v = core().gif_trending(0, 36).await?;
    Ok(parse_gif_items(&v))
}

pub async fn gif_search(query: &str) -> Result<Vec<GifItem>, String> {
    if query.trim().is_empty() {
        return gif_trending().await;
    }
    let v = core().gif_search(query, 0, 36).await?;
    Ok(parse_gif_items(&v))
}

pub async fn send_gif(tid: &str, gif: &GifItem) -> Result<(), String> {
    invalidate_thread_msg_cache(tid);
    core()
        .send_gif(tid, &gif.url, &gif.preview, gif.width, gif.height)
        .await
        .map(|_| ())
}

/// Tên hiển thị của 1 bộ: ưu tiên bộ đã tải, rồi kho, cuối `Bộ {id}`.
pub fn pack_display_name(id: i64, mine: &[StickerPack], store: &[StickerPack]) -> String {
    if let Some(p) = mine.iter().find(|p| p.id == id) {
        if !p.name.trim().is_empty() {
            return p.name.clone();
        }
    }
    if let Some(p) = store.iter().find(|p| p.id == id) {
        if !p.name.trim().is_empty() {
            return p.name.clone();
        }
    }
    format!("Bộ {id}")
}

/// Nhóm kết quả tìm kiếm theo bộ: thứ tự bộ theo lần đầu gặp, sticker trong
/// bộ không trùng id. Trả `(cat_id, hits)`; caller tự gắn tên/hiển thị.
pub fn group_hits_by_pack(hits: &[StickerHit]) -> Vec<(i64, Vec<StickerHit>)> {
    let mut out: Vec<(i64, Vec<StickerHit>)> = Vec::new();
    for h in hits {
        if h.id <= 0 {
            continue;
        }
        let Some(group) = out.iter_mut().find(|(cat, _)| *cat == h.cat_id) else {
            out.push((h.cat_id, vec![h.clone()]));
            continue;
        };
        if !group.1.iter().any(|x| x.id == h.id) {
            group.1.push(h.clone());
        }
    }
    out
}

/// 1 emoji trong map Zalo: mã, background-position và **chỉ số gốc trong map**
/// (1-based) — bảng nhóm emoji của Zalo đánh theo chỉ số gốc, không phải vị
/// trí sau khi lọc.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct EmojiEntry {
    pub code: String,
    pub pos: String,
    #[serde(default)]
    pub index: usize,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct EmojiPack {
    pub sprite: String,
    /// (code, background-position, index gốc) giữ đúng thứ tự Zalo.
    pub entries: Vec<EmojiEntry>,
    /// `background-size` suy từ lưới map (vd "5100% auto") — đi kèm asset để
    /// ô emoji không bị kéo giãn khi asset khác kích thước gốc.
    pub bg_size: String,
}

#[derive(Clone, PartialEq, Debug)]
pub enum EmojiPart {
    Text(String),
    Emoji { pos: String },
}

#[derive(Clone, Debug)]
pub(super) struct EmojiSpriteMeta {
    path: std::path::PathBuf,
    mime: &'static str,
    cols: u32,
    rows: u32,
}

pub(super) const EMOJI_CELLS_MAX: usize = 128;
pub(super) const EMOJI_SHEET_IDLE_SECS: u64 = 15;

pub(super) struct EmojiCellCache {
    map: HashMap<(u32, u32), Vec<u8>>,
    order: VecDeque<(u32, u32)>,
}

impl EmojiCellCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, key: &(u32, u32)) -> Option<&Vec<u8>> {
        self.map.get(key)
    }

    pub(super) fn insert(&mut self, key: (u32, u32), bytes: Vec<u8>) {
        if self.map.contains_key(&key) {
            self.map.insert(key, bytes);
            return;
        }
        while self.map.len() >= EMOJI_CELLS_MAX {
            let Some(oldest) = self.order.pop_front() else {
                self.map.clear();
                break;
            };
            self.map.remove(&oldest);
        }
        self.order.push_back(key);
        self.map.insert(key, bytes);
    }

    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.map.len()
    }
}

pub(super) struct EmojiSheetSlot {
    pub(super) sheet: Option<image::DynamicImage>,
    last_used: std::time::Instant,
    reaper_active: bool,
}

pub(super) static EMOJI_PACK: OnceLock<EmojiPack> = OnceLock::new();
pub(super) static EMOJI_MAP: OnceLock<HashMap<String, String>> = OnceLock::new();
pub(super) static EMOJI_SPRITE_META: OnceLock<EmojiSpriteMeta> = OnceLock::new();
pub(super) static EMOJI_SHEET: OnceLock<Mutex<EmojiSheetSlot>> = OnceLock::new();
pub(super) static EMOJI_CELLS: OnceLock<Mutex<EmojiCellCache>> = OnceLock::new();
pub(super) static ZASSET_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn emoji_sheet_slot() -> &'static Mutex<EmojiSheetSlot> {
    EMOJI_SHEET.get_or_init(|| {
        Mutex::new(EmojiSheetSlot {
            sheet: None,
            last_used: std::time::Instant::now(),
            reaper_active: false,
        })
    })
}

pub(super) fn emoji_cells_cache() -> &'static Mutex<EmojiCellCache> {
    EMOJI_CELLS.get_or_init(|| Mutex::new(EmojiCellCache::new()))
}

pub(super) fn drop_emoji_sheet() {
    if let Ok(mut slot) = emoji_sheet_slot().lock() {
        slot.sheet = None;
    }
}

pub(super) fn spawn_emoji_sheet_reaper() {
    let spawned = std::thread::Builder::new()
        .name("emoji-sheet-reaper".to_string())
        .spawn(|| {
            let idle_limit = std::time::Duration::from_secs(EMOJI_SHEET_IDLE_SECS);
            loop {
                let sleep_for = {
                    let Ok(mut slot) = emoji_sheet_slot().lock() else {
                        return;
                    };
                    if slot.sheet.is_none() {
                        slot.reaper_active = false;
                        return;
                    }
                    let elapsed = slot.last_used.elapsed();
                    if elapsed >= idle_limit {
                        slot.sheet = None;
                        slot.reaper_active = false;
                        return;
                    }
                    idle_limit - elapsed
                };
                std::thread::sleep(sleep_for);
            }
        });
    if spawned.is_err() {
        if let Ok(mut slot) = emoji_sheet_slot().lock() {
            slot.reaper_active = false;
        }
    }
}

pub(super) fn ecell_disk_path(col: u32, row: u32) -> Option<std::path::PathBuf> {
    thumbs_dir().map(|d| d.join("ecell").join(format!("{col}_{row}.png")))
}

pub(super) fn write_ecell_atomic(path: &std::path::Path, bytes: &[u8]) {
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".ecell.{}.{}.tmp",
        std::process::id(),
        seq
    ));
    if std::fs::write(&tmp, bytes).is_ok() {
        if std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// Kích hoạt cơ chế phục vụ tài nguyên ảnh nội bộ (`/zasset/...`)
/// để tránh tạo chuỗi `data:image/png;base64,...` cỡ lớn trong bộ nhớ.
pub fn enable_zasset_protocol() {
    ZASSET_ENABLED.store(true, std::sync::atomic::Ordering::Release);
}

pub fn zasset_enabled() -> bool {
    ZASSET_ENABLED.load(std::sync::atomic::Ordering::Acquire)
}

/// Đọc trực tiếp sprite emoji từ đĩa theo yêu cầu (không ghim 1.6 MB cố định trong RAM).
pub fn emoji_sprite_bytes() -> Option<(&'static str, Vec<u8>)> {
    let meta = EMOJI_SPRITE_META.get()?;
    let bytes = std::fs::read(&meta.path).ok()?;
    (!bytes.is_empty()).then_some((meta.mime, bytes))
}

/// Giải mã chuỗi `pos` dạng CSS phần trăm (`"12.00% 45.00%"`) thành `(col, row)` trên
/// lưới `EMOJI_SPRITE_META` và trả byte PNG 64×64 của ô emoji (dùng trực tiếp cho GPUI).
pub fn emoji_cell_png_for_pos(pos: &str) -> Option<Vec<u8>> {
    let meta = EMOJI_SPRITE_META.get()?;
    if meta.cols == 0 || meta.rows == 0 {
        return None;
    }
    let (xp, yp) = parse_pos_pct(pos)?;
    let col = ((xp / 100.0) * (meta.cols.saturating_sub(1) as f64))
        .round()
        .clamp(0.0, meta.cols.saturating_sub(1) as f64) as u32;
    let row = ((yp / 100.0) * (meta.rows.saturating_sub(1) as f64))
        .round()
        .clamp(0.0, meta.rows.saturating_sub(1) as f64) as u32;
    emoji_cell_png(col, row)
}

/// URL ảnh PNG 64×64 của từng ô emoji đơn lẻ (`/zasset/ecell/<col>_<row>.png`),
/// giúp cắt sẵn ô ảnh nhỏ thay vì giải mã và co giãn lại toàn bộ tấm
/// sprite 3264×2624 ở nhiều kích thước khác nhau (15px reaction vs 18-20px text).
pub fn emoji_cell_url(pos: &str) -> Option<String> {
    if !zasset_enabled() {
        return None;
    }
    let meta = EMOJI_SPRITE_META.get()?;
    if meta.cols == 0 || meta.rows == 0 {
        return None;
    }
    let (xp, yp) = parse_pos_pct(pos)?;
    let col = ((xp / 100.0) * (meta.cols.saturating_sub(1) as f64))
        .round()
        .clamp(0.0, meta.cols.saturating_sub(1) as f64) as u32;
    let row = ((yp / 100.0) * (meta.rows.saturating_sub(1) as f64))
        .round()
        .clamp(0.0, meta.rows.saturating_sub(1) as f64) as u32;
    Some(format!("zasset://localhost/ecell/{col}_{row}.png"))
}

/// Cắt và cache PNG 64×64 của ô `(col, row)`:
/// 1) Ưu tiên LRU RAM nhỏ (tối đa 128 ô ≈ 300 KB).
/// 2) Kiểm tra cache đĩa `<data_dir>/thumbs/ecell/{col}_{row}.png` (không cần giải mã sprite 34 MB!).
/// 3) Nếu thiếu trên đĩa → giải mã tạm sprite gốc (tự giải phóng sau 15s không dùng), cắt ô, ghi nguyên tử xuống đĩa.
pub fn emoji_cell_png(col: u32, row: u32) -> Option<Vec<u8>> {
    let meta = EMOJI_SPRITE_META.get()?;
    if col >= meta.cols || row >= meta.rows || meta.cols == 0 || meta.rows == 0 {
        return None;
    }
    let cache = emoji_cells_cache();
    if let Ok(guard) = cache.lock() {
        if let Some(b) = guard.get(&(col, row)) {
            return Some(b.clone());
        }
    }
    let disk_path = ecell_disk_path(col, row);
    if let Some(ref p) = disk_path {
        if let Ok(bytes) = std::fs::read(p) {
            if !bytes.is_empty() {
                if let Ok(mut guard) = cache.lock() {
                    guard.insert((col, row), bytes.clone());
                }
                return Some(bytes);
            }
        }
    }
    let (bytes, should_spawn_reaper) = {
        let mut slot = emoji_sheet_slot().lock().ok()?;
        if slot.sheet.is_none() {
            let raw = std::fs::read(&meta.path).ok()?;
            let img = image::load_from_memory(&raw).ok()?;
            slot.sheet = Some(img);
        }
        slot.last_used = std::time::Instant::now();
        let mut spawn_reaper = false;
        if !slot.reaper_active {
            slot.reaper_active = true;
            spawn_reaper = true;
        }
        let encoded = slot.sheet.as_ref().and_then(|sheet| {
            let cw = sheet.width() / meta.cols;
            let ch = sheet.height() / meta.rows;
            if cw == 0 || ch == 0 {
                return None;
            }
            let sub = sheet.crop_imm(col * cw, row * ch, cw, ch);
            let mut buf = std::io::Cursor::new(Vec::new());
            sub.write_to(&mut buf, image::ImageFormat::Png).ok()?;
            Some(buf.into_inner())
        });
        (encoded, spawn_reaper)
    };
    if should_spawn_reaper {
        spawn_emoji_sheet_reaper();
    }
    let bytes = bytes?;
    if let Some(ref p) = disk_path {
        write_ecell_atomic(p, &bytes);
    }
    if let Ok(mut guard) = cache.lock() {
        guard.insert((col, row), bytes.clone());
    }
    Some(bytes)
}

pub fn thumbs_dir() -> Option<std::path::PathBuf> {
    zalo_app::default_data_dir().ok().map(|d| d.join("thumbs"))
}

/// Lấy byte ảnh gốc tối ưu tốc độ (zero re-encode) từ cache đĩa hoặc tải qua `AppCore::photo_raw`.
/// Tham số `_width` giữ nguyên chữ ký tương thích; việc scale theo cỡ đích do `media_cache` thực hiện
/// 1 lượt duy nhất trong RAM (và giữ 100% độ phân giải gốc khi `width == 0`).
/// Đọc tức thì ảnh đã có sẵn trên đĩa (`thumbs/` hoặc `zasset://`) mà không gọi mạng.
pub fn photo_thumb_cached_bytes_sync(url: &str) -> Option<Vec<u8>> {
    let url = url.trim();
    if url.is_empty() || url.split('?').next().unwrap_or(url).ends_with("/default") {
        return None;
    }
    if let Some(name) = url
        .strip_prefix("zasset://localhost/thumb/")
        .or_else(|| url.strip_prefix("/zasset/thumb/"))
    {
        return thumbs_dir().and_then(|dir| std::fs::read(dir.join(name)).ok());
    }
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return None;
    }
    core().photo_raw_cached_sync(url)
}

pub async fn photo_thumb_bytes(url: &str, _width: u32) -> Option<Vec<u8>> {
    let url = url.trim();
    if url.is_empty() || url.split('?').next().unwrap_or(url).ends_with("/default") {
        return None;
    }
    if let Some(name) = url
        .strip_prefix("zasset://localhost/thumb/")
        .or_else(|| url.strip_prefix("/zasset/thumb/"))
    {
        if let Some(dir) = thumbs_dir() {
            return tokio::fs::read(dir.join(name)).await.ok();
        }
        return None;
    }
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return None;
    }
    core().photo_raw(url).await.ok()
}

pub(super) fn send2me_id_cache() -> &'static Mutex<Option<(u64, Option<String>)>> {
    static CACHE: OnceLock<Mutex<Option<(u64, Option<String>)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub(super) fn cache_send2me_id(id: Option<String>) {
    let gen = current_session_gen();
    if let Ok(mut g) = send2me_id_cache().lock() {
        *g = Some((gen, id));
    }
}

/// Đọc nhanh `send2me_id` từ RAM cache (0ms, không bao giờ khoá SQLite trên luồng UI GPUI).
/// Nếu cache lạnh thì khởi chạy warm-up 1 lần ở nền cho các lần gọi kế tiếp.
pub fn send2me_id() -> Option<String> {
    let gen = current_session_gen();
    if let Ok(g) = send2me_id_cache().lock() {
        if let Some((cached_gen, ref val)) = *g {
            if cached_gen == gen {
                return val.clone();
            }
        }
    }
    crate::app::tokio_rt().spawn_blocking(move || {
        if current_session_gen() != gen {
            return;
        }
        let resolved = core().send2me_id();
        if current_session_gen() == gen {
            if let Ok(mut g) = send2me_id_cache().lock() {
                *g = Some((gen, resolved));
            }
        }
    });
    None
}

pub(super) fn sprite_candidates() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        out.push(cwd.join("ui/assets/emoji-sprite.webp"));
        out.push(cwd.join("ui/assets/emoji-sprite.png"));
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent();
        let mut depth = 0;
        while let Some(d) = dir {
            out.push(d.join("ui/assets/emoji-sprite.webp"));
            out.push(d.join("ui/assets/emoji-sprite.png"));
            dir = d.parent();
            depth += 1;
            if depth >= 8 {
                break;
            }
        }
    }
    out.push(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui/assets/emoji-sprite.webp"),
    );
    out.push(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui/assets/emoji-sprite.png"),
    );
    if let Ok(d) = zalo_app::default_data_dir() {
        out.push(d.join("emoji-sprite.png"));
        out.push(d.join("emoji-sprite.webp"));
    }
    out
}

pub(super) fn data_uri(bytes: &[u8], mime: &str) -> String {
    let mut out = format!("data:{mime};base64,");
    base64::engine::general_purpose::STANDARD.encode_string(bytes, &mut out);
    out
}

/// Kích thước ảnh đọc từ header (PNG IHDR / WebP VP8X-VP8-VP8L) — không cần
/// decoder. Dùng để chọn sprite độ phân giải đầy đủ: kho tài nguyên có cả `emoji-sprite.png`
/// (3264×2624, nét ở mọi density) và `emoji-sprite.webp` (683×549 — bản thu
/// nhỏ; kéo lên 1428px CSS bị mờ). Trả `None` khi không đọc được header.
pub fn image_dims(bytes: &[u8]) -> Option<(u32, u32)> {
    let png_sig: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() >= 24 && bytes[..8] == png_sig {
        let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return (w > 0 && h > 0).then_some((w, h));
    }
    // WebP: "RIFF" + len + "WEBP" + chunk.
    if bytes.len() >= 25 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let tag = &bytes[12..16];
        if tag == b"VP8X" && bytes.len() >= 30 {
            // Canvas w/h-1 lưu 24-bit LE tại offset 24.
            let u24 = |b: &[u8]| b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16;
            let w = u24(&bytes[24..27]) + 1;
            let h = u24(&bytes[27..30]) + 1;
            return (w > 0 && h > 0).then_some((w, h));
        }
        if tag == b"VP8 " && bytes.len() >= 30 {
            // frame tag 3B + sync 0x9D012A + w/h 16-bit LE (14 bit dùng).
            let sync: [u8; 3] = [0x9D, 0x01, 0x2A];
            if bytes[23..26] == sync {
                let w = u16::from_le_bytes(bytes[26..28].try_into().ok()?) & 0x3FFF;
                let h = u16::from_le_bytes(bytes[28..30].try_into().ok()?) & 0x3FFF;
                return (w > 0 && h > 0).then_some((w as u32, h as u32));
            }
        }
        if tag == b"VP8L" && bytes.len() >= 25 && bytes[20] == 0x2F {
            let b = [
                bytes[21], bytes[22], bytes[23], bytes[24],
            ];
            let w = 1 + (b[0] as u32 | ((b[1] as u32 & 0x3F) << 8));
            let h = 1 + ((b[1] as u32 >> 6) | (b[2] as u32) << 2 | ((b[3] as u32 & 0x0F) << 10));
            return (w > 0 && h > 0).then_some((w, h));
        }
    }
    None
}

/// Chọn sprite có ĐỘ PHÂN GIẢI CAO NHẤT trong các ứng viên (path + bytes):
/// bản 683×549 kéo lên lưới 28px×51 cột (≈1428px CSS, ×2 trên HiDPI) bị mờ;
/// bản 3264×2624 xuống scale → sắc nét ở mọi display density hiện hành.
/// Không đọc được dims ở bản nào → dùng bản đọc được đầu tiên.
pub fn pick_sprite_asset(candidates: &[(String, Vec<u8>)]) -> Option<(usize, String, (u32, u32))> {
    let mut best: Option<(usize, String, (u32, u32), u64)> = None;
    let mut first_readable: Option<(usize, String)> = None;
    for (i, (mime, bytes)) in candidates.iter().enumerate() {
        if first_readable.is_none() && !bytes.is_empty() {
            first_readable = Some((i, mime.clone()));
        }
        if let Some(dims) = image_dims(bytes) {
            let area = dims.0 as u64 * dims.1 as u64;
            if best.as_ref().map(|(_, _, _, a)| area > *a).unwrap_or(true) {
                best = Some((i, mime.clone(), dims, area));
            }
        }
    }
    match best {
        Some((i, mime, dims, _)) => Some((i, mime, dims)),
        None => first_readable.map(|(i, mime)| (i, mime, (0, 0))),
    }
}

/// Bước % nhỏ nhất giữa các toạ độ trong map (định dạng `82.00% 17.50%`,
/// tương thích cả dạng số thuần).
pub(super) fn parse_pos_pct(raw: &str) -> Option<(f64, f64)> {
    let norm = raw.trim();
    if norm.is_empty() {
        return None;
    }
    if let Some(v) = norm.split_once('%') {
        let x: f64 = v.0.trim().parse().ok()?;
        let rest = v.1.trim_start();
        let y: f64 = rest.trim_end_matches('%').trim().parse().ok()?;
        return Some((x, y));
    }
    let (x, y) = norm.split_once([' ', '\t'])?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Lưới sprite suy từ map (51×41 cho sprite Zalo hiện hành): vị trí dạng
/// `%` là `100·col/(cols−1)` → bước nhỏ nhất d cho `cols = 100/d + 1`.
/// Fallback (51, 41) khi map trống/không đọc được bước.
pub fn sprite_grid(entries: &[EmojiEntry]) -> (usize, usize) {
    let mut xs: Vec<f64> = Vec::new();
    let mut ys: Vec<f64> = Vec::new();
    for e in entries {
        if let Some((x, y)) = parse_pos_pct(&e.pos) {
            xs.push(x);
            ys.push(y);
        }
    }
    let axis = |mut vals: Vec<f64>, fallback: usize| -> usize {
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        vals.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        let step = vals
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|d| *d > 0.01)
            .fold(f64::INFINITY, f64::min);
        if !step.is_finite() {
            return fallback;
        }
        (100.0 / step).round().clamp(1.0, 512.0) as usize + 1
    };
    (axis(xs, 51), axis(ys, 41))
}

/// `background-size` cho sprite theo số cột của map: với lưới `cols` cột,
/// `100·cols%` (auto height) đặt đúng 1 ô emoji mỗi bước `%`
/// (51 cột → `"5100% auto"`).
pub fn sprite_bg_size(cols: usize) -> String {
    if cols <= 1 {
        return "5100% auto".to_string();
    }
    format!("{}% auto", 100 * cols)
}

/// Nạp sprite + map emoji Zalo. Cache vĩnh viễn trong process; request đồng
/// thời gộp qua lock (không fetch/đọc file 2 lần khi hai caller đua nhau).
pub async fn emoji_pack() -> EmojiPack {
    if let Some(p) = EMOJI_PACK.get() {
        return p.clone();
    }
    static EMOJI_INFLIGHT: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    let lock = EMOJI_INFLIGHT.get_or_init(|| tokio::sync::Mutex::new(()));
    let _guard = lock.lock().await;
    if let Some(p) = EMOJI_PACK.get() {
        return p.clone();
    }
    let mut entries: Vec<EmojiEntry> = Vec::new();
    if let Ok(v) = core().emoji_pack().await {
        let parsed = match v.get("map") {
            Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).ok(),
            Some(other) => Some(other.clone()),
            None => None,
        };
        if let Some(Value::Object(obj)) = parsed {
            for (i, (code, pos)) in obj.into_iter().enumerate() {
                if let Some(pos) = pos.as_str() {
                    entries.push(EmojiEntry {
                        code,
                        pos: pos.to_string(),
                        index: i + 1,
                    });
                }
            }
        }
    }
    // Đọc TẤT CẢ ứng viên rồi chọn bản phân giải cao nhất (png 3264×2624
    // thắng webp 683×549) — sprite mờ là do nhặt nhầm bản thu nhỏ.
    let mut cand_paths: Vec<std::path::PathBuf> = Vec::new();
    let mut candidates: Vec<(String, Vec<u8>)> = Vec::new();
    for path in sprite_candidates() {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let mime = if path.extension().and_then(|e| e.to_str()) == Some("webp") {
            "image/webp"
        } else {
            "image/png"
        };
        cand_paths.push(path);
        candidates.push((mime.to_string(), bytes));
    }
    let (sprite, bg_size) = match pick_sprite_asset(&candidates) {
        Some((i, mime, dims)) => {
            let bytes = &candidates[i].1;
            let (cols, rows) = sprite_grid(&entries);
            // Ô emoji phải vuông theo lưới map: w/cols ≈ h/rows. Sai lệch lớn
            // → asset không cùng lưới với map (đổi sprite/mapper lệch bản) —
            // vẫn dùng bg-size theo map (vị trí % quy chiếu theo map) nhưng
            // cảnh báo để dễ phát hiện asset/khoá map lệch nhau.
            if dims.0 > 0 && cols > 0 && rows > 0 {
                let cw = dims.0 as f64 / cols as f64;
                let ch = dims.1 as f64 / rows as f64;
                let drift = (cw - ch).abs() / cw.max(1.0);
                if drift > 0.15 {
                    eprintln!(
                        "[emoji] sprite {}x{} lệch lưới map {cols}×{rows} ({drift:.0}%)",
                        dims.0, dims.1
                    );
                }
            }
            let static_mime: &'static str = if mime == "image/webp" {
                "image/webp"
            } else {
                "image/png"
            };
            let _ = EMOJI_SPRITE_META.set(EmojiSpriteMeta {
                path: cand_paths[i].clone(),
                mime: static_mime,
                cols: cols as u32,
                rows: rows as u32,
            });
            // Giữ nguyên sprite gốc phân giải cao trên đĩa (3264×2624 = 64×64px/ô) và chỉ giải mã
            // tạm thời khi cắt ô chưa có trên cache đĩa `thumbs/ecell/` (tránh ghim 34.3 MB RGBA trong RAM).
            let sprite_url = if zasset_enabled() {
                "zasset://localhost/emoji".to_string()
            } else {
                data_uri(bytes, &mime)
            };
            (sprite_url, sprite_bg_size(cols))
        }
        None => (String::new(), sprite_bg_size(51)),
    };
    let pack = if sprite.is_empty() {
        EmojiPack {
            sprite,
            entries: Vec::new(),
            bg_size,
        }
    } else {
        EmojiPack {
            sprite,
            entries,
            bg_size,
        }
    };
    if !pack.entries.is_empty() {
        let mut map: HashMap<String, String> = HashMap::with_capacity(pack.entries.len() + 96);
        for e in &pack.entries {
            map.insert(e.code.clone(), e.pos.clone());
            // Bản không có variation selector `U+FE0F` để `❤️`, `✌️`, `☺️` luôn khớp sprite Zalo.
            if e.code.contains('\u{fe0f}') {
                let stripped = e.code.replace('\u{fe0f}', "");
                map.entry(stripped).or_insert_with(|| e.pos.clone());
            } else if !e.code.is_ascii() {
                map.entry(format!("{}\u{fe0f}", e.code))
                    .or_insert_with(|| e.pos.clone());
            }
        }
        for &(uni, zalo_code) in ZALO_NATIVE_SPRITES {
            if let Some(pos) = emoji_lookup(&map, zalo_code) {
                map.insert(uni.to_string(), pos.clone());
                if !uni.contains('\u{fe0f}') {
                    map.insert(format!("{uni}\u{fe0f}"), pos);
                }
            }
        }
        let _ = EMOJI_MAP.set(map);
        let _ = EMOJI_PACK.set(pack.clone());
    }
    pack
}

/// Ưu tiên bộ sprite emoticon bản địa của Zalo (hàng 82%–84%) cho các biểu cảm quen thuộc
/// để hiển thị đồng nhất theo bộ biểu cảm Zalo thay vì ký tự Unicode hệ thống.
pub(super) const ZALO_NATIVE_SPRITES: &[(&str, &str)] = &[
    ("😂", ":))"),
    ("😄", ":D"),
    ("🙂", ":)"),
    ("😆", ":>"),
    ("😉", ";-)"),
    ("😎", "B-)"),
    ("🤑", "$-)"),
    ("😭", ":-(("),
    ("😢", ":')"),
    ("🙁", ":("),
    ("😣", ":~"),
    ("😮", ":o"),
    ("😲", ";o"),
    ("😛", ":P"),
    ("😜", ";p"),
    ("😗", ":3"),
    ("😘", ":*"),
    ("😳", ":$"),
    ("😐", ":|"),
    ("😏", ":v"),
    ("😶", ":x"),
    ("😴", ":z"),
    ("😪", "|-)"),
    ("😋", ":b"),
    ("😬", ":!"),
    ("😤", ":q"),
    ("😖", ":t"),
    ("😓", ":l"),
    ("🤪", ":-r"),
    ("😒", ":-<"),
    ("😵", ":-f"),
    ("😡", ":-h"),
    ("😫", "&-("),
    ("😠", "p-("),
    ("😑", ":--|"),
    ("🤔", ";?"),
    ("😱", ";!"),
    ("😰", ";s"),
    ("🤐", ";x"),
    ("😕", ";-/"),
    ("🙄", "--b"),
    ("😅", ":wipe"),
    ("🤭", ":-dig"),
    ("❤", "/-heart"),
    ("❤️", "/-heart"),
    ("💔", "/-break"),
    ("😍", "/-showlove"),
    ("🥰", "/-loveu"),
    ("👍", "/-strong"),
    ("👎", "/-weak"),
    ("👌", "/-ok"),
    ("✌", "/-v"),
    ("✌️", "/-v"),
    ("🙏", "/-thanks"),
    ("👊", "/-punch"),
    ("🙅", "/-no"),
    ("🌹", "/-rose"),
    ("🥀", "/-fade"),
    ("🍺", "/-beer"),
    ("☕", "/-coffee"),
    ("🎂", "/-cake"),
    ("🎁", "/-bd"),
    ("💣", "/-bome"),
    ("💩", "/-shit"),
    ("🚩", "/-flag"),
    ("⚡", "/-li"),
    ("🤝", "/-share"),
    ("🙇", "_()_"),
    ("👋", ":-bye"),
    ("👏", ":handclap"),
];

pub(super) fn map_candidates() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        out.push(cwd.join("ui/assets/emoji-map.json"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            out.push(d.join("ui/assets/emoji-map.json"));
            if let Some(p) = d.parent() {
                out.push(p.join("share/zaneik/ui/assets/emoji-map.json"));
                out.push(p.join("ui/assets/emoji-map.json"));
            }
        }
    }
    out.push(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui/assets/emoji-map.json"));
    if let Ok(d) = zalo_app::default_data_dir() {
        out.push(d.join("emoji-map.json"));
    }
    out
}

pub fn emoji_loaded() -> bool {
    EMOJI_PACK.get().is_some()
}

/// Dữ liệu nguồn đồng bộ cho trình sinh font màu `sbix` `"Zalo Emoji"`:
/// trả `(đường_dẫn_sprite, cols, rows, vec<(codepoint_u32, col, row)>)` đã ưu tiên sẵn
/// toàn bộ `ZALO_NATIVE_SPRITES` (`:D`→😄, `:)`→🙂, `:))`→😂, `/-heart`→❤…).
pub fn zalo_emoji_font_source() -> Option<(std::path::PathBuf, u32, u32, Vec<(u32, u32, u32)>)> {
    let (sprite_path, cols, rows, owned_map) =
        if let (Some(meta), Some(map)) = (EMOJI_SPRITE_META.get(), EMOJI_MAP.get()) {
            (meta.path.clone(), meta.cols, meta.rows, map.clone())
        } else {
            let raw_map = map_candidates()
                .into_iter()
                .find_map(|p| std::fs::read_to_string(p).ok())?;
            let Value::Object(obj) = serde_json::from_str::<Value>(&raw_map).ok()? else {
                return None;
            };
            let mut entries = Vec::with_capacity(obj.len());
            let mut map: HashMap<String, String> = HashMap::with_capacity(obj.len() + 96);
            for (i, (code, pos)) in obj.into_iter().enumerate() {
                if let Some(pos_str) = pos.as_str() {
                    map.insert(code.clone(), pos_str.to_string());
                    if code.contains('\u{fe0f}') {
                        let stripped = code.replace('\u{fe0f}', "");
                        map.entry(stripped).or_insert_with(|| pos_str.to_string());
                    }
                    entries.push(EmojiEntry {
                        code,
                        pos: pos_str.to_string(),
                        index: i + 1,
                    });
                }
            }
            for &(uni, zalo_code) in ZALO_NATIVE_SPRITES {
                if let Some(pos) = emoji_lookup(&map, zalo_code) {
                    map.insert(uni.to_string(), pos.clone());
                    if !uni.contains('\u{fe0f}') {
                        map.insert(format!("{uni}\u{fe0f}"), pos);
                    }
                }
            }
            let mut cand_paths = Vec::new();
            let mut candidates = Vec::new();
            for path in sprite_candidates() {
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                let mime = if path.extension().and_then(|e| e.to_str()) == Some("webp") {
                    "image/webp"
                } else {
                    "image/png"
                };
                cand_paths.push(path);
                candidates.push((mime.to_string(), bytes));
            }
            let (best_i, _, _) = pick_sprite_asset(&candidates)?;
            let (cols, rows) = sprite_grid(&entries);
            (cand_paths[best_i].clone(), cols as u32, rows as u32, map)
        };

    if cols == 0 || rows == 0 {
        return None;
    }
    let mut by_cp: HashMap<u32, (u32, u32)> = HashMap::with_capacity(owned_map.len());
    for (key, pos) in &owned_map {
        let stripped = key.replace('\u{fe0f}', "");
        let mut chars = stripped.chars();
        let Some(ch) = chars.next() else {
            continue;
        };
        if chars.next().is_some() || ch.is_ascii() {
            continue;
        }
        let Some((xp, yp)) = parse_pos_pct(pos) else {
            continue;
        };
        let col = ((xp / 100.0) * (cols.saturating_sub(1) as f64))
            .round()
            .clamp(0.0, cols.saturating_sub(1) as f64) as u32;
        let row = ((yp / 100.0) * (rows.saturating_sub(1) as f64))
            .round()
            .clamp(0.0, rows.saturating_sub(1) as f64) as u32;
        by_cp.insert(ch as u32, (col, row));
    }
    let mut list: Vec<(u32, u32, u32)> = by_cp
        .into_iter()
        .map(|(cp, (c, r))| (cp, c, r))
        .collect();
    list.sort_unstable_by_key(|&(cp, _, _)| cp);
    Some((sprite_path, cols, rows, list))
}

/// Mã ẩn không hiển thị trong lưới emoji (bản legacy Zalo).
pub const EMOJI_HIDDEN: &[&str] = &[":-|", ":+", ";8", "/-jj", "/-JJ"];
/// Dải chỉ số (1-based) của nhóm mã chữ (alias) bị ẩn trong lưới.
pub const EMOJI_SKIP_RANGE: (usize, usize) = (87, 145);
/// Dừng duyệt map ở key thứ 1440 như bản legacy.
pub const EMOJI_MAX_INDEX: usize = 1440;

/// Nhóm hiển thị của một emoji theo **chỉ số gốc** trong map
/// (`EMOJI_CATS` của Zalo: 0, 86, 290, 437, 504, 561, 676, 854, 1124).
pub fn emoji_group_label(index: usize) -> &'static str {
    let cats: [(usize, &str); 9] = [
        (0, "Cảm xúc"),
        (86, "Con người"),
        (290, "Tự nhiên"),
        (437, "Đồ ăn"),
        (504, "Hoạt động"),
        (561, "Du lịch"),
        (676, "Đồ vật"),
        (854, "Biểu tượng"),
        (1124, "Quốc gia"),
    ];
    let mut label = cats[0].1;
    for (start, name) in cats {
        if index >= start {
            label = name;
        }
    }
    label
}

/// Danh sách emoji hiển thị theo đúng logic legacy Zalo: bỏ nhóm mã chữ
/// (chỉ số gốc 87..145) và mã ẩn, dừng ở key 1440. Không lọc theo query —
/// caller tự lọc khi đang tìm. Trả `(index, code, pos)` giữ thứ tự map.
pub fn zalo_emoji_rows(entries: &[EmojiEntry]) -> Vec<(usize, String, String)> {
    let (skip_lo, skip_hi) = EMOJI_SKIP_RANGE;
    let mut out = Vec::new();
    for e in entries {
        if e.index == 0 || e.index > EMOJI_MAX_INDEX {
            continue;
        }
        if e.index >= skip_lo && e.index <= skip_hi {
            continue;
        }
        if EMOJI_HIDDEN.contains(&e.code.as_str()) {
            continue;
        }
        if e.pos.trim().is_empty() {
            continue;
        }
        out.push((e.index, e.code.clone(), e.pos.clone()));
        if out.len() >= EMOJI_MAX_INDEX {
            break;
        }
    }
    out
}


/// CSS khai báo sprite một lần cho toàn app: ảnh + background-size suy từ
/// lưới map (51 cột → 5100%). Mọi chỗ dùng sprite đọc 2 biến này.
pub fn emoji_css(sprite: &str, bg_size: &str) -> String {
    let bg = if bg_size.trim().is_empty() {
        sprite_bg_size(51)
    } else {
        bg_size.to_string()
    };
    format!(":root{{--emoji-sprite:url(\"{sprite}\");--emoji-bg-size:{bg}}}")
}

/// Tra vị trí sprite cho 1 mã trong map. Map có thể lưu khoá kèm space cuối
/// (`":-(( "`) hoặc không (`":-(("`) — thử cả hai: khớp gốc, bản trim, rồi
/// trim + space. Giữ thuần để test không cần prime static.
pub fn emoji_lookup(map: &HashMap<String, String>, code: &str) -> Option<String> {
    if code.is_empty() {
        return None;
    }
    let trimmed = code.trim();
    let stripped = trimmed.replace('\u{fe0f}', "");
    let low = trimmed.to_ascii_lowercase();
    let hit = map
        .get(code)
        .or_else(|| map.get(trimmed))
        .or_else(|| map.get(&format!("{trimmed} ")))
        .or_else(|| map.get(&stripped))
        .or_else(|| map.get(&low));
    hit.map(|p| p.to_string()).filter(|p| !p.trim().is_empty())
}

/// Kiểm tra xem một tin nhắn có chỉ chứa 1..=3 emoji/emoticon (bỏ khoảng trắng) hay không
/// để bong bóng chat tự phóng to sắc nét (38px).
pub fn emoji_only_count(text: &str) -> Option<usize> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts = tokenize_emoji(trimmed);
    let mut count = 0usize;
    for part in parts {
        match part {
            EmojiPart::Emoji { .. } => count += 1,
            EmojiPart::Text(s) => {
                if s.chars().any(|c| !c.is_whitespace() && c != '\u{fe0f}') {
                    return None;
                }
            }
        }
    }
    (1..=3).contains(&count).then_some(count)
}

/// Vị trí sprite hiện hành của một mã emoji (map Zalo đã nạp). `None` khi
/// map chưa nạp/mã không có — caller fallback glyph unicode.
pub fn emoji_pos(code: &str) -> Option<String> {
    EMOJI_MAP.get().and_then(|m| emoji_lookup(m, code))
}

/// Ánh xạ ngược từ vị trí sprite (`"-256px -0px"`) sang ký tự Unicode emoji thật trong `emoji-map.json`
/// (Zalo lưu cả `:grinning:` và `"😀"` ở cùng tọa độ sprite → đổi toàn bộ 1.295 mã `:colon:` thành Unicode thật).
pub fn emoji_unicode_for_pos(pos: &str) -> Option<String> {
    let key = pos.trim();
    if key.is_empty() {
        return None;
    }
    let pack = EMOJI_PACK.get()?;
    pack.entries
        .iter()
        .find(|e| e.pos.trim() == key && !e.code.is_ascii())
        .map(|e| e.code.trim().to_string())
}

pub(super) fn is_emoji_sep_left(text: &str, i: usize, prev_was_emoji: bool) -> bool {
    if i == 0 || prev_was_emoji {
        return true;
    }
    text[..i]
        .chars()
        .next_back()
        .map(|c| c.is_whitespace() || !c.is_ascii())
        .unwrap_or(true)
}

pub(super) fn is_emoji_sep_right(text: &str, end: usize, map: &HashMap<String, String>) -> bool {
    if end >= text.len() {
        return true;
    }
    let rest = &text[end..];
    if let Some(ch) = rest.chars().next() {
        if ch.is_whitespace() || !ch.is_ascii() {
            return true;
        }
    }
    // Khớp liền kề 1 emoticon khác ngay phía sau (vd `":):D"`).
    let max_len = 16.min(rest.len());
    for len in (1..=max_len).rev() {
        if rest.is_char_boundary(len) && map.contains_key(&rest[..len]) {
            return true;
        }
    }
    false
}

/// Tách text thành đoạn thường và emoji theo map Zalo (khớp dài nhất trước,
/// kiểm tra ranh giới từ cho mã ASCII để `"12:30"`, `"http://..."`, `"foo:bar"` không bị biến thành `:3`/`:b`).
pub fn tokenize_emoji(text: &str) -> Vec<EmojiPart> {
    if EMOJI_PACK
        .get()
        .map(|p| p.sprite.is_empty())
        .unwrap_or(true)
    {
        return vec![EmojiPart::Text(text.to_string())];
    }
    let Some(map) = EMOJI_MAP.get() else {
        return vec![EmojiPart::Text(text.to_string())];
    };
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    let mut prev_was_emoji = false;
    while i < text.len() {
        let mut hit: Option<(&str, usize)> = None;
        let max_len = 16.min(text.len() - i);
        for len in (1..=max_len).rev() {
            if let Some(end) = text.get(i..i + len) {
                if text.is_char_boundary(i + len) && map.contains_key(end) {
                    if end.is_ascii()
                        && (!is_emoji_sep_left(text, i, prev_was_emoji)
                            || !is_emoji_sep_right(text, i + len, map))
                    {
                        continue;
                    }
                    hit = Some((end, len));
                    break;
                }
            }
        }
        match hit {
            Some((code, len)) => {
                if !buf.is_empty() {
                    out.push(EmojiPart::Text(std::mem::take(&mut buf)));
                }
                out.push(EmojiPart::Emoji {
                    pos: map.get(code).cloned().unwrap_or_default(),
                });
                i += len;
                prev_was_emoji = true;
            }
            None => {
                let ch = text[i..].chars().next().unwrap_or(' ');
                buf.push(ch);
                i += ch.len_utf8();
                prev_was_emoji = false;
            }
        }
    }
    if !buf.is_empty() {
        out.push(EmojiPart::Text(buf));
    }
    out
}

/// Tìm các khoảng byte `(range, sprite_pos)` của emoji/emoticon Zalo trong ô soạn tin để hiển thị
/// trực tiếp bằng ảnh sprite Zalo (`InlineToken`) ngay trong `Textarea`:
/// - Mã ASCII (`:v`, `:3`, `:D`, `:))`, `/-heart`, `<3`…): cần ranh giới trái hợp lệ (đầu chuỗi,
///   khoảng trắng, emoji liền trước), và đổi ngay khi
///   (a) ngay sau nó là khoảng trắng / xuống dòng, hoặc
///   (b) nó nằm cuối nội dung và **không còn mã nào dài hơn** bắt đầu bằng nó
///   (`:v`, `:D`, `<3` hiện icon ngay khi gõ xong; `:)` chờ để còn gõ tiếp thành `:))`).
///   Nhờ vậy `12:30` hay `https://zalo.me:8080` không bao giờ bị nhận nhầm.
/// - Emoji Unicode (chọn từ Emoji Picker hoặc dán vào): khớp ngay lập tức.
///
/// Chi phí `O(n)` cho văn bản thường: chỉ thử khớp tại vị trí có ký tự đầu trùng với ký tự đầu của
/// một mã trong bảng (chữ cái tiếng Việt có dấu không bao giờ rơi vào nhánh tra cứu nặng).
pub(super) fn build_emoji_starters(map: &HashMap<String, String>) -> std::collections::HashSet<char> {
    let mut starters: std::collections::HashSet<char> = map
        .keys()
        .filter_map(|k| k.trim().chars().next())
        .collect();
    starters.extend(crate::emoji_shortcode::emoticon_start_chars());
    starters
}

pub(super) fn find_composer_emoji_spans_inner(
    text: &str,
    map: &HashMap<String, String>,
    starters: &std::collections::HashSet<char>,
) -> Vec<(std::ops::Range<usize>, String)> {
    if text.is_empty() || map.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut prev_was_emoji = false;
    while i < text.len() {
        let first_ch = text[i..].chars().next().unwrap_or(' ');
        if first_ch.is_whitespace() || first_ch == '\u{fe0f}' || first_ch == '\u{200d}' {
            i += first_ch.len_utf8();
            prev_was_emoji = false;
            continue;
        }
        if !starters.contains(&first_ch) {
            i += first_ch.len_utf8();
            prev_was_emoji = false;
            continue;
        }
        let mut hit: Option<(usize, String)> = None;
        let max_len = 36.min(text.len() - i);
        for len in (1..=max_len).rev() {
            let end_idx = i + len;
            if !text.is_char_boundary(end_idx) {
                continue;
            }
            let slice = &text[i..end_idx];
            if slice.chars().next_back().is_some_and(char::is_whitespace) {
                continue;
            }
            // Không cắt đôi cụm grapheme có Variation Selector / ZWJ ở ngay phía sau.
            if text[end_idx..]
                .chars()
                .next()
                .is_some_and(|c| c == '\u{fe0f}' || c == '\u{200d}')
            {
                continue;
            }
            if slice.is_ascii() {
                if !is_emoji_sep_left(text, i, prev_was_emoji) {
                    continue;
                }
                let right_ok = match text[end_idx..].chars().next() {
                    Some(c) => c.is_whitespace(),
                    // Cuối nội dung: đổi ngay nếu không còn mã dài hơn bắt đầu bằng `slice`.
                    None => !map
                        .keys()
                        .any(|k| {
                            let kt = k.trim();
                            kt.len() > slice.len() && kt.starts_with(slice)
                        }),
                };
                if !right_ok {
                    continue;
                }
                let pos = emoji_lookup(map, slice).or_else(|| {
                    crate::emoji_shortcode::lookup_shortcode(slice)
                        .and_then(|uni| emoji_lookup(map, &uni))
                });
                if let Some(pos) = pos {
                    hit = Some((len, pos));
                    break;
                }
            } else if let Some(pos) = emoji_lookup(map, slice) {
                hit = Some((len, pos));
                break;
            }
        }
        if let Some((len, pos)) = hit {
            out.push((i..i + len, pos));
            i += len;
            prev_was_emoji = true;
        } else {
            i += first_ch.len_utf8();
            prev_was_emoji = false;
        }
    }
    out
}

pub fn find_composer_emoji_spans_with_map(
    text: &str,
    map: &HashMap<String, String>,
) -> Vec<(std::ops::Range<usize>, String)> {
    if text.is_empty() || map.is_empty() {
        return Vec::new();
    }
    let starters = build_emoji_starters(map);
    find_composer_emoji_spans_inner(text, map, &starters)
}

/// Tìm danh sách `(byte_range, sprite_pos)` cho ô soạn tin dựa trên bộ sprite Zalo đã nạp.
pub fn find_composer_emoji_spans(text: &str) -> Vec<(std::ops::Range<usize>, String)> {
    static EMOJI_STARTERS: OnceLock<std::collections::HashSet<char>> = OnceLock::new();
    if EMOJI_PACK
        .get()
        .map(|p| p.sprite.is_empty())
        .unwrap_or(true)
    {
        return Vec::new();
    }
    let Some(map) = EMOJI_MAP.get() else {
        return Vec::new();
    };
    let starters = EMOJI_STARTERS.get_or_init(|| build_emoji_starters(map));
    find_composer_emoji_spans_inner(text, map, starters)
}

pub async fn send_sticker(tid: &str, sid: i64, cid: i64, kind: i64) -> Result<(), String> {
    let res = core()
        .send_sticker(tid, sid, cid, Some(kind))
        .await
        .map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res
}

pub(super) fn suggest_stickers_cache() -> &'static Mutex<HashMap<String, Vec<StickerHit>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Vec<StickerHit>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Gợi ý sticker theo từ khoá (cache tối đa 120 từ khoá trong RAM — kể cả kết quả rỗng `[]`
/// để tránh spam API khi gõ từ động; trả tối đa 16 ứng viên cho composer ưu tiên bộ đã tải).
pub async fn suggest_stickers(keyword: &str) -> Vec<StickerHit> {
    let key = keyword.trim().to_lowercase();
    if key.is_empty() {
        return Vec::new();
    }
    let map = suggest_stickers_cache();
    if let Ok(g) = map.lock() {
        if let Some(hit) = g.get(&key) {
            return hit.clone();
        }
    }
    match search_stickers(&key).await {
        Ok(mut found) => {
            found.truncate(16);
            if let Ok(mut g) = map.lock() {
                if g.len() >= 120 {
                    g.clear();
                }
                g.insert(key, found.clone());
            }
            found
        }
        Err(_) => Vec::new(),
    }
}

/// Đọc ảnh cục bộ ra Data URI JPEG nhỏ gọn để xem trước trong trình Crop Avatar.
pub fn avatar_preview_data_uri(path: &str) -> Result<String, String> {
    let p = std::path::PathBuf::from(path);
    let (jpeg, _, _) = zalo_app::AppCore::crop_avatar_jpeg(&p, 1.0, 0.0, 0.0)?;
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg);
    Ok(format!("data:image/jpeg;base64,{b64}"))
}

/// Cắt ảnh đại diện theo `(zoom, off_x, off_y)` và tải lên Zalo (`/api/profile/upavatar`).
pub async fn upload_profile_avatar(
    path: &str,
    zoom: f32,
    off_x: f32,
    off_y: f32,
) -> Result<(), String> {
    core()
        .upload_profile_avatar(std::path::Path::new(path), zoom, off_x, off_y)
        .await
        .map(|_| ())
}

// ---------------------------------------------------------------------------
// Ảnh: tải thumbnail về bộ nhớ đệm cục bộ để hiển thị trực tiếp
// ---------------------------------------------------------------------------

/// Thời sống negative-cache của ảnh tải lỗi: 10 phút, backoff nhân đôi mỗi
/// lần fail liên tiếp, trần 60 phút. 404/banner chết không được fetch lại
/// mỗi lần re-render.
pub(super) const IMG_FAIL_BASE_SECS: u64 = 600;
pub(super) const IMG_FAIL_MAX_SECS: u64 = 3_600;

#[derive(Clone, Debug)]
pub(super) struct ImageMemoEntry {
    /// `Some(uri)` đã tải xong (giữ vĩnh viễn); `None` = lần tải lỗi gần nhất.
    pub(super) uri: Option<String>,
    /// Số lần fail liên tiếp (reset khi thành công) → tính TTL backoff.
    pub(super) failures: u32,
    pub(super) at: std::time::Instant,
}

/// Kết quả tra memo: `Ready` = đã biết kết quả (kể cả lỗi còn TTL) — không
/// fetch lại; `Miss` = phải tải.
pub(super) enum ImgHit {
    Ready(Option<String>),
    Miss,
}

/// TTL của entry lỗi: 10' × 2^(failures-1), trần 60'. Entry thành công vĩnh viễn.
pub(super) fn img_fail_ttl(failures: u32) -> u64 {
    let shift = failures.saturating_sub(1).min(3);
    (IMG_FAIL_BASE_SECS << shift).min(IMG_FAIL_MAX_SECS)
}

pub(super) fn img_hit(map: &HashMap<String, ImageMemoEntry>, url: &str, now: std::time::Instant) -> ImgHit {
    let Some(entry) = map.get(url) else {
        return ImgHit::Miss;
    };
    match entry.uri {
        Some(_) => ImgHit::Ready(entry.uri.clone()),
        None => {
            let ttl = img_fail_ttl(entry.failures);
            if now.duration_since(entry.at).as_secs() < ttl {
                ImgHit::Ready(None)
            } else {
                ImgHit::Miss
            }
        }
    }
}

pub(super) const IMAGE_CACHE_MAX_ENTRIES: usize = 512;

pub(super) fn img_record(
    map: &mut HashMap<String, ImageMemoEntry>,
    url: &str,
    result: Option<String>,
    now: std::time::Instant,
) {
    if !map.contains_key(url) && map.len() >= IMAGE_CACHE_MAX_ENTRIES {
        let mut by_age: Vec<(String, std::time::Instant)> =
            map.iter().map(|(k, v)| (k.clone(), v.at)).collect();
        by_age.sort_by_key(|(_, at)| *at);
        let evict_count = (map.len() / 2).max(1);
        for (k, _) in by_age.into_iter().take(evict_count) {
            map.remove(&k);
        }
    }
    let failures = if result.is_some() {
        0
    } else {
        map.get(url).map(|e| e.failures + 1).unwrap_or(1)
    };
    map.insert(
        url.to_string(),
        ImageMemoEntry {
            uri: result,
            failures,
            at: now,
        },
    );
}

pub(super) fn image_cache() -> &'static Mutex<HashMap<String, ImageMemoEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, ImageMemoEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Cache ảnh in-memory: URI thành công giữ vĩnh viễn (URL sticker/CDN là
/// bất biến), URL **lỗi** bị tạm chặn `FAIL_TTL_SECS` giây để một cell render
/// lại (đổi view, mở panel) không bắn lại request lỗi liên tục.
#[allow(dead_code)]
pub(super) const FAIL_TTL_SECS: i64 = 60;

#[derive(Default)]
#[allow(dead_code)]
pub(super) struct ImgCache {
    pub(super) ok: HashMap<String, String>,
    pub(super) fail: HashMap<String, i64>,
}

/// Pure helper giữ cho test cũ; `image_data_uri` dùng memo backoff ở trên.
#[allow(dead_code)]
pub(super) fn img_fetch_decision(cache: &ImgCache, url: &str, now: i64) -> Result<Option<String>, ()> {
    if let Some(uri) = cache.ok.get(url) {
        return Ok(Some(uri.clone()));
    }
    if cache.fail.get(url).is_some_and(|until| *until > now) {
        return Ok(None);
    }
    Err(())
}

pub(super) fn img_locks_map() -> &'static Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) struct ImgLockLease {
    key: String,
    pub(super) lock: std::sync::Arc<tokio::sync::Mutex<()>>,
}

impl Drop for ImgLockLease {
    fn drop(&mut self) {
        release_img_lock(&self.key, &self.lock);
    }
}

/// Khoá per-URL để hai `Img` cùng mount một URL không fetch song song 2 lần
/// (in-flight dedupe ngoài negative-cache). Tự dọn entry khỏi `LOCKS` khi lease cuối drop.
pub(super) fn img_lock(url: &str) -> ImgLockLease {
    let mut guard = img_locks_map().lock().expect("img lock map");
    let lock = guard
        .entry(url.to_string())
        .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
        .clone();
    ImgLockLease {
        key: url.to_string(),
        lock,
    }
}

pub(super) fn release_img_lock(key: &str, lock: &std::sync::Arc<tokio::sync::Mutex<()>>) {
    if let Ok(mut guard) = img_locks_map().lock() {
        if let Some(existing) = guard.get(key) {
            if std::sync::Arc::ptr_eq(existing, lock)
                && std::sync::Arc::strong_count(existing) <= 2
            {
                guard.remove(key);
            }
        }
    }
}

/// Bucket cỡ ảnh tách biệt hoàn toàn để ảnh preview trong bubble KHÔNG BAO GIỜ ghi đè
/// ảnh gốc sắc nét trong Lightbox (kể cả khi `thumb == href` trên CDN `photo-stal-*`):
/// - `0`         → `"orig"` (độ phân giải gốc 100%, dùng cho Lightbox)
/// - `1..=560`   → `"s"`    (avatar, sticker, filmstrip, grid nhỏ)
/// - `561..=1080`→ `"m"`    (ảnh preview trong chat bubble, vd 720 / 960px)
/// - `> 1080`    → `"l"`    (cỡ lớn có giới hạn chiều ngang)
pub fn img_bucket(width: u32) -> &'static str {
    if width == 0 {
        "orig"
    } else if width <= 560 {
        "s"
    } else if width <= 1080 {
        "m"
    } else {
        "l"
    }
}

/// Khoá cache ảnh RAM: giữ nguyên query nhận diện tài nguyên (`eid`, `size`, `id`, `sid`, `cid`, `version`...)
/// để MỌI sticker `.../webpc?eid=<ID>&size=130` có khóa riêng (KHÔNG đụng cùng 1 con vịt!),
/// chỉ loại bỏ các tham số chữ ký tạm (`key`, `time`, `t`, `ts`, `expires`, `sig`, `token`, `_`) để avatar
/// ký lại vẫn trúng cache. Khớp hoàn toàn với `crates/zalo-app/src/media.rs::cache_key`.
pub(crate) fn img_cache_key(url: &str, width: u32) -> String {
    let mut parts = url.splitn(2, '?');
    let base = parts.next().unwrap_or(url);
    let kept = match parts.next() {
        Some(q) if !q.is_empty() => {
            let mut pairs: Vec<&str> = q
                .split('&')
                .filter(|pair| !pair.is_empty())
                .filter(|pair| {
                    let k = pair.split('=').next().unwrap_or("").to_ascii_lowercase();
                    !matches!(
                        k.as_str(),
                        "key" | "time" | "t" | "ts" | "expires" | "expire" | "sig" | "signature" | "token" | "_"
                    )
                })
                .collect();
            pairs.sort_unstable();
            pairs.join("&")
        }
        _ => String::new(),
    };
    if kept.is_empty() {
        format!("{base}#{}", img_bucket(width))
    } else {
        format!("{base}?{kept}#{}", img_bucket(width))
    }
}

/// Tải URL ảnh Zalo (chỉ host CDN hợp lệ) → `/zasset/thumb/<file>` (trên Desktop)
/// hoặc `data:image/png;base64,...` (khi chạy unit test độc lập).
/// Kết quả được cache theo URL; LỖI cũng được ghi negative-cache với TTL
/// backoff (10' → 60') để 404 không bị fetch lại mỗi lần re-render; request
/// đồng thời cùng URL gộp lại qua lock per-URL.
pub async fn image_data_uri(url: &str, width: u32) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    if url.starts_with("data:") || url.starts_with("zasset://") || url.starts_with("/zasset/") {
        return Some(url.to_string());
    }
    if !url.starts_with("https://") || url.split('?').next().unwrap_or(url).ends_with("/default") {
        return None;
    }
    let key = img_cache_key(url, width);
    if let Ok(cache) = image_cache().lock() {
        match img_hit(&cache, &key, std::time::Instant::now()) {
            ImgHit::Ready(uri) => return uri,
            ImgHit::Miss => {}
        }
    }

    let lease = img_lock(&key);
    let _guard = lease.lock.lock().await;
    // Re-check sau khi giành được lock: request chờ phía sau nhận kết quả
    // của request đầu thay vì fetch lại.
    if let Ok(cache) = image_cache().lock() {
        match img_hit(&cache, &key, std::time::Instant::now()) {
            ImgHit::Ready(uri) => return uri,
            ImgHit::Miss => {}
        }
    }

    let result = match core().photo_thumb(url, width).await {
        Ok(path) => {
            if zasset_enabled() {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(|name| format!("zasset://localhost/thumb/{name}"))
            } else {
                tokio::fs::read(&path).await.ok().map(|bytes| {
                    let mut out = String::from("data:image/png;base64,");
                    base64::engine::general_purpose::STANDARD.encode_string(bytes, &mut out);
                    out
                })
            }
        }
        Err(e) => {
            eprintln!("[img] {e}: {url}");
            None
        }
    };
    if let Ok(mut cache) = image_cache().lock() {
        img_record(&mut cache, &key, result.clone(), std::time::Instant::now());
    }
    result
}

// ---------------------------------------------------------------------------
// Helper parse
// ---------------------------------------------------------------------------

pub(super) fn num_or_str_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Preview ngắn cho danh sách hội thoại.
/// Định dạng preview tin cuối kèm tiền tố người gửi (`Bạn: ...` hoặc `<Tên>: ...` cho nhóm).
pub fn format_msg_preview(is_group: bool, m: &Message) -> String {
    let base = preview_text(m);
    let body = base.trim();
    if body.is_empty() {
        return String::new();
    }
    if m.mine {
        if body.starts_with("Bạn:") || body.starts_with("You:") {
            body.to_string()
        } else {
            format!("Bạn: {body}")
        }
    } else if is_group {
        let s = m.sender.trim();
        let is_raw_gid = s.len() == 32
            && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        let is_raw_uid = s.len() >= 6 && s.bytes().all(|b| b.is_ascii_digit());
        if !s.is_empty() && !is_raw_gid && !is_raw_uid && !body.starts_with(&format!("{s}:")) {
            format!("{s}: {body}")
        } else {
            body.to_string()
        }
    } else {
        body.to_string()
    }
}

/// Nhận diện chuỗi Base64 chuẩn (RFC 4648) chứa gói mã hoá đầu cuối Zalo (Signal Protocol v3):
/// - Double Ratchet (`0x0a 0x21`): header `[0x00..=0x03, 0x33, 0x0A, 0x21]` (ratchet key 33 byte), tối thiểu 48 byte giải mã.
/// - PreKeySignalMessage (`0x08`): header `[0x00..=0x03, 0x33, 0x08, ..]`, tối thiểu 64 byte giải mã.
pub fn is_e2ee_ciphertext(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.len() < 64 || !trimmed.len().is_multiple_of(4) {
        return false;
    }
    let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(trimmed) else {
        return false;
    };
    if decoded.len() < 48 {
        return false;
    }
    let b0 = decoded[0];
    let b1 = decoded[1];
    let b2 = decoded[2];
    let b3 = decoded[3];
    b0 <= 0x03
        && b1 == 0x33
        && ((b2 == 0x0a && b3 == 0x21) || (b2 == 0x08 && decoded.len() >= 64))
}

/// Kiểm tra tin nhắn có chứa payload mã hoá đầu cuối (E2EE) chưa giải mã được hay không
/// (áp dụng cho cả tin chữ lẫn tệp/ảnh E2EE).
pub fn is_e2ee_message(m: &Message) -> bool {
    if is_e2ee_ciphertext(&m.text) {
        return true;
    }
    if let Some(att) = m.attachment.as_ref() {
        if is_e2ee_ciphertext(&att.title)
            || is_e2ee_ciphertext(&att.url)
            || is_e2ee_ciphertext(&att.href)
        {
            return true;
        }
    }
    false
}

pub fn preview_text(m: &Message) -> String {
    if is_e2ee_message(m) {
        return "[Tin nhắn mã hoá đầu cuối]".to_string();
    }
    let t_clean = m.text.trim();
    let label: String = match m.kind.as_str() {
        "chat.undo" => "Tin nhắn đã được thu hồi".to_string(),
        "chat.photo" => {
            if !t_clean.is_empty() && !matches!(t_clean, "[Ảnh]" | "[Hình ảnh]" | "[Tin nhắn]") {
                t_clean.chars().take(120).collect()
            } else {
                "[Ảnh]".to_string()
            }
        }
        "chat.gif" => "[GIF]".to_string(),
        "chat.video" | "chat.video.msg" => "[Video]".to_string(),
        "chat.sticker" => "[Sticker]".to_string(),
        "share.file" | "chat.file" => {
            if !t_clean.is_empty() && !matches!(t_clean, "[Tệp]" | "[Tập tin]" | "[Tin nhắn]") {
                t_clean.chars().take(120).collect()
            } else if let Some(title) = m
                .attachment
                .as_ref()
                .map(|a| a.title.trim())
                .filter(|s| !s.is_empty())
            {
                title.chars().take(120).collect()
            } else {
                "[Tệp]".to_string()
            }
        }
        "chat.voice" | "chat.voice.msg" => "[Tin nhắn thoại]".to_string(),
        "chat.location" | "chat.location.new" => "[Vị trí]".to_string(),
        "chat.contact" | "chat.vcard" => {
            if let Some(name) = m
                .attachment
                .as_ref()
                .map(|a| a.title.trim())
                .filter(|s| !s.is_empty() && *s != "Danh thiếp" && *s != "[Danh thiếp]")
            {
                format!("[Danh thiếp] {name}")
            } else {
                "[Danh thiếp]".to_string()
            }
        }
        "chat.recommended" => {
            if let Some(a) = m.attachment.as_ref().filter(|a| a.kind == "contact") {
                let name = a.title.trim();
                if !name.is_empty() && name != "Danh thiếp" && name != "[Danh thiếp]" {
                    format!("[Danh thiếp] {name}")
                } else {
                    "[Danh thiếp]".to_string()
                }
            } else if m.raw.contains("recommened.user") || m.raw.contains("recommend.user") {
                "[Danh thiếp]".to_string()
            } else if let Some(a) = m.attachment.as_ref().filter(|a| a.kind == "bank") {
                let d = a.detail.trim();
                if !d.is_empty() && !looks_like_raw_json(d) {
                    format!("[Ngân hàng] {}", d.chars().take(80).collect::<String>())
                } else {
                    "[Tài khoản ngân hàng]".to_string()
                }
            } else if m.raw.contains("zinstant.bankcard") {
                "[Tài khoản ngân hàng]".to_string()
            } else if m.raw.contains("recommened.link")
                || m.attachment.as_ref().is_some_and(|a| a.kind == "link")
            {
                "[Liên kết]".to_string()
            } else if let Some(a) = m.attachment.as_ref().filter(|a| a.kind == "call") {
                let dl = a.detail.to_lowercase();
                let is_video = dl.contains("|video");
                let is_group = dl.contains("groupcall");
                if dl.contains("misscall") {
                    if is_video {
                        "Cuộc gọi video nhỡ".to_string()
                    } else {
                        "Cuộc gọi nhỡ".to_string()
                    }
                } else if is_group {
                    if is_video {
                        "Cuộc gọi video nhóm".to_string()
                    } else {
                        "Cuộc gọi nhóm".to_string()
                    }
                } else if is_video {
                    "Cuộc gọi video".to_string()
                } else {
                    "Cuộc gọi thoại".to_string()
                }
            } else {
                "[Cuộc gọi]".to_string()
            }
        }
        _ => String::new(),
    };
    if !label.is_empty() {
        return label;
    }
    let t = m.text.trim();
    let is_plain_text_kind = m.kind.is_empty() || m.kind == "webchat";
    if !t.is_empty() && t != "[Tin nhắn]" && (is_plain_text_kind || !looks_like_raw_json(t)) {
        return t.chars().take(120).collect();
    }
    // OA/ZInstant: text gốc thường rỗng → dùng title/subtitle/đoạn đầu của
    // model rich (bản địa vi/en/my đã fill `%1$s`) thay vì "[Tin nhắn]".
    if let Some(rich) = &m.rich {
        if !rich.title.trim().is_empty() {
            return collapse_preview(&rich.title);
        }
        if !rich.subtitle.trim().is_empty() {
            return collapse_preview(&rich.subtitle);
        }
        for block in &rich.blocks {
            let t = match block {
                zalo_app::rich::RichBlock::Paragraph(i)
                | zalo_app::rich::RichBlock::Heading(i) => i.plain(),
                _ => continue,
            };
            if !t.trim().is_empty() {
                return collapse_preview(&t);
            }
        }
    }
    "[Tin nhắn]".to_string()
}

pub(super) fn collapse_preview(s: &str) -> String {
    let t = s.trim();
    if t.chars().count() > 120 {
        t.chars().take(120).collect()
    } else {
        t.to_string()
    }
}

/// Mã reaction của Zalo → emoji để hiện chip.
pub fn reaction_emoji(code: &str) -> &'static str {
    match code {
        "/-heart" | "❤" | "❤️" => "❤️",
        "/-strong" | "👍" => "👍",
        "/-weak" | "👎" => "👎",
        ":')" | ":>" | "😂" => "😆",
        ":o" | "😮" => "😮",
        ":-(( " | ":-(" | "😢" => "😢",
        ":-h" | "😡" => "😡",
        _ => "♥",
    }
}
