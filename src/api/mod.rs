//! Cầu nối duy nhất tới zalo-app.
//!
//! Một `AppCore` dùng chung cho cả vòng đời app: phiên (secret, cookies) nạp
//! một lần ở `restore()`, mọi lệnh sau đó đều thấy nó. Sự kiện (`qr-*`,
//! `chat-event`, `session-expired`) đi qua `take_events()` để UI cập nhật realtime.
//!
//! Lớp này giữ **cấu trúc phẳng, dễ render** cho giao diện GPUI: thread/message
//! đã tách sẵn ảnh, sticker, file, reaction... để component không phải parse
//! JSON của Zalo.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

use base64::Engine;
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use zalo_app::AppCore;


mod media;
mod presence;
mod social;
#[cfg(test)]
mod tests;

pub use media::*;
pub use presence::*;
pub use social::*;

use media::{
    cache_send2me_id, drop_emoji_sheet, emoji_cells_cache, image_cache,
    img_locks_map, send2me_id_cache, suggest_stickers_cache,
};
use presence::{last_online_cache, parse_zalo_folder_meta};
use social::{hello_sticker_cache, thread_from_value};

struct Shared {
    core: std::sync::Arc<AppCore>,
    events: Mutex<Option<UnboundedReceiver<(String, Value)>>>,
    /// Bản clone sender để lớp shell (tray/notification) bơm `system-event`
    /// vào đúng pump mà UI đang đọc.
    tx: zalo_app::EventTx,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get_or_init(|| {
        let dir =
            zalo_app::default_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("zaneik"));
        let (tx, rx) = unbounded_channel();
        let shell_tx = tx.clone();
        let core = AppCore::new(dir, tx).expect("khoi tao AppCore that bai");
        Shared {
            core: std::sync::Arc::new(core),
            events: Mutex::new(Some(rx)),
            tx: shell_tx,
        }
    })
}

fn core() -> &'static AppCore {
    &shared().core
}

/// Thế hệ phiên đăng nhập hiện tại từ `AppCore` (tăng đơn điệu mỗi lần đăng nhập / đăng xuất).
pub fn current_session_gen() -> u64 {
    core().current_session_gen()
}

pub fn take_events() -> Option<UnboundedReceiver<(String, Value)>> {
    shared().events.lock().ok()?.take()
}

/// Sender để `SystemManager` đẩy sự kiện desktop vào event pump của App.
pub fn events_tx() -> zalo_app::EventTx {
    shared().tx.clone()
}

/// Lấy chuỗi Cookie phiên đăng nhập hiện tại (chỉ dùng nội bộ khi cần xác thực
/// xác thực sẵn cho các liên kết tin cậy của Zalo, tuyệt đối không log ra ngoài).
pub fn session_cookie_header() -> String {
    core()
        .cookies
        .lock()
        .map(|c| c.clone())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Kiểu dữ liệu cho UI
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Thread {
    pub id: String,
    pub name: String,
    /// Biệt danh (tên gợi nhớ) do người dùng đặt riêng cho liên hệ này (`alias/list/v2`).
    pub alias: String,
    pub last: String,
    pub avatar: String,
    pub group: bool,
    pub oa: bool,
    pub cloud: bool,
    /// `true` nếu thuộc danh bạ bạn bè (`getfriends`), dùng để phân biệt Tin nhắn từ người lạ.
    pub is_friend: bool,
    /// Tối đa 4 URL ảnh đại diện thành viên nhóm (cho stack avatar khi nhóm chưa có avatar riêng).
    pub member_avatars: Vec<String>,
    pub derived: bool,
    pub unread: i64,
    pub last_ts: i64,
    pub presence: String,
    pub pinned: bool,
    /// Thứ tự ghim từ server (`pinconvers/list`), `None` khi chưa ghim hoặc chưa có thứ tự.
    pub pin_order: Option<usize>,
    pub muted: bool,
    pub hidden: bool,
    /// Hội thoại thuộc mục "Khác" (`archivedchat/list` / `update`).
    pub archived: bool,
    /// Tin cuối là do mình gửi (`"Bạn: ..."`).
    pub last_mine: bool,
    /// Hội thoại đã từng có ít nhất 1 tin nhắn do mình gửi (tự thoát khỏi mục "Người lạ").
    pub has_my_msg: bool,
    /// Tên người gửi tin cuối (nhóm: `"{Tên}: ..."`).
    pub last_sender: String,
    /// Các ID thẻ phân loại (`convlabel/get`) gắn cho hội thoại này.
    pub label_ids: Vec<i64>,
    /// Sĩ số nhóm persist (getlg/v3 + backfill getmg-v2); 0 = chưa biết.
    pub member: i64,
    /// Cảm xúc mới nhất vừa được thả trong hội thoại chưa mở `(icon_code, tên_người_thả)`
    /// — hiển thị dòng thứ 3 trên sidebar giống Zalo gốc và tự ẩn khi mở xem hội thoại.
    pub last_reaction: Option<(String, String)>,
    /// Đã đặt mật mã ẩn (cục bộ, 4 chữ số) — hội thoại ẩn CÓ mật mã mới hiện
    /// trong kết quả tìm nhanh và phải nhập mã để mở (chuẩn Zalo gốc).
    pub pin_protected: bool,
}

#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ConvLabel {
    pub id: i64,
    pub text: String,
    pub color: String,
    pub conversations: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct LabelState {
    pub version: i64,
    pub labels: Vec<ConvLabel>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct GroupMember {
    pub uid: String,
    pub name: String,
    pub avatar: String,
    pub global: String,
    pub admin: bool,
}

/// Chỉ mục tra cứu thành viên nhóm `O(1)` dùng chung qua `Arc<GroupMemberIndex>` trên `AppStore`
/// để không phải clone toàn bộ `Vec<GroupMember>` trên từng dòng tin nhắn ở 120Hz.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct GroupMemberIndex {
    pub by_uid: HashMap<String, GroupMember>,
    pub by_name_unique: HashMap<String, Option<GroupMember>>,
}

impl GroupMemberIndex {
    pub fn from_members(members: &[GroupMember]) -> Self {
        let mut by_uid = HashMap::with_capacity(members.len().saturating_mul(2));
        let mut by_name_unique: HashMap<String, Option<GroupMember>> =
            HashMap::with_capacity(members.len());

        for m in members {
            let uid = m.uid.trim();
            let global = m.global.trim();
            if !uid.is_empty() && uid != "0" {
                by_uid.insert(uid.to_string(), m.clone());
            }
            if !global.is_empty() && global != "0" {
                by_uid.insert(global.to_string(), m.clone());
            }
            let name = m.name.trim();
            if !name.is_empty() {
                match by_name_unique.get(name) {
                    None => {
                        by_name_unique.insert(name.to_string(), Some(m.clone()));
                    }
                    Some(Some(existing)) => {
                        let ex_uid = existing.uid.trim();
                        let ex_global = existing.global.trim();
                        let same_member = (!uid.is_empty()
                            && uid != "0"
                            && (ex_uid == uid || ex_global == uid))
                            || (!global.is_empty()
                                && global != "0"
                                && (ex_global == global || ex_uid == global));
                        if !same_member {
                            by_name_unique.insert(name.to_string(), None);
                        }
                    }
                    Some(None) => {}
                }
            }
        }

        Self {
            by_uid,
            by_name_unique,
        }
    }

    pub fn get_by_uid(&self, uid: &str) -> Option<&GroupMember> {
        let key = uid.trim();
        if key.is_empty() || key == "0" {
            return None;
        }
        self.by_uid.get(key)
    }

    pub fn resolve(&self, sender_uid: &str, sender_name: &str) -> Option<&GroupMember> {
        let suid = sender_uid.trim();
        if !suid.is_empty() && suid != "0" {
            return self.get_by_uid(suid);
        }
        let sname = sender_name.trim();
        if sname.is_empty() {
            return None;
        }
        self.by_name_unique.get(sname).and_then(|x| x.as_ref())
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct GroupSettings {
    /// `true` = cấm thành viên thường đổi tên & ảnh đại diện nhóm (`blockName == 1`).
    pub block_name: bool,
    /// Đánh dấu tin nhắn từ trưởng/phó nhóm (`signAdminMsg == 1`).
    pub sign_admin_msg: bool,
    /// Chỉ trưởng/phó nhóm mới được ghim tin nhắn, ghi chú, bình chọn (`setTopicOnly == 1`).
    pub set_topic_only: bool,
    /// Cho phép thành viên mới đọc tin nhắn gần nhất (`enableMsgHistory == 1`).
    pub enable_msg_history: bool,
    /// Khoá tạo ghi chú, nhắc hẹn với thành viên thường (`lockCreatePost == 1`).
    pub lock_create_post: bool,
    /// Khoá tạo bình chọn với thành viên thường (`lockCreatePoll == 1`).
    pub lock_create_poll: bool,
    /// Khoá gửi tin nhắn với thành viên thường (`lockSendMsg == 1`).
    pub lock_send_msg: bool,
    /// Chế độ phê duyệt thành viên mới (`joinAppr == 1`).
    pub join_appr: bool,
    /// Chỉ trưởng/phó nhóm mới được thêm thành viên (`addMemberOnly == 1`).
    pub add_member_only: bool,
    /// Cho phép dùng link tham gia nhóm (`enableLink == 1`).
    pub enable_link: bool,
}

impl GroupSettings {
    pub fn to_patch_value(&self) -> Value {
        json!({
            "blockName": self.block_name,
            "signAdminMsg": self.sign_admin_msg,
            "setTopicOnly": self.set_topic_only,
            "enableMsgHistory": self.enable_msg_history,
            "lockCreatePost": self.lock_create_post,
            "lockCreatePoll": self.lock_create_poll,
            "lockSendMsg": self.lock_send_msg,
            "joinAppr": self.join_appr,
            "addMemberOnly": self.add_member_only,
        })
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct GroupInfo {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub avatar: String,
    pub total: i64,
    pub creator_id: String,
    pub admin_ids: Vec<String>,
    pub member_avatars: Vec<String>,
    pub settings: GroupSettings,
    pub members: Vec<GroupMember>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Attachment {
    /// image | video | gif | file | voice | location | link
    pub kind: String,
    pub url: String,
    pub thumb: String,
    /// Link gốc (href|hdUrl|rawUrl) — ảnh full, file .gif/.mp4 của GIF, video
    /// thật. `url` với ảnh/video là THUMBNAIL (parser ưu tiên thumb); không giữ
    /// href thì lightbox/video chỉ mở được bản nhỏ.
    pub href: String,
    pub title: String,
    pub size: i64,
    pub detail: String,
    /// Tin nhắn thư mục chuẩn Zalo PC (`share.file` có `fType == 2` hoặc `fdata.suffix == "[ZaloPC_Folder]"`).
    pub is_folder: bool,
    /// Tổng số tệp bên trong thư mục (từ `fdata.total` / `fileCount`).
    pub file_count: usize,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Reaction {
    pub icon: String,
    pub emoji: String,
    pub count: usize,
    pub users: String,
    /// uid đã thả icon này (đã khử trùng). Realtime reducer cần mức uid để
    /// thay thế/gỡ đúng một người theo bảng ánh xạ `mã cảm xúc -> danh sách uid`.
    pub uids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MentionSpan {
    pub uid: String,
    pub pos: usize,
    pub len: usize,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct QuoteMeta {
    pub owner: String,
    pub owner_id: String,
    pub msg: String,
    pub msg_id: String,
    pub cli_id: String,
    pub ts: i64,
    pub thumb: String,
    pub media_type: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct PendingText {
    pub client_id: i64,
    pub thread_id: String,
    pub session_gen: u64,
    pub quote: Option<Value>,
    pub mentions: Option<Value>,
    pub styles: Option<Value>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Message {
    pub id: String,
    pub cli_id: String,
    pub text: String,
    pub ts: i64,
    pub mine: bool,
    pub sender: String,
    pub sender_uid: String,
    pub kind: String,
    /// Nội dung JSON gốc (để chuyển tiếp đúng loại tin).
    pub raw: String,
    pub attachment: Option<Attachment>,
    /// Trích dẫn (`quote` / `quoted` / `reply`) đã phân tích sẵn một lần khi nạp tin.
    pub quote: Option<QuoteMeta>,
    /// (sticker_id, cat_id)
    pub sticker: Option<(i64, i64)>,
    pub starred: bool,
    pub reactions: Vec<Reaction>,
    /// uid → tên người thả (`reaction_users` từ backend; có thể thiếu với
    /// tin cũ). Viewer modal dùng để suy tên, fallback uid rút gọn.
    pub reaction_users: HashMap<String, String>,
    /// Danh sách nhắc tên `@user` / `@All` với offset UTF-16 (`pos`, `len`).
    pub mentions: Vec<MentionSpan>,
    /// Tin optimistic đang gửi.
    pub pending: bool,
    /// Gửi lỗi (giữ bubble để thử lại).
    pub failed: bool,
    /// Chỉ giữ trong RAM khi chờ gửi hoặc chờ người dùng thử lại.
    pub retry_text: Option<std::sync::Arc<PendingText>>,
    /// Nội dung rich đã giải mã cho tin OA/ZInstant/webcontent/action-list.
    /// `None` = render text thường. Xem `zalo_app::rich` + `ui::rich::RichCard`.
    pub rich: Option<zalo_app::rich::RichMessage>,
    /// Nội dung định dạng văn bản RTF / ZStyle (`action: "rtf"`, `styles[]`, nền thẻ).
    pub rtf: Option<zalo_app::rtf::RtfDocument>,
    /// Người nhận đã nhận (chat-event `delivered`, theo mốc ts).
    pub delivered: bool,
    /// Người nhận đã xem (chat-event `seen`, theo mốc ts).
    pub seen: bool,
    /// Tin nhắn đã ẩn cục bộ (chỉ hiện khi bật nút "Mở mắt xem tin đã ẩn").
    pub hidden: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct MediaPhoto {
    pub url: String,
    pub thumb: String,
    pub href: String,
    pub kind: String,
    pub ts: i64,
    pub msg_id: String,
    pub cli_id: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct MediaFile {
    pub title: String,
    pub href: String,
    pub size: i64,
    pub description: String,
    pub ts: i64,
    pub ext: String,
    pub synced: bool,
    pub local_path: String,
    pub msg_id: String,
    pub cli_id: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct MediaLink {
    pub url: String,
    pub title: String,
    pub host: String,
    pub thumb: String,
    pub ts: i64,
    pub msg_id: String,
    pub cli_id: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Media {
    pub photos: Vec<MediaPhoto>,
    pub files: Vec<MediaFile>,
    pub links: Vec<MediaLink>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct PinnedItem {
    pub id: String,
    pub msg_id: String,
    pub cli_id: String,
    pub title: String,
    pub sender: String,
    pub ts: i64,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Reminder {
    pub id: String,
    pub title: String,
    pub emoji: String,
    pub ts: i64,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct StickerHit {
    pub id: i64,
    pub cat_id: i64,
    pub kind: i64,
    /// URL ảnh gốc do Zalo API (`stickerUrl`) trả về nếu có; rỗng → dùng `sticker_url(id, size)`.
    pub url: String,
}

impl StickerHit {
    pub fn thumb_src(&self, size: u32) -> String {
        if !self.url.is_empty() && self.url.starts_with("https://") {
            self.url.clone()
        } else {
            sticker_url(self.id, size)
        }
    }
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn num_of(v: &Value, key: &str) -> i64 {
    let Some(x) = v.get(key) else { return 0 };
    match x {
        Value::Number(n) => n.as_i64().unwrap_or(0),
        Value::String(s) => s.parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn bool_of(v: &Value, key: &str) -> bool {
    match v.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

fn arr_of<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(|x| x.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn parse_jsonish(s: &str) -> Value {
    if s.trim().is_empty() {
        return Value::Null;
    }
    serde_json::from_str::<Value>(s).unwrap_or(Value::Null)
}

/// URL ảnh sticker tĩnh trên CDN Zalo (host `*.zadn.vn` — `photo_thumb` cho phép).
pub fn sticker_url(id: i64, size: u32) -> String {
    format!("https://zalo-api.zadn.vn/api/emoticon/sticker/webpc?eid={id}&size={size}")
}

/// Metadata dải sprite sticker động (chỉ tồn tại khi sticker có >= 2 khung hình).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickerSpriteMeta {
    pub uri: String,
    pub frames: u32,
}

const STICKER_SPRITE_CACHE_MAX: usize = 256;

struct StickerSpriteCache {
    map: HashMap<i64, Option<StickerSpriteMeta>>,
    order: VecDeque<i64>,
}

impl StickerSpriteCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, id: &i64) -> Option<&Option<StickerSpriteMeta>> {
        self.map.get(id)
    }

    fn insert(&mut self, id: i64, val: Option<StickerSpriteMeta>) {
        if self.map.contains_key(&id) {
            self.map.insert(id, val);
            return;
        }
        while self.map.len() >= STICKER_SPRITE_CACHE_MAX {
            let Some(oldest) = self.order.pop_front() else {
                self.map.clear();
                break;
            };
            self.map.remove(&oldest);
        }
        self.order.push_back(id);
        self.map.insert(id, val);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.len()
    }
}

static STICKER_SPRITE_CACHE: OnceLock<Mutex<StickerSpriteCache>> = OnceLock::new();

fn sticker_sprite_cache() -> &'static Mutex<StickerSpriteCache> {
    STICKER_SPRITE_CACHE.get_or_init(|| Mutex::new(StickerSpriteCache::new()))
}

/// Tải trực tiếp bytes dải sprite sticker động (`sprite?eid={id}&size=130`) không qua base64.
pub async fn sticker_sprite_raw_bytes(id: i64) -> Option<(Vec<u8>, u32)> {
    if id <= 0 {
        return None;
    }
    let lease = img_lock(&format!("stk-sprite:{id}"));
    let _guard = lease.lock.lock().await;
    let (path, w, h) = core().sticker_sprite_raw(id).await.ok()?;
    let frames = if h > 0 {
        ((w as f64) / (h as f64)).round().max(1.0) as u32
    } else {
        1
    };
    if frames < 2 {
        return None;
    }
    let bytes = tokio::fs::read(&path).await.ok()?;
    Some((bytes, frames))
}

/// Tải và cache thông tin sprite sticker động (mỗi `id` chỉ probe 1 lần trong giới hạn cache).
pub async fn sticker_sprite_meta(id: i64) -> Option<StickerSpriteMeta> {
    if id <= 0 {
        return None;
    }
    let cache = sticker_sprite_cache();
    if let Ok(g) = cache.lock() {
        if let Some(hit) = g.get(&id) {
            return hit.clone();
        }
    }
    let lease = img_lock(&format!("stk-sprite:{id}"));
    let _guard = lease.lock.lock().await;
    if let Ok(g) = cache.lock() {
        if let Some(hit) = g.get(&id) {
            return hit.clone();
        }
    }
    let res = match core().sticker_sprite_raw(id).await {
        Ok((path, w, h)) => {
            let frames = if h > 0 {
                ((w as f64) / (h as f64)).round().max(1.0) as u32
            } else {
                1
            };
            if frames >= 2 {
                let uri = if zasset_enabled() {
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .map(|name| format!("zasset://localhost/thumb/{name}"))
                } else {
                    tokio::fs::read(&path).await.ok().map(|bytes| {
                        let mime = if path.extension().and_then(|e| e.to_str()) == Some("webp") {
                            "image/webp"
                        } else {
                            "image/png"
                        };
                        let mut out = format!("data:{mime};base64,");
                        base64::engine::general_purpose::STANDARD.encode_string(bytes, &mut out);
                        out
                    })
                };
                uri.map(|u| StickerSpriteMeta { uri: u, frames })
            } else {
                None
            }
        }
        Err(_) => None,
    };
    if let Ok(mut g) = cache.lock() {
        g.insert(id, res.clone());
    }
    res
}

// ---------------------------------------------------------------------------
// Phiên
// ---------------------------------------------------------------------------

pub async fn restore() -> Value {
    tokio::spawn(async move { core().session_status().await })
        .await
        .unwrap_or_else(|_| serde_json::json!({"logged_in": false}))
}

pub async fn qr_start() -> Result<String, String> {
    let v = core().qr_start().await?;
    v.get("qr_image")
        .and_then(|x| x.as_str())
        .map(String::from)
        .ok_or_else(|| "Không nhận được ảnh QR".to_string())
}

pub async fn qr_cancel() -> Result<(), String> {
    core().qr_cancel().await
}

pub async fn logout(wipe: bool) -> Result<(), String> {
    core().logout(wipe).await
}

// ---------------------------------------------------------------------------
// Hội thoại
// ---------------------------------------------------------------------------

static LABELS_CACHE: OnceLock<Mutex<LabelState>> = OnceLock::new();

fn labels_cache() -> &'static Mutex<LabelState> {
    LABELS_CACHE.get_or_init(|| Mutex::new(LabelState::default()))
}

pub fn cached_labels() -> LabelState {
    if let Ok(mut g) = labels_cache().lock() {
        if !g.labels.is_empty() {
            return g.clone();
        }
        if let Some(saved) = core()
            .db
            .setting("server_conv_labels")
            .and_then(|raw| serde_json::from_str::<LabelState>(&raw).ok())
            .filter(|st| !st.labels.is_empty())
        {
            *g = saved.clone();
            return saved;
        }
    }
    LabelState::default()
}

fn default_label_palette() -> Vec<ConvLabel> {
    vec![
        ConvLabel { id: 1, text: "Khách hàng".into(), color: "#ef4444".into(), conversations: vec![] },
        ConvLabel { id: 2, text: "Gia đình".into(), color: "#f97316".into(), conversations: vec![] },
        ConvLabel { id: 3, text: "Công việc".into(), color: "#eab308".into(), conversations: vec![] },
        ConvLabel { id: 4, text: "Bạn bè".into(), color: "#22c55e".into(), conversations: vec![] },
        ConvLabel { id: 5, text: "Trả lời sau".into(), color: "#3b82f6".into(), conversations: vec![] },
    ]
}

fn parse_labels_value(v: &Value) -> LabelState {
    let version = v
        .get("version")
        .or_else(|| v.pointer("/data/version"))
        .and_then(|x| x.as_i64())
        .unwrap_or(0);
    let raw_data = v
        .get("labelData")
        .or_else(|| v.pointer("/data/labelData"))
        .cloned()
        .unwrap_or(Value::Null);
    let arr = match raw_data {
        Value::String(s) => serde_json::from_str::<Value>(&s)
            .ok()
            .and_then(|x| x.as_array().cloned())
            .unwrap_or_default(),
        Value::Array(a) => a,
        _ => Vec::new(),
    };
    let mut labels = Vec::new();
    for item in arr {
        let id = item.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
        let text = item
            .get("text")
            .or_else(|| item.get("name"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if id == 0 || text.is_empty() {
            continue;
        }
        let color = item
            .get("color")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("#3b82f6")
            .to_string();
        let conversations: Vec<String> = item
            .get("conversations")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        x.as_str()
                            .map(String::from)
                            .or_else(|| x.as_i64().map(|n| n.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        labels.push(ConvLabel {
            id,
            text,
            color,
            conversations,
        });
    }
    if labels.is_empty() {
        labels = default_label_palette();
    }
    LabelState { version, labels }
}

/// Trích hash PIN MD5 cấp tài khoản từ phản hồi `hiddenconvers/get-all`
/// (trường `pin`, hoặc lồng `/data/pin`): trim + lowercase, chỉ nhận chuỗi
/// đúng 32 ký tự hex hợp lệ.
pub(crate) fn extract_hidden_pin_hash(v: &Value) -> Option<String> {
    let raw = v
        .get("pin")
        .or_else(|| v.pointer("/data/pin"))
        .and_then(|x| x.as_str())?;
    let lowered = raw.trim().to_ascii_lowercase();
    if lowered.len() == 32 && lowered.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(lowered)
    } else {
        None
    }
}

fn extract_id_list(v: &Value, keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let collect_arr = |arr: &[Value], out: &mut Vec<String>| {
        for item in arr {
            if let Some(s) = item.as_str() {
                let s = s.trim_start_matches(['u', 'g']);
                if !s.is_empty() {
                    out.push(s.to_string());
                }
            } else if let Some(obj) = item.as_object() {
                for k in ["thread_id", "threadId", "id", "toid", "grid"] {
                    if let Some(s) = obj.get(k).and_then(|x| x.as_str()) {
                        let s = s.trim_start_matches(['u', 'g']);
                        if !s.is_empty() {
                            out.push(s.to_string());
                            break;
                        }
                    } else if let Some(n) = obj.get(k).and_then(|x| x.as_i64()) {
                        out.push(n.to_string());
                        break;
                    }
                }
            }
        }
    };
    for k in keys {
        if let Some(arr) = v.get(*k).and_then(|x| x.as_array()) {
            collect_arr(arr, &mut out);
        }
        if let Some(arr) = v.pointer(&format!("/data/{k}")).and_then(|x| x.as_array()) {
            collect_arr(arr, &mut out);
        }
    }
    if let Some(arr) = v.as_array() {
        collect_arr(arr, &mut out);
    }
    out
}

/// Tầng 1 tức thì (< 3ms): đọc danh sách hội thoại + tin cuối đã lưu từ SQLite (`conversations`)
/// để sidebar & hội thoại đầu hiện NGAY khi mở app mà không phải chờ 5–6 giây API mạng.
pub fn threads_local_instant() -> Vec<Thread> {
    let convs = core().db.conversations();
    if convs.is_empty() {
        return Vec::new();
    }
    let names = core().db.user_names();
    let aliases: HashMap<String, String> = core()
        .db
        .setting("user_aliases")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let muted_set = core().db.server_muted_ids();
    let archived_set = core().db.server_archived_ids();
    let hidden_set = core().db.server_hidden_ids();
    let friend_set = core().db.server_friend_ids();
    let pin_order_ids = core().db.server_pin_order_ids();
    let local_pin_ids: std::collections::HashSet<String> =
        core().thread_pin_ids().into_iter().collect();
    let label_state = cached_labels();
    let ids: Vec<String> = convs
        .iter()
        .filter(|r| !r.id.trim().is_empty() && r.id != "0")
        .map(|r| r.id.clone())
        .collect();
    let (previews, sender_meta) = core().db.latest_preview_and_sender_batch(&ids, &names);
    let my_msg_threads = core().db.threads_with_my_messages();
    if let Some(cloud_id) = convs
        .iter()
        .find(|r| r.conv_type == "cloud" && !r.id.trim().is_empty())
        .map(|r| r.id.clone())
    {
        cache_send2me_id(Some(cloud_id));
    }
    let mut out: Vec<Thread> = convs
        .into_iter()
        .filter(|r| !r.id.trim().is_empty() && r.id != "0")
        .map(|r| {
            let is_group = r.conv_type == "group";
            let is_oa = r.conv_type == "oa";
            let is_cloud = r.conv_type == "cloud";
            let alias = if !is_group {
                aliases
                    .get(&r.id)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            } else {
                None
            };
            let name = if let Some(ref al) = alias {
                al.clone()
            } else if !r.name.trim().is_empty() {
                r.name.clone()
            } else if let Some(n) = names.get(&r.id).filter(|s| !s.trim().is_empty()) {
                n.clone()
            } else if is_cloud {
                "Cloud của tôi".to_string()
            } else {
                r.id.clone()
            };
            let muted = r.muted || muted_set.contains(&r.id);
            let (last, last_ts) = if let Some((_mt, text, ts, dir, sender)) = previews.get(&r.id) {
                let ts = *ts;
                if ts > 0 && ts >= r.last_ts && !text.trim().is_empty() && text != "[Tin nhắn]" {
                    let body: String = text.trim().chars().take(120).collect();
                    let formatted = if dir == "me" {
                        if body.starts_with("Bạn:") || body.starts_with("You:") {
                            body
                        } else {
                            format!("Bạn: {body}")
                        }
                    } else if is_group {
                        let s = sender.trim();
                        let valid_name = !s.is_empty()
                            && !(s.len() >= 24 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                            && !s.bytes().all(|b| b.is_ascii_digit());
                        if valid_name && !body.starts_with(&format!("{s}:")) {
                            format!("{s}: {body}")
                        } else {
                            body
                        }
                    } else {
                        body
                    };
                    (formatted, ts)
                } else {
                    (r.last_text, r.last_ts)
                }
            } else {
                (r.last_text, r.last_ts)
            };
            let (last_mine, last_sender) = sender_meta
                .get(&r.id)
                .cloned()
                .unwrap_or((false, String::new()));
            let has_my_msg = last_mine || my_msg_threads.contains(&r.id);
            let alias_val = alias.unwrap_or_default();
            let pin_order = if r.pinned {
                pin_order_ids.iter().position(|p| {
                    p == &r.id
                        || p.strip_prefix('u')
                            .or_else(|| p.strip_prefix('g'))
                            .is_some_and(|rest| rest == r.id)
                })
            } else {
                None
            };
            let archived = archived_set.contains(&r.id);
            let hidden = r.hidden || hidden_set.contains(&r.id);
            let pin_protected = local_pin_ids.contains(&r.id);
            let prefix = if is_group { "g" } else { "u" };
            let prefixed = format!("{prefix}{}", r.id);
            let mut label_ids = Vec::new();
            for lb in &label_state.labels {
                if lb.conversations.iter().any(|c| c == &r.id || c == &prefixed) {
                    label_ids.push(lb.id);
                }
            }
            let is_friend = !is_group
                && !is_oa
                && !is_cloud
                && friend_set
                    .as_ref()
                    .map_or(true, |set| set.contains(&r.id));
            Thread {
                id: r.id,
                name,
                alias: alias_val,
                last,
                avatar: r.avatar,
                group: is_group,
                oa: is_oa,
                cloud: is_cloud,
                is_friend,
                member_avatars: r.member_avatars,
                derived: false,
                unread: r.unread.max(0),
                last_ts,
                presence: String::new(),
                pinned: r.pinned,
                pin_order,
                muted,
                hidden,
                archived,
                last_mine,
                has_my_msg,
                last_sender,
                label_ids,
                member: r.member_count,
                last_reaction: None,
                pin_protected,
            }
        })
        .collect();
    sort_threads(&mut out);
    out
}

/// Phiên bản bất đồng bộ của `threads_local_instant` chạy trên blocking pool
/// để không chạm khoá SQLite trên luồng UI chính.
pub async fn threads_local_instant_async() -> Vec<Thread> {
    tokio::task::spawn_blocking(threads_local_instant)
        .await
        .unwrap_or_default()
}

pub async fn threads() -> Result<Vec<Thread>, String> {
    // Đẩy toàn bộ nạp danh sách hội thoại + SQLite sang worker pool Tokio để KHÔNG BAO GIỜ
    // chặn luồng giao diện chính (tránh đơ khung hình khi nạp danh sách lớn).
    tokio::spawn(threads_inner())
        .await
        .map_err(|e| e.to_string())?
}

fn aux_thread_cache() -> &'static Mutex<(String, Vec<String>, Vec<String>, Vec<String>)> {
    static AUX_THREAD_CACHE: OnceLock<
        Mutex<(String, Vec<String>, Vec<String>, Vec<String>)>,
    > = OnceLock::new();
    AUX_THREAD_CACHE.get_or_init(|| Mutex::new((String::new(), Vec::new(), Vec::new(), Vec::new())))
}

async fn threads_inner() -> Result<Vec<Thread>, String> {
    let (threads, pins, hidden_res, archived_res, labels_res) = tokio::join!(
        core().threads(),
        core().get_pin_conversations(),
        core().get_hidden_conversations(),
        core().get_archived_conversations(),
        core().get_conversation_labels(),
    );
    let vals = threads?;

    let me_uid = core().current_uid().unwrap_or_default();
    let aux_lock = aux_thread_cache();

    let pins_ok = pins.is_ok();
    let parsed_pins: Option<Vec<String>> = pins.ok().map(|v| {
        let mut out = Vec::new();
        for list in [
            v.get("conversations")
                .or_else(|| v.pointer("/data/conversations"))
                .or_else(|| v.get("data"))
                .and_then(|x| x.as_array()),
            v.get("otherTabConvs")
                .or_else(|| v.pointer("/data/otherTabConvs"))
                .and_then(|x| x.as_array()),
        ]
        .into_iter()
        .flatten()
        {
            for x in list {
                if let Some(s) = x.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    if !out.iter().any(|p| p == s) {
                        out.push(s.to_string());
                    }
                }
            }
        }
        out
    });
    let (parsed_hidden, parsed_hidden_pin): (Option<Vec<String>>, Option<String>) =
        match hidden_res {
            Ok(v) => {
                let pin = extract_hidden_pin_hash(&v);
                (
                    Some(extract_id_list(
                        &v,
                        &["threads", "hidden_convers", "conversations", "data"],
                    )),
                    pin,
                )
            }
            Err(_) => (None, None),
        };
    let parsed_archived: Option<Vec<String>> = archived_res
        .ok()
        .map(|v| extract_id_list(&v, &["ids", "items", "conversations", "threads", "data"]));

    let hidden_ok = parsed_hidden.is_some();
    let archived_ok = parsed_archived.is_some();
    // Giữ bản gần nhất theo `me_uid` nếu các API phụ (pin / hidden / archived / labels) tạm lỗi
    // để tránh hàng loạt thẻ trên sidebar bị nháy mất ghim, mất nhãn màu hoặc nhảy tab.
    let (pin_ids, hidden_ids, archived_ids) = if let Ok(mut g) = aux_lock.lock() {
        if g.0 != me_uid {
            *g = (me_uid.clone(), Vec::new(), Vec::new(), Vec::new());
        }
        if let Some(v) = parsed_pins {
            g.1 = v;
        }
        if let Some(v) = parsed_hidden {
            g.2 = v;
        } else if g.2.is_empty() {
            g.2 = core().db.server_hidden_ids().into_iter().collect();
        }
        if let Some(v) = parsed_archived {
            g.3 = v;
        } else if g.3.is_empty() {
            // Khi mở app ngoại tuyến hoặc API archived tạm lỗi ở lần gọi đầu, nạp lại danh sách đã lưu cục bộ.
            g.3 = core().db.server_archived_ids().into_iter().collect();
        }
        (g.1.clone(), g.2.clone(), g.3.clone())
    } else {
        (
            parsed_pins.unwrap_or_default(),
            parsed_hidden.unwrap_or_else(|| core().db.server_hidden_ids().into_iter().collect()),
            parsed_archived
                .unwrap_or_else(|| core().db.server_archived_ids().into_iter().collect()),
        )
    };
    if pins_ok {
        core().sync_pinned_flags(&pin_ids);
    }
    if archived_ok {
        core().db.sync_archived_ids(&archived_ids);
    }
    // Trạng thái tắt thông báo đã được `core().threads()` đồng bộ chuẩn (lọc hết hạn +
    // chuẩn hoá id) vào `v["muted"]` và `db.server_muted_ids()`.
    let server_muted = core().db.server_muted_ids();
    let mute_ids: Vec<String> = Vec::new();
    let label_state = match labels_res {
        Ok(v) => {
            let st = parse_labels_value(&v);
            if let Ok(mut g) = labels_cache().lock() {
                *g = st.clone();
            }
            if let Ok(json_str) = serde_json::to_string(&st) {
                core().db.set_setting("server_conv_labels", &json_str);
            }
            st
        }
        Err(_) => {
            let cached = cached_labels();
            if cached.labels.is_empty() {
                LabelState {
                    version: 0,
                    labels: default_label_palette(),
                }
            } else {
                cached
            }
        }
    };
    // Đồng bộ cờ hidden + PIN server vào SQLite TRƯỚC khi nạp `local_pin_ids`
    // để lượt đầu tiên đã có `pin_protected` đúng cho hội thoại ẩn từ mobile
    // (#190) và gỡ cờ cũ của hội thoại đã bỏ ẩn trên mobile (#191). Chỉ khi
    // API hidden thành công — lỗi tạm thời giữ nguyên fallback cache.
    if hidden_ok {
        core().sync_hidden_flags(&hidden_ids, parsed_hidden_pin.as_deref());
    }
    // Mật mã ẩn cục bộ (4 chữ số): hội thoại ẩn có mật mã mới hiện ở search.
    let local_pin_ids: std::collections::HashSet<String> = core()
        .thread_pin_ids()
        .into_iter()
        .collect();

    let mut out: Vec<Thread> = vals
        .iter()
        .map(|v| {
            let mut t = thread_from_value(v, &pin_ids, &mute_ids);
            if !t.group && !t.oa && !t.cloud {
                // Chỉ tin trạng thái `"online"` từ nguồn chuẩn (`/api/social/profile/lastOnline`
                // hoặc WS `online_status` có TTL), KHÔNG tự tổng hợp chấm xanh từ `lastActionTime`
                // của `getfriends` vì dễ lệch múi/trễ và bỏ qua cài đặt ẩn trạng thái hoạt động.
                if let Some(cached) = cached_friend_presence(&t.id) {
                    t.presence = cached.unwrap_or_default();
                } else {
                    let last_act = num_of(v, "last_active");
                    if let Some(p) = format_last_online(last_act).filter(|s| s != "online") {
                        t.presence = p;
                    } else {
                        t.presence.clear();
                    }
                }
            }
            if hidden_ok {
                // Danh sách server là chân lý: kể cả trường hợp gỡ ẩn (xoá
                // `hidden=true` cũ từ cache) lẫn đặt ẩn.
                t.hidden = hidden_ids.iter().any(|h| h == &t.id);
            }
            t.pin_protected = t.hidden && local_pin_ids.contains(&t.id);
            if archived_ids.iter().any(|a| a == &t.id) {
                t.archived = true;
            }
            let prefix = if t.group { "g" } else { "u" };
            let prefixed = format!("{prefix}{}", t.id);
            for lb in &label_state.labels {
                if lb.conversations.iter().any(|c| c == &t.id || c == &prefixed) {
                    t.label_ids.push(lb.id);
                }
            }
            t
        })
        .filter(|t| !t.id.is_empty())
        .collect();

    // Vật chất hoá các hội thoại ĐÃ GHIM trên server nhưng chưa có trong `friends`/`groups`/`get-last-msgs`
    // (vd. người lạ, OA, hoặc hội thoại chưa kịp đồng bộ) để hội thoại ghim không bao giờ biến mất.
    let mut missing_pin_users: Vec<String> = Vec::new();
    let mut missing_pins: Vec<(String, bool, usize)> = Vec::new();
    for (idx, raw) in pin_ids.iter().enumerate() {
        let (raw_id, is_group) = if let Some(g) = raw.strip_prefix('g') {
            (g.to_string(), true)
        } else if let Some(u) = raw.strip_prefix('u') {
            (u.to_string(), false)
        } else {
            (raw.clone(), false)
        };
        if raw_id.is_empty() || out.iter().any(|t| t.id == raw_id) {
            continue;
        }
        if !is_group {
            missing_pin_users.push(raw_id.clone());
        }
        missing_pins.push((raw_id, is_group, idx));
    }
    if !missing_pins.is_empty() {
        let mut user_meta: HashMap<String, (String, String)> = HashMap::new();
        if !missing_pin_users.is_empty() {
            let profs = core().user_profiles_bulk(&missing_pin_users).await;
            for (uid, p) in profs {
                let name = p
                    .get("displayName")
                    .or_else(|| p.get("zaloName"))
                    .or_else(|| p.get("name"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let av = p
                    .get("avatar")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                user_meta.insert(uid, (name, av));
            }
        }
        for (raw_id, is_group, idx) in missing_pins {
            let (name, avatar) = if is_group {
                match core().group_info(&raw_id).await {
                    Ok(g) => (
                        str_of(&g, "name"),
                        str_of(&g, "avatar"),
                    ),
                    Err(_) => (String::new(), String::new()),
                }
            } else {
                user_meta.remove(&raw_id).unwrap_or_default()
            };
            let display_name = if !name.is_empty() {
                name
            } else if is_group {
                format!("Nhóm {raw_id}")
            } else if raw_id.len() > 4 {
                format!("Người dùng …{}", &raw_id[raw_id.len() - 4..])
            } else {
                raw_id.clone()
            };
            let archived = archived_ids.iter().any(|a| a == &raw_id);
            let muted = server_muted.contains(&raw_id);
            let hidden = hidden_ids.iter().any(|h| h == &raw_id);
            out.push(Thread {
                id: raw_id,
                name: display_name,
                avatar,
                group: is_group,
                pinned: true,
                pin_order: Some(idx),
                muted,
                hidden,
                archived,
                derived: true,
                ..Default::default()
            });
        }
    }

    let friend_ids: Vec<String> = out
        .iter()
        .filter(|t| t.is_friend)
        .map(|t| t.id.clone())
        .collect();
    core().db.save_server_friend_ids(&friend_ids);

    sort_threads(&mut out);
    Ok(out)
}

/// Sắp xếp danh sách hội thoại:
/// 1) Hội thoại ghim lên đầu (giữ đúng thứ tự ghim server `pin_order`).
/// 2) Không ẩn trước ẩn.
/// 3) Tin nhắn cuối mới nhất (`last_ts`) giảm dần.
/// 4) Tie-breaker ổn định theo tên + id.
pub fn sort_threads(list: &mut [Thread]) {
    list.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| {
                if a.pinned && b.pinned {
                    a.pin_order
                        .unwrap_or(usize::MAX)
                        .cmp(&b.pin_order.unwrap_or(usize::MAX))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then(a.hidden.cmp(&b.hidden))
            .then(b.last_ts.cmp(&a.last_ts))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// Tra cứu tên hội thoại tức thì từ SQLite cục bộ (hỗ trợ thông báo desktop
/// và fallback hiển thị khi cache RAM chưa có hội thoại).
pub fn thread_name_from_db(tid: &str) -> Option<String> {
    if tid.trim().is_empty() {
        return None;
    }
    core().db.conversation_name(tid)
}

pub fn is_thread_muted_in_db(tid: &str) -> bool {
    let t = tid.trim();
    if t.is_empty() {
        return false;
    }
    if core().db.server_muted_ids().contains(t) {
        return true;
    }
    core()
        .db
        .conversations()
        .into_iter()
        .find(|c| c.id == t)
        .map(|c| c.muted)
        .unwrap_or(false)
}

fn parse_mentions_value(raw: &Value) -> Vec<MentionSpan> {
    let owned_arr;
    let arr: &[Value] = match raw {
        Value::Array(a) => a.as_slice(),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Vec::new();
            }
            match serde_json::from_str::<Value>(trimmed) {
                Ok(Value::Array(a)) => {
                    owned_arr = a;
                    owned_arr.as_slice()
                }
                _ => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let uid = match obj.get("uid") {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        let parse_usize = |val: Option<&Value>| -> Option<usize> {
            match val {
                Some(Value::Number(n)) => n.as_u64().map(|x| x as usize),
                Some(Value::String(s)) => s.trim().parse::<usize>().ok(),
                _ => None,
            }
        };
        let Some(pos) = parse_usize(obj.get("pos")) else {
            continue;
        };
        let Some(len) = parse_usize(obj.get("len")) else {
            continue;
        };
        if uid.is_empty() || len == 0 {
            continue;
        }
        out.push(MentionSpan { uid, pos, len });
    }
    out.sort_by(|a, b| a.pos.cmp(&b.pos).then_with(|| b.len.cmp(&a.len)));
    out.dedup();
    out
}

fn extract_mentions(v: &Value, c: &Value) -> Vec<MentionSpan> {
    if let Some(raw) = c.get("mentions") {
        let spans = parse_mentions_value(raw);
        if !spans.is_empty() {
            return spans;
        }
    }
    if let Some(raw) = c.pointer("/propertyExt/mentions") {
        let spans = parse_mentions_value(raw);
        if !spans.is_empty() {
            return spans;
        }
    }
    if let Some(Value::String(s)) = c.get("propertyExt") {
        let ext = parse_jsonish(s);
        if let Some(raw) = ext.get("mentions") {
            let spans = parse_mentions_value(raw);
            if !spans.is_empty() {
                return spans;
            }
        }
    }
    if let Some(raw) = v.get("mentions") {
        let spans = parse_mentions_value(raw);
        if !spans.is_empty() {
            return spans;
        }
    }
    Vec::new()
}

/// Kiểm tra payload `content` có chứa trường mà UI đọc trực tiếp từ `Message.raw`
/// (quote, ảnh/media/album, poll, reminder, decor, link gợi ý, highlight hệ thống).
fn raw_needed_by_ui(raw: &str) -> bool {
    const UI_KEYS: &[&str] = &[
        "quote",
        "href",
        "oriUrl",
        "thumb",
        "groupLayoutId",
        "decorInfo",
        "templateId=11397",
        "action.group.create.reminder",
        "msginfo.actionlist",
        "poll",
        "creator",
        "recommened.link",
        "duration",
        "voiceDuration",
        "width",
        "height",
        "params",
        "highlight",
    ];
    UI_KEYS.iter().any(|k| raw.contains(k))
}

/// Cắt gọn các chuỗi JSON/HTML `content` khổng lồ (> 2 KiB, thường là OA/ZInstant/Ecard
/// đã được phân tích đầy đủ vào `Message.rich`) khỏi RAM trong khi vẫn giữ nguyên trên SQLite.
fn compact_raw_for_ram(content: String, has_rich: bool) -> String {
    if has_rich && content.len() > 2048 && !raw_needed_by_ui(&content) {
        String::new()
    } else {
        content
    }
}

fn quote_fallback_for_media_type(cli_msg_type: i64, media_type: &str) -> &'static str {
    match cli_msg_type {
        31 => "[Tin nhắn thoại]",
        32 | 37 => "[Hình ảnh]",
        36 => "[Sticker]",
        38 => "[Danh thiếp]",
        40 => "[Liên kết]",
        43 => "[Vị trí]",
        44 => "[Video]",
        46 => "[Tệp]",
        49 => "[GIF]",
        52 | 61 => "[Nội dung chia sẻ]",
        _ => match media_type {
            "chat.voice" | "chat.voice.msg" | "voice" => "[Tin nhắn thoại]",
            "chat.photo" | "chat.doodle" | "photo" | "image" => "[Hình ảnh]",
            "chat.sticker" | "sticker" => "[Sticker]",
            "chat.contact" | "chat.vcard" | "contact" => "[Danh thiếp]",
            "chat.recommended" | "chat.link" | "link" => "[Liên kết]",
            "chat.location" | "chat.location.new" | "location" => "[Vị trí]",
            "chat.video" | "chat.video.msg" | "chat.video.live.msg" | "video" => "[Video]",
            "share.file" | "chat.file" | "file" => "[Tệp]",
            "chat.gif" | "gif" => "[GIF]",
            "chat.webcontent" | "chat.webcontent.v2" => "[Nội dung chia sẻ]",
            _ => "",
        },
    }
}

/// Nhận diện chuỗi JSON thô (`{"phone":...,"qrCodeUrl":...}` hoặc mảng object)
/// để không bao giờ hiển thị nhầm payload kỹ thuật làm nội dung bong bóng, quote hay preview.
pub fn looks_like_raw_json(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 2 {
        return false;
    }
    let is_obj = t.starts_with('{') && t.ends_with('}');
    let is_arr = t.starts_with('[') && t.ends_with(']') && t.contains("\":");
    if !is_obj && !is_arr {
        return false;
    }
    serde_json::from_str::<Value>(t)
        .map(|v| v.is_object() || v.is_array())
        .unwrap_or(false)
}

/// Phân tích sẵn thông tin trích dẫn (`quote` / `quoted` / `reply`) từ JSON `content`.
pub fn parse_quote_meta(content: &Value) -> Option<QuoteMeta> {
    let raw = content
        .get("quote")
        .or_else(|| content.get("quoted"))
        .or_else(|| content.get("reply"))?;
    let owned_obj;
    let obj = match raw {
        Value::Object(_) => raw,
        Value::String(s) => {
            let t = s.trim();
            if !t.starts_with('{') {
                return None;
            }
            owned_obj = serde_json::from_str::<Value>(t).ok()?;
            if !owned_obj.is_object() {
                return None;
            }
            &owned_obj
        }
        _ => return None,
    };

    let text = |keys: &[&str]| -> String {
        for k in keys {
            if let Some(v) = obj.get(*k) {
                match v {
                    Value::String(s) if !s.trim().is_empty() => return s.trim().to_string(),
                    Value::Number(n) => return n.to_string(),
                    _ => {}
                }
            }
        }
        String::new()
    };

    let owner = text(&["owner", "ownerName", "fromD", "name", "username"]);
    let owner_id = text(&["ownerId", "fromUid", "qmsgOwner"]);
    let msg_id = text(&["globalMsgId", "msgId", "qmsgId"]);
    let cli_id = text(&["cliMsgId", "qmsgCliId", "clientId"]);
    let cli_msg_type = obj
        .get("cliMsgType")
        .or_else(|| obj.get("qmsgType"))
        .and_then(|v| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok()))
        .unwrap_or(0);
    let mut media_type = text(&["mediaType", "cliMsgType", "qmsgType", "msgType"]);

    let att_v: Option<Value> = match obj.get("attach") {
        Some(Value::String(s)) if !s.trim().is_empty() => {
            serde_json::from_str::<Value>(s.trim()).ok()
        }
        Some(v @ Value::Object(_)) => Some(v.clone()),
        _ => None,
    };

    let mut thumb = text(&["thumb"]);
    if thumb.is_empty() {
        if let Some(av) = att_v.as_ref() {
            thumb = av
                .get("thumb")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
        }
    }
    if media_type.is_empty() {
        if let Some(av) = att_v.as_ref() {
            media_type = av
                .get("mediaType")
                .or_else(|| av.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
        }
    }

    let mut msg = text(&["msg", "text", "message", "content", "partialQuote"]);
    let is_structured_quote =
        cli_msg_type != 0 || !media_type.is_empty() || att_v.is_some() || msg.contains("qrCodeUrl");
    if is_structured_quote && looks_like_raw_json(&msg) {
        let jv = parse_jsonish(&msg);
        let extracted = str_of(&jv, "caption");
        msg = if !extracted.trim().is_empty() && !looks_like_raw_json(&extracted) {
            extracted.trim().to_string()
        } else {
            String::new()
        };
    }
    if msg.is_empty() {
        let cand = text(&["title", "description"]);
        if !looks_like_raw_json(&cand) {
            msg = cand;
        }
    }
    if msg.is_empty() {
        if let Some(av) = att_v.as_ref() {
            let cand = av
                .get("title")
                .or_else(|| av.get("description"))
                .or_else(|| av.get("href"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if !looks_like_raw_json(&cand) {
                msg = cand;
            }
        }
    }
    if msg.is_empty() {
        let fb = quote_fallback_for_media_type(cli_msg_type, &media_type);
        if !fb.is_empty() {
            msg = fb.to_string();
        }
    }

    let ts = match obj
        .get("ts")
        .or_else(|| obj.get("time"))
        .or_else(|| obj.get("msgTime"))
    {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    };

    if owner.is_empty()
        && owner_id.is_empty()
        && msg.is_empty()
        && ts == 0
        && msg_id.is_empty()
        && cli_id.is_empty()
        && thumb.is_empty()
    {
        return None;
    }

    Some(QuoteMeta {
        owner,
        owner_id,
        msg,
        msg_id,
        cli_id,
        ts,
        thumb,
        media_type,
    })
}

/// Parse JSON content thô thành `Message` cho lớp hiển thị (pub cho test UI).
pub fn message_from_row(v: &Value) -> Message {
    let kind = str_of(v, "msg_type");
    let content = str_of(v, "content");
    let c = parse_jsonish(&content);
    let mut text = str_of(v, "text");
    let mut attachment: Option<Attachment> = None;
    let mut sticker: Option<(i64, i64)> = None;

    // RTF / ZStyle (`action: "rtf"` + `params.styles[]` / nền ZStyle): giải mã trước RichCard.
    // Truyền thêm cột `text` làm fallback vì DB nén đã lược bỏ `title`/`text` lặp lại khỏi JSON `content`.
    let rtf = zalo_app::rtf::parse_rtf_with_fallback(&content, &text);

    // OA/ZInstant/action-list: giải mã model rich (đệ quy JSON lồng). Chat
    // text thường không vào đây; `rich_from_content` tự trả None khi content
    // không phải JSON/decodable hoặc là RTF.
    let mut rich = if rtf.is_some() {
        None
    } else {
        match kind.as_str() {
            "chat.webcontent"
            | "chat.webcontent.v2"
            | "webchat"
            | "chat.list.action"
            | "chat.list"
            | "msginfo.actionlist"
            | "chat.ecard"
            | "chat.recommended"
            | "15"
            | "24"
            | "52"
            | "53"
            | "61" => zalo_app::rich::rich_from_content(&kind, &content),
            k if k.starts_with("chat.list.")
                || k.starts_with("chat.oa")
                || k.starts_with("oa.") =>
            {
                zalo_app::rich::rich_from_content(&kind, &content)
            }
            _ => None,
        }
    };
    // Thẻ ZInstant chỉ chứa đoạn chữ thuần (không banner/logo/nút/thẻ con/link):
    // hạ xuống tin chữ thường để hiện bong bóng chữ như Zalo Web/điện thoại (#166).
    // Chỉ áp cho nguồn ZinstantLocal (đã qua template/data_url) — thẻ webcontent OA
    // thường giữ nguyên rich card như trước.
    if let Some(r) = rich.as_ref() {
        let text_only = r.source == zalo_app::rich::RichSource::ZinstantLocal
            && r.title.trim().is_empty()
            && r.subtitle.trim().is_empty()
            && r.banner.is_empty()
            && r.logo.is_empty()
            && r.logo_dark.is_none()
            && r.banner_dark.is_none()
            && r.data_url.is_empty()
            && r.links.is_empty()
            && r.cards.is_empty()
            && r.greeting.is_none()
            && !r.blocks.is_empty()
            && r.blocks.iter().all(|b| {
                matches!(
                    b,
                    zalo_app::rich::RichBlock::Paragraph(_)
                        | zalo_app::rich::RichBlock::Heading(_)
                )
            });
        if text_only {
            let flat = r
                .blocks
                .iter()
                .filter_map(|b| match b {
                    zalo_app::rich::RichBlock::Paragraph(i)
                    | zalo_app::rich::RichBlock::Heading(i) => {
                        let s = i.plain().to_string();
                        (!s.trim().is_empty()).then_some(s)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            if !flat.trim().is_empty() {
                text = flat;
                rich = None;
            }
        }
    }
    // Nếu thẻ OA/ZInstant chưa có tiêu đề (hoặc chỉ có nhãn giữ chỗ "Thẻ Zalo")
    // nhưng cột `text` đã có tiêu đề thật từ preview/sync → dùng ngay làm tiêu đề.
    if let Some(r) = rich.as_mut() {
        let trimmed = text.trim();
        let usable = !trimmed.is_empty()
            && !matches!(
                trimmed,
                "[Tin nhắn]" | "[Ảnh]" | "[Hình ảnh]" | "[Tệp]" | "[Sticker]" | "[Video]" | "[GIF]"
            );
        if usable && (r.title.trim().is_empty() || r.title.trim() == "Thẻ Zalo") {
            r.title = trimmed.to_string();
        }
    }

    match kind.as_str() {
        "chat.photo" | "chat.doodle" | "chat.gif" | "chat.video.msg" | "chat.video" | "chat.video.live.msg" => {
            let mut thumb = str_of(&c, "thumb");
            let is_photo = matches!(kind.as_str(), "chat.photo" | "chat.doodle");
            let params_obj: Option<Value> = match c.get("params") {
                Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
                Some(v @ Value::Object(_)) => Some(v.clone()),
                _ => None,
            };
            let pick_http = |v: Option<&Value>, k: &str| -> String {
                v.and_then(|o| o.get(k))
                    .and_then(|x| x.as_str())
                    .map(str::trim)
                    .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
                    .unwrap_or("")
                    .to_string()
            };
            if thumb.is_empty() {
                thumb = pick_http(params_obj.as_ref(), "thumb");
                if thumb.is_empty() {
                    thumb = pick_http(params_obj.as_ref(), "thumbUrl");
                }
            }
            // Với ảnh (`chat.photo`/`chat.doodle`): ưu tiên URL HD gốc (`hdUrl` / `params.hd` /
            // `oriUrl` / `rawUrl`) trước `href` để Lightbox & Tải về luôn nhận ảnh sắc nét nhất
            // (tránh tải nhầm bản nén `f20-zpc` khi đã có bản HD `b-f11-zpc`).
            let mut href = if is_photo {
                let mut best = pick_http(Some(&c), "hdUrl");
                if best.is_empty() {
                    best = pick_http(params_obj.as_ref(), "hd");
                }
                if best.is_empty() {
                    best = pick_http(params_obj.as_ref(), "hdUrl");
                }
                if best.is_empty() {
                    best = pick_http(Some(&c), "oriUrl");
                }
                if best.is_empty() {
                    best = pick_http(params_obj.as_ref(), "oriUrl");
                }
                if best.is_empty() {
                    best = pick_http(Some(&c), "rawUrl");
                }
                if best.is_empty() {
                    best = pick_http(params_obj.as_ref(), "rawUrl");
                }
                if best.is_empty() {
                    best = str_of(&c, "href");
                }
                best
            } else {
                let mut h = str_of(&c, "href");
                if h.is_empty() {
                    h = str_of(&c, "hdUrl");
                }
                if h.is_empty() {
                    h = str_of(&c, "rawUrl");
                }
                if h.is_empty() {
                    h = pick_http(params_obj.as_ref(), "fileUrl");
                }
                if h.is_empty() {
                    h = pick_http(params_obj.as_ref(), "videoUrl");
                }
                if h.is_empty() {
                    h = pick_http(params_obj.as_ref(), "href");
                }
                if h.is_empty() {
                    h = pick_http(params_obj.as_ref(), "url");
                }
                h
            };
            if href.is_empty() && content.starts_with("http") {
                href = content.clone();
            }
            let is_gif = kind == "chat.gif";
            let url = if is_gif && href.to_ascii_lowercase().ends_with(".gif") {
                href.clone()
            } else if !thumb.is_empty() {
                thumb.clone()
            } else {
                href.clone()
            };
            // GIF: thumbnail `.p` trên CDN không phải ảnh động chuẩn →
            // preview dùng chính file .gif: `Img` render URL gốc giữ animation
            // (đường thumbnail gdk-pixbuf chỉ lấy khung đầu).
            let thumb = if is_gif && url.to_ascii_lowercase().ends_with(".gif") {
                url.clone()
            } else {
                thumb
            };
            let raw_title = str_of(&c, "title");
            let raw_desc = {
                let d = str_of(&c, "description");
                if looks_like_raw_json(&d) { String::new() } else { d }
            };
            let caption = [raw_title.as_str(), raw_desc.as_str(), text.as_str()]
                .into_iter()
                .map(str::trim)
                .find(|s| {
                    !s.is_empty()
                        && !looks_like_raw_json(s)
                        && !matches!(
                            *s,
                            "[Ảnh]"
                                | "[Hình ảnh]"
                                | "[Video]"
                                | "[GIF]"
                                | "[Hình vẽ]"
                                | "[Tin nhắn]"
                        )
                })
                .unwrap_or("")
                .to_string();
            attachment = Some(Attachment {
                kind: if is_gif {
                    "gif".into()
                } else if matches!(kind.as_str(), "chat.video.msg" | "chat.video" | "chat.video.live.msg") {
                    "video".into()
                } else {
                    "image".into()
                },
                url,
                href: href.clone(),
                thumb: if thumb.is_empty() {
                    href.clone()
                } else {
                    thumb
                },
                title: if kind == "chat.doodle" {
                    String::new()
                } else if !caption.is_empty() {
                    caption.clone()
                } else {
                    text.clone()
                },
                size: 0,
                detail: if !caption.is_empty() { caption } else { raw_desc },
                ..Default::default()
            });
        }
        // `share.file` (nhận từ Zalo khác) và `chat.file` (ZaNeik tự gửi qua
        // upload) cùng shape content `{href, title, params}` — trước đây thiếu
        // `chat.file` → rơi text thô "[Tệp]". `chat.video` đi nhánh media trên.
        "share.file" | "chat.file" => {
            let params = match c.get("params") {
                Some(Value::String(s)) => parse_jsonish(s),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => Value::Null,
            };
            let title = str_of(&c, "title");
            let href = str_of(&c, "href");
            // Title trống hoặc là placeholder label → lấy tên file từ path href.
            let title = if title.is_empty() || title.starts_with('[') {
                let from_text = text.trim();
                let from_text = if from_text.starts_with('[') { "" } else { from_text };
                let path = href.split(['?', '#']).next().unwrap_or("");
                let from_href = path
                    .rsplit('/')
                    .find(|s| !s.is_empty() && s.contains('.'))
                    .unwrap_or("")
                    .to_string();
                if !from_text.is_empty() {
                    from_text.to_string()
                } else {
                    from_href
                }
            } else {
                title
            };
            let file_desc = {
                let d = str_of(&c, "description");
                if looks_like_raw_json(&d) { String::new() } else { d }
            };
            let (is_folder, file_count) = parse_zalo_folder_meta(&params);
            attachment = Some(Attachment {
                kind: if kind == "chat.video" { "video".into() } else { "file".into() },
                url: href.clone(),
                thumb: str_of(&c, "thumb"),
                href: href.clone(),
                title,
                size: num_of(&params, "fileSize").max(num_of(&params, "totalSize")),
                detail: file_desc,
                is_folder,
                file_count,
            });
        }
        "chat.sticker" => {
            let s = c.get("sticker").unwrap_or(&c);
            let id = num_of(s, "id");
            let cat = num_of(s, "catId").max(num_of(s, "cateId"));
            if id > 0 {
                sticker = Some((id, cat));
            }
        }
        "chat.voice" | "chat.voice.msg" => {
            let params = match c.get("params") {
                Some(Value::String(s)) => parse_jsonish(s),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => Value::Null,
            };
            // Ưu tiên bản M4A trong params; fallback lần lượt sang href / voiceUrl / url.
            let v_url = [
                str_of(&params, "m4a"),
                str_of(&c, "href"),
                str_of(&c, "voiceUrl"),
                str_of(&c, "url"),
                str_of(&params, "href"),
                str_of(&params, "voiceUrl"),
                str_of(&params, "url"),
            ]
            .into_iter()
            .map(|s| s.trim().to_string())
            .find(|s| !s.is_empty())
            .unwrap_or_default();
            let raw_dur = num_of(&c, "duration")
                .max(num_of(&c, "length"))
                .max(num_of(&params, "duration"))
                .max(num_of(&params, "length"));
            attachment = Some(Attachment {
                kind: "voice".into(),
                url: v_url.clone(),
                thumb: String::new(),
                href: v_url,
                title: text.clone(),
                size: raw_dur,
                detail: String::new(),
                ..Default::default()
            });
        }
        "chat.location" | "chat.location.new" => {
            let params = match c.get("params") {
                Some(Value::String(s)) => parse_jsonish(s),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => Value::Null,
            };
            let lat = params
                .get("latitude")
                .or_else(|| c.get("latitude"))
                .and_then(|x| x.as_f64().or_else(|| x.as_str()?.trim().parse().ok()));
            let lng = params
                .get("longitude")
                .or_else(|| c.get("longitude"))
                .and_then(|x| x.as_f64().or_else(|| x.as_str()?.trim().parse().ok()));
            let addr = [
                str_of(&c, "address"),
                str_of(&c, "description"),
                str_of(&c, "title"),
                text.clone(),
            ]
            .into_iter()
            .find(|s| !s.trim().is_empty() && s.trim() != "[Vị trí]" && !looks_like_raw_json(s))
            .unwrap_or_else(|| "Vị trí được chia sẻ".into());
            let (maps_url, coords) = match (lat, lng) {
                (Some(la), Some(lo)) if la.abs() <= 90.0 && lo.abs() <= 180.0 => (
                    format!("https://www.google.com/maps/search/?api=1&query={la:.6},{lo:.6}"),
                    format!("{la:.5}, {lo:.5}"),
                ),
                _ => (String::new(), String::new()),
            };
            attachment = Some(Attachment {
                kind: "location".into(),
                url: maps_url,
                thumb: str_of(&c, "thumb"),
                href: coords.clone(),
                title: addr,
                size: 0,
                detail: coords,
                ..Default::default()
            });
        }
        "chat.recommended" | "chat.link" | "chat.webcontent" | "chat.contact" | "chat.vcard" => {
            let action = str_of(&c, "action");
            let action_low = action.to_ascii_lowercase();
            let raw_title = str_of(&c, "title");
            let params = match c.get("params") {
                Some(Value::String(s)) => parse_jsonish(s),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => Value::Null,
            };
            let is_call_msg = action_low.contains("call")
                || raw_title.eq_ignore_ascii_case("sendBubbleMessage")
                || raw_title.eq_ignore_ascii_case("sendGroupCallMessage")
                || (kind == "chat.recommended"
                    && (params.get("calltype").is_some()
                        || params.get("callType").is_some()
                        || params.get("callId").is_some()
                        || params.get("call_id").is_some()));
            if is_call_msg {
                let ct = params
                    .get("calltype")
                    .or_else(|| params.get("callType"))
                    .or_else(|| params.get("type"))
                    .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                    .unwrap_or(0);
                let is_group_action = action_low.contains("groupcall")
                    || raw_title.eq_ignore_ascii_case("sendGroupCallMessage")
                    || params.get("groupId").is_some();
                let is_video = matches!(ct, 1 | 3 | 6);
                let base_action = if !action.is_empty() {
                    action
                } else if is_group_action {
                    "recommened.groupcall".to_string()
                } else {
                    "recommened.calltime".to_string()
                };
                let detail = if is_video {
                    format!("{base_action}|video")
                } else {
                    base_action
                };
                let title = if is_group_action {
                    if is_video {
                        "Cuộc gọi video nhóm".into()
                    } else {
                        "Cuộc gọi nhóm".into()
                    }
                } else if text.is_empty()
                    || text == "[Cuộc gọi]"
                    || text == "sendBubbleMessage"
                    || text == "sendGroupCallMessage"
                {
                    "Cuộc gọi".into()
                } else {
                    text.clone()
                };
                rich = None;
                attachment = Some(Attachment {
                    kind: "call".into(),
                    url: String::new(),
                    thumb: String::new(),
                    href: String::new(),
                    title,
                    size: num_of(&params, "duration"),
                    detail,
                    ..Default::default()
                });
            } else if action.eq_ignore_ascii_case("recommened.user")
                || action.eq_ignore_ascii_case("recommend.user")
                || kind == "chat.contact"
                || kind == "chat.vcard"
            {
                let desc_raw = str_of(&c, "description");
                let desc_v = parse_jsonish(&desc_raw);
                let phone = {
                    let p = str_of(&desc_v, "phone");
                    if !p.is_empty() { p } else { str_of(&params, "phone") }
                };
                let qr = {
                    let q = str_of(&desc_v, "qrCodeUrl");
                    if !q.is_empty() { q } else { str_of(&params, "qrCodeUrl") }
                };
                let caption = {
                    let cap = str_of(&desc_v, "caption");
                    if !cap.is_empty() { cap } else { str_of(&params, "caption") }
                };
                let mut uid = match c.get("params") {
                    Some(Value::String(s)) if !looks_like_raw_json(s) => s.trim().to_string(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                };
                if uid.is_empty() || uid == "0" {
                    uid = str_of(&desc_v, "uid");
                }
                if uid.is_empty() || uid == "0" {
                    uid = str_of(&desc_v, "gUid");
                }
                if uid.is_empty() || uid == "0" {
                    uid = str_of(&params, "uid");
                }
                if uid.is_empty() || uid == "0" {
                    uid = str_of(&params, "gUid");
                }
                let name = {
                    let t = str_of(&c, "title");
                    if t.is_empty() || looks_like_raw_json(&t) {
                        "Danh thiếp".into()
                    } else {
                        t
                    }
                };
                if !caption.trim().is_empty() && !looks_like_raw_json(&caption) {
                    text = caption;
                } else if looks_like_raw_json(&text)
                    || text.trim().starts_with("[Danh thiếp]")
                    || text.trim() == "Danh thiếp"
                {
                    // Cột `text` cũ từ sync/live từng lưu nhầm JSON `{"phone":...,"qrCodeUrl":...}`
                    // hoặc nhãn "[Danh thiếp] <Tên>": xoá sạch để không lặp/rò rỉ vào thân thẻ danh thiếp.
                    text.clear();
                }
                rich = None;
                attachment = Some(Attachment {
                    kind: "contact".into(),
                    url: qr,
                    thumb: str_of(&c, "thumb"),
                    href: uid,
                    title: name,
                    size: 0,
                    detail: phone,
                    ..Default::default()
                });
            } else if action.eq_ignore_ascii_case("zinstant.bankcard") {
                let data_url = params
                    .pointer("/pcItem/data_url")
                    .or_else(|| params.pointer("/item/data_url"))
                    .or_else(|| params.pointer("/bubbleItem/data_url"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let custom_msg = params
                    .pointer("/customMsg/msg")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                rich = None;
                attachment = Some(Attachment {
                    kind: "bank".into(),
                    url: data_url,
                    thumb: String::new(),
                    href: String::new(),
                    title: "Tài khoản ngân hàng".into(),
                    size: 0,
                    detail: custom_msg,
                    ..Default::default()
                });
            } else {
                let thumb = str_of(&c, "thumb");
                let href = str_of(&c, "href");
                if !href.is_empty() || !thumb.is_empty() {
                    // Nếu `chat.recommended` đã giải mã được bảng ZNS / thẻ con nhiều mục thì giữ rich.
                    let keep_structured_rich = rich.as_ref().is_some_and(|r| {
                        r.blocks
                            .iter()
                            .any(|b| matches!(b, zalo_app::rich::RichBlock::Table(_)))
                            || r.cards.len() > 1
                    });
                    if !keep_structured_rich && kind == "chat.recommended" {
                        rich = None;
                    }
                    let user_msg_title = str_of(&c, "title");
                    let media_title = str_of(&params, "mediaTitle");
                    let desc = {
                        let d = str_of(&c, "description");
                        if looks_like_raw_json(&d) { String::new() } else { d }
                    };
                    let src_host = str_of(&params, "src");
                    // Với `recommened.link`: `content.title` là NỘI DUNG TIN NHẮN người dùng gõ
                    // (kèm @mention, URL, xuống dòng `\n`), còn `params.mediaTitle` là TIÊU ĐỀ thẻ link.
                    // Nếu người dùng đã xoá text thô (chỉ gửi thẻ preview) và sync/máy chủ tự gán
                    // `content.title` hoặc `text` trùng với `mediaTitle`/`description` (kể cả khi bị gộp
                    // `\n\n` thành `" "` hay cắt ngắn `...`) hoặc mang nhãn giữ chỗ `[Liên kết]`, xoá sạch
                    // `text` để không hiển thị mô tả/tiêu đề phía trên ảnh preview.
                    let same_copy = |a: &str, b: &str| -> bool {
                        let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
                        let na = norm(a);
                        let nb = norm(b);
                        if na.is_empty() || nb.is_empty() {
                            return false;
                        }
                        if na == nb {
                            return true;
                        }
                        let sa = na.trim_end_matches("...").trim_end_matches('…').trim();
                        let sb = nb.trim_end_matches("...").trim_end_matches('…').trim();
                        let mc = sa.chars().count().min(sb.chars().count());
                        mc >= 20 && (sa.starts_with(sb) || sb.starts_with(sa))
                    };
                    let is_link_placeholder = |s: &str| {
                        matches!(s.trim(), "[Liên kết]" | "[Link]")
                    };
                    let title_matches_card = same_copy(&user_msg_title, &media_title)
                        || same_copy(&user_msg_title, &desc)
                        || is_link_placeholder(&user_msg_title);
                    let text_matches_card = same_copy(&text, &media_title)
                        || same_copy(&text, &desc)
                        || is_link_placeholder(&text);
                    if action.eq_ignore_ascii_case("recommened.link")
                        && !user_msg_title.trim().is_empty()
                        && !looks_like_raw_json(&user_msg_title)
                        && !title_matches_card
                    {
                        text = user_msg_title.clone();
                    } else if looks_like_raw_json(&text)
                        || title_matches_card
                        || text_matches_card
                    {
                        text.clear();
                    }
                    let card_title = if !media_title.is_empty() {
                        media_title
                    } else if !user_msg_title.is_empty()
                        && user_msg_title != text
                        && !looks_like_raw_json(&user_msg_title)
                    {
                        user_msg_title
                    } else if !src_host.is_empty() {
                        src_host
                    } else if !text.is_empty() && !looks_like_raw_json(&text) {
                        text.clone()
                    } else {
                        href.clone()
                    };
                    attachment = Some(Attachment {
                        kind: "link".into(),
                        url: href,
                        thumb,
                        href: String::new(),
                        title: card_title,
                        size: 0,
                        detail: desc,
                        ..Default::default()
                    });
                }
            }
        }
        "chat.undo" => {
            attachment = None;
            sticker = None;
            rich = None;
        }
        _ => {}
    }
    let text = if kind == "chat.undo" {
        "Tin nhắn đã được thu hồi".to_string()
    } else {
        text
    };
    let rtf = if kind == "chat.undo" { None } else { rtf };

    let users = v.get("reaction_users").cloned().unwrap_or(Value::Null);
    let reaction_users: HashMap<String, String> = users
        .as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(uid, name)| {
                    let name = name.as_str().unwrap_or("").trim().to_string();
                    (!name.is_empty()).then_some((uid.clone(), name))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut reactions = Vec::new();
    if let Some(map) = v.get("reactions").and_then(|x| x.as_object()) {
        for (icon, uids) in map {
            let Some(list) = uids.as_array() else {
                continue;
            };
            if list.is_empty() {
                continue;
            }
            // Giữ nguyên số lần thả lặp của cùng uid (Zalo cho phép 1 người spam nhiều lần
            // cùng 1 icon → count = tổng số lượt thả thật trên server).
            let group_uids: Vec<String> = list
                .iter()
                .filter_map(|u| u.as_str())
                .filter(|uid| !uid.is_empty())
                .map(str::to_string)
                .collect();
            if group_uids.is_empty() {
                continue;
            }
            let mut per_uid: Vec<(String, usize)> = Vec::new();
            for uid in &group_uids {
                if let Some((_, c)) = per_uid.iter_mut().find(|(u, _)| u == uid) {
                    *c += 1;
                } else {
                    per_uid.push((uid.clone(), 1));
                }
            }
            let names: Vec<String> = per_uid
                .iter()
                .map(|(uid, c)| {
                    let base = users
                        .get(uid)
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Ai đó");
                    if *c > 1 {
                        format!("{base} ×{c}")
                    } else {
                        base.to_string()
                    }
                })
                .collect();
            reactions.push(Reaction {
                icon: icon.clone(),
                emoji: reaction_emoji(icon).to_string(),
                count: group_uids.len(),
                users: names.join(", "),
                uids: group_uids,
            });
        }
    }
    reactions.sort_by(|a, b| b.count.cmp(&a.count));

    let mentions = if kind == "chat.undo" {
        Vec::new()
    } else {
        extract_mentions(v, &c)
    };
    let quote = if kind == "chat.undo" {
        None
    } else {
        parse_quote_meta(&c)
    };

    let raw = compact_raw_for_ram(content, rich.is_some());

    Message {
        id: {
            let mid = str_of(v, "msgId");
            if mid.is_empty() {
                str_of(v, "cliMsgId")
            } else {
                mid
            }
        },
        cli_id: str_of(v, "cliMsgId"),
        text,
        ts: num_of(v, "ts"),
        mine: str_of(v, "from") == "me",
        sender: str_of(v, "sender"),
        sender_uid: str_of(v, "senderUid"),
        kind,
        raw,
        attachment,
        quote,
        sticker,
        starred: bool_of(v, "starred"),
        reactions,
        reaction_users,
        mentions,
        pending: false,
        failed: false,
        retry_text: None,
        rich,
        rtf,
        delivered: bool_of(v, "delivered"),
        seen: bool_of(v, "seen") || bool_of(v, "is_seen"),
        hidden: bool_of(v, "hidden"),
    }
}

/// Chuyển payload `chat-event {type:"message"}` thành row giống `history()`.
pub fn message_from_event(v: &Value) -> Message {
    let row = json!({
        "from": v.get("from").cloned().unwrap_or(json!("them")),
        "text": v.get("text").cloned().unwrap_or(json!("")),
        "sender": v.get("sender").cloned().unwrap_or(json!("")),
        "senderUid": v
            .get("senderUid")
            .or_else(|| v.get("sender_uid"))
            .or_else(|| v.get("uidFrom"))
            .cloned()
            .unwrap_or(json!("")),
        "ts": v.get("ts").cloned().unwrap_or(json!(0)),
        "msg_type": v.get("msg_type").cloned().unwrap_or(json!("")),
        "content": v.get("content").cloned().unwrap_or(json!("")),
        "msgId": v.get("msgId").cloned().unwrap_or(json!("")),
        "cliMsgId": v.get("cliMsgId").cloned().unwrap_or(json!("")),
        "mentions": v.get("mentions").cloned().unwrap_or(Value::Null),
        "starred": false,
        "reactions": {},
    });
    message_from_row(&row)
}

/// Nạp template ZInstant HTML từ `data_url` (bất đồng bộ, timeout + cache
/// sidecar trong app data). Ok = model đã gộp HTML; Err = lỗi mạng, UI render
/// fallback cục bộ được ngay trong lúc chờ và tắt nhãn "đang tải".
pub async fn hydrate_rich(
    rich: &zalo_app::rich::RichMessage,
) -> Result<zalo_app::rich::RichMessage, String> {
    let dir = core().data_dir.join("rich-cache");
    zalo_app::rich::hydrate(rich, &dir).await
}

fn thread_msg_cache() -> &'static Mutex<HashMap<String, Vec<Message>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Vec<Message>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn older_page_cache() -> &'static Mutex<HashMap<(String, i64), Vec<Message>>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, i64), Vec<Message>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn thread_media_cache() -> &'static Mutex<HashMap<String, Media>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Media>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Hồ sơ rút gọn (tên + avatar) dùng chung cho Cảm xúc, Bình chọn, Đã xem/Đã nhận.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserMini {
    pub name: String,
    pub avatar: String,
}

fn user_mini_cache() -> &'static Mutex<HashMap<String, UserMini>> {
    static CACHE: OnceLock<Mutex<HashMap<String, UserMini>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn looks_unresolved_uid_name(name: &str, uid: &str) -> bool {
    let n = name.trim();
    if n.is_empty() || n == uid.trim() || n == "Ai đó" || n == "Người dùng" {
        return true;
    }
    if n.starts_with("Người dùng ") {
        return true;
    }
    let stripped = n.trim_end_matches('…').trim_end_matches("...");
    !stripped.is_empty() && stripped.len() >= 4 && stripped.chars().all(|c| c.is_ascii_digit())
}

fn clean_avatar_url(avatar: &str) -> String {
    let a = avatar.trim();
    if a.is_empty() || a.ends_with("/default") {
        String::new()
    } else {
        a.to_string()
    }
}

fn user_global_links() -> &'static Mutex<HashMap<String, String>> {
    static MAP: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Nạp sẵn (name, avatar) vào RAM cache dùng chung cho cả `uid` và `global`.
pub fn seed_user_mini(uid: &str, global: &str, name: &str, avatar: &str) {
    let av = clean_avatar_url(avatar);
    let nm = if looks_unresolved_uid_name(name, uid) {
        String::new()
    } else {
        name.trim().to_string()
    };
    let uid_k = uid.trim();
    let glob_k = global.trim();
    if !uid_k.is_empty() && uid_k != "0" && !glob_k.is_empty() && glob_k != "0" && uid_k != glob_k
    {
        if let Ok(mut links) = user_global_links().lock() {
            if links.len() >= 4096 {
                links.clear();
            }
            links.insert(uid_k.to_string(), glob_k.to_string());
        }
    }
    if nm.is_empty() && av.is_empty() {
        return;
    }
    if let Ok(mut map) = user_mini_cache().lock() {
        if map.len() >= 4096 {
            // Tránh xoá trắng toàn bộ cache gây nhấp nháy avatar hàng loạt khi có nhiều nhóm lớn:
            // chỉ giữ lại các mục đã có avatar hoặc thu gọn nhẹ một nửa.
            let mut keep = true;
            map.retain(|_, v| {
                keep = !keep;
                !v.avatar.is_empty() || keep
            });
            if map.len() >= 4096 {
                let mut toggle = false;
                map.retain(|_, _| {
                    toggle = !toggle;
                    toggle
                });
            }
        }
        for key in [uid.trim(), global.trim()] {
            if key.is_empty() || key == "0" {
                continue;
            }
            let entry = map.entry(key.to_string()).or_default();
            if !nm.is_empty() && entry.name.is_empty() {
                entry.name = nm.clone();
            } else if !nm.is_empty() && entry.name != nm {
                entry.name = nm.clone();
            }
            if !av.is_empty() {
                entry.avatar = av.clone();
            }
        }
    }
}

/// Đọc nhanh (tên, avatar) trong RAM cache (< 0,01ms).
pub fn cached_user_mini(uid: &str) -> Option<UserMini> {
    let key = uid.trim();
    if key.is_empty() {
        return None;
    }
    user_mini_cache()
        .lock()
        .ok()
        .and_then(|m| m.get(key).cloned())
}

/// Xoá 1 người dùng (cả `uid` lẫn `global_id` liên kết) khỏi RAM cache mini-profile.
pub fn invalidate_user_mini(uid: &str) {
    let key = uid.trim();
    if key.is_empty() {
        return;
    }
    let linked_global = user_global_links()
        .lock()
        .ok()
        .and_then(|links| links.get(key).cloned());
    if let Ok(mut map) = user_mini_cache().lock() {
        map.remove(key);
        if let Some(g) = linked_global {
            map.remove(&g);
        }
    }
}

/// Xả toàn bộ RAM cache mini-profile (khi đồng bộ lại danh sách bạn bè / alias).
pub fn clear_user_mini_cache() {
    if let Ok(mut map) = user_mini_cache().lock() {
        map.clear();
    }
    if let Ok(mut links) = user_global_links().lock() {
        links.clear();
    }
}

/// Tra cứu hàng loạt tên + avatar cho danh sách UID/globalId (dùng chung cho Cảm xúc,
/// Bình chọn, Đã xem): kiểm tra RAM cache → SQLite cục bộ → gọi batch API `user_profiles_bulk`
/// + `group_member_profiles_bulk` (thành viên nhóm ngoài danh bạ) trên worker Tokio.
pub async fn resolve_user_profiles_batch(uids: Vec<String>) -> HashMap<String, UserMini> {
    tokio::spawn(async move {
        let mut unique: Vec<String> = Vec::new();
        for u in uids {
            let t = u.trim();
            if !t.is_empty() && t != "0" && !unique.iter().any(|x| x == t) {
                unique.push(t.to_string());
            }
        }
        if unique.is_empty() {
            return HashMap::new();
        }
        let mut out: HashMap<String, UserMini> = HashMap::new();
        let mut missing: Vec<String> = Vec::new();

        // 1) RAM cache
        if let Ok(cache) = user_mini_cache().lock() {
            for id in &unique {
                if let Some(m) = cache.get(id) {
                    out.insert(id.clone(), m.clone());
                    if !looks_unresolved_uid_name(&m.name, id) && !m.avatar.is_empty() {
                        continue;
                    }
                }
                missing.push(id.clone());
            }
        } else {
            missing = unique.clone();
        }

        if missing.is_empty() {
            return out;
        }

        // 2) SQLite cục bộ (conversations + user_names) trong 1 lượt blocking duy nhất.
        let missing_local = missing.clone();
        let local_hits: HashMap<String, UserMini> = tokio::task::spawn_blocking(move || {
            let mut hits: HashMap<String, UserMini> = HashMap::new();
            let names = core().db.user_names();
            let convs = core().db.conversations();
            for c in convs {
                if missing_local.iter().any(|x| x == &c.id) {
                    let av = clean_avatar_url(&c.avatar);
                    let nm = if looks_unresolved_uid_name(&c.name, &c.id) {
                        String::new()
                    } else {
                        c.name
                    };
                    if !nm.is_empty() || !av.is_empty() {
                        hits.insert(c.id, UserMini { name: nm, avatar: av });
                    }
                }
            }
            for id in &missing_local {
                if let Some(n) = names.get(id) {
                    if !looks_unresolved_uid_name(n, id) {
                        let e = hits.entry(id.clone()).or_default();
                        if e.name.is_empty() {
                            e.name = n.trim().to_string();
                        }
                    }
                }
            }
            hits
        })
        .await
        .unwrap_or_default();

        for (id, hit) in local_hits {
            seed_user_mini(&id, "", &hit.name, &hit.avatar);
            let e = out.entry(id).or_default();
            if e.name.is_empty() && !hit.name.is_empty() {
                e.name = hit.name;
            }
            if e.avatar.is_empty() && !hit.avatar.is_empty() {
                e.avatar = hit.avatar;
            }
        }

        let need_remote: Vec<String> = missing
            .into_iter()
            .filter(|id| {
                out.get(id)
                    .map(|m| looks_unresolved_uid_name(&m.name, id) || m.avatar.is_empty())
                    .unwrap_or(true)
            })
            .collect();

        if need_remote.is_empty() {
            return out;
        }

        // 3) Batch API chuẩn Zalo: `getprofiles/v2` (hỗ trợ cả uid + globalId).
        let bulk = core().user_profiles_bulk(&need_remote).await;
        for (k, v) in bulk {
            let nm = str_of(&v, "name");
            let av = clean_avatar_url(&str_of(&v, "avatar"));
            let gid = str_of(&v, "global");
            let uid = str_of(&v, "uid");
            seed_user_mini(&k, &gid, &nm, &av);
            if !uid.is_empty() && uid != k {
                seed_user_mini(&uid, &gid, &nm, &av);
            }
            let valid_nm = !looks_unresolved_uid_name(&nm, &k);
            if valid_nm || !av.is_empty() {
                let e = out.entry(k.clone()).or_default();
                if valid_nm {
                    e.name = nm.clone();
                }
                if !av.is_empty() {
                    e.avatar = av.clone();
                }
                for alias in [uid.trim(), gid.trim()] {
                    if !alias.is_empty() && alias != "0" && alias != k {
                        let ea = out.entry(alias.to_string()).or_default();
                        if valid_nm && ea.name.is_empty() {
                            ea.name = nm.clone();
                        }
                        if !av.is_empty() && ea.avatar.is_empty() {
                            ea.avatar = av.clone();
                        }
                    }
                }
            }
        }

        // 4) Fallback thành viên nhóm ngoài danh bạ: `/api/social/group/members` + `getminiprofiles`.
        let still_missing: Vec<String> = need_remote
            .into_iter()
            .filter(|id| {
                out.get(id)
                    .map(|m| looks_unresolved_uid_name(&m.name, id) || m.avatar.is_empty())
                    .unwrap_or(true)
            })
            .collect();
        if !still_missing.is_empty() {
            let group_bulk = core().group_member_profiles_bulk(&still_missing).await;
            for (k, v) in group_bulk {
                let nm = str_of(&v, "name");
                let av = clean_avatar_url(&str_of(&v, "avatar"));
                let gid = str_of(&v, "global");
                let uid = str_of(&v, "uid");
                seed_user_mini(&k, &gid, &nm, &av);
                if !uid.is_empty() && uid != k {
                    seed_user_mini(&uid, &gid, &nm, &av);
                }
                let valid_nm = !looks_unresolved_uid_name(&nm, &k);
                if valid_nm || !av.is_empty() {
                    let e = out.entry(k.clone()).or_default();
                    if valid_nm {
                        e.name = nm.clone();
                    }
                    if !av.is_empty() {
                        e.avatar = av.clone();
                    }
                    for alias in [uid.trim(), gid.trim()] {
                        if !alias.is_empty() && alias != "0" && alias != k {
                            let ea = out.entry(alias.to_string()).or_default();
                            if valid_nm && ea.name.is_empty() {
                                ea.name = nm.clone();
                            }
                            if !av.is_empty() && ea.avatar.is_empty() {
                                ea.avatar = av.clone();
                            }
                        }
                    }
                }
            }
        }

        out.retain(|k, m| !looks_unresolved_uid_name(&m.name, k) || !m.avatar.is_empty());
        out
    })
    .await
    .unwrap_or_default()
}

/// Số tin nhắn tối đa lưu trong cache RAM mỗi hội thoại (`INITIAL_HISTORY_LIMIT + 10` = 45),
/// tránh giữ hàng nghìn tin đã cuộn ngược trong RAM vĩnh viễn.
pub const THREAD_MSG_CACHE_MAX_LEN: usize = INITIAL_HISTORY_LIMIT as usize + 10;

pub fn update_thread_msg_cache(tid: &str, msgs: &[Message]) {
    if tid.is_empty() {
        return;
    }
    if msgs.is_empty() {
        // Không bao giờ ghim mảng rỗng `[]` vào cache: lúc mới đăng nhập/đang đồng bộ,
        // `prewarm_top_threads` hoặc `history_instant` đọc SQLite trước khi sync đổ xong tin
        // sẽ làm kẹt trắng hội thoại vĩnh viễn nếu lưu `[]`.
        if let Ok(mut map) = thread_msg_cache().lock() {
            map.remove(tid);
        }
        return;
    }
    let start = msgs.len().saturating_sub(THREAD_MSG_CACHE_MAX_LEN);
    let tail = &msgs[start..];
    if let Ok(mut map) = thread_msg_cache().lock() {
        if map.len() >= 16 && !map.contains_key(tid) {
            map.clear();
        }
        map.insert(tid.to_string(), tail.to_vec());
    }
}

pub fn invalidate_thread_msg_cache(tid: &str) {
    if let Ok(mut map) = thread_msg_cache().lock() {
        map.remove(tid);
    }
    if let Ok(mut map) = older_page_cache().lock() {
        map.retain(|(t, _), _| t != tid);
    }
    if let Ok(mut map) = thread_media_cache().lock() {
        map.remove(tid);
    }
}

/// Xoá toàn bộ cache tin nhắn & media theo hội thoại (dùng sau khi đồng bộ từ điện thoại
/// đổ dữ liệu mới vào SQLite), vẫn giữ nguyên cache avatar/emoji/sticker để UI mượt.
pub fn invalidate_all_msg_caches() {
    if let Ok(mut map) = thread_msg_cache().lock() {
        map.clear();
    }
    if let Ok(mut map) = older_page_cache().lock() {
        map.clear();
    }
    if let Ok(mut map) = thread_media_cache().lock() {
        map.clear();
    }
}

/// Đọc nhanh media đã cache trong RAM (< 0,1ms) để panel phải hiện tức thì khi chuyển hội thoại.
pub fn media_cached(tid: &str) -> Option<Media> {
    thread_media_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(tid).cloned())
}

/// Nạp sẵn trước 1 trang tin cũ hơn `before_ts` vào RAM cache ở nền để khi cuộn lên nối tức thì (0ms).
pub fn prewarm_older(tid: String, before_ts: i64) {
    if tid.is_empty() || before_ts <= 0 {
        return;
    }
    if let Ok(map) = older_page_cache().lock() {
        if map.contains_key(&(tid.clone(), before_ts)) {
            return;
        }
    }
    crate::app::tokio_rt().spawn_blocking(move || {
        let Ok(vals) = core().history_local(&tid, Some(before_ts), None, OLDER_PAGE_LIMIT as u32) else {
            return;
        };
        let mut out: Vec<Message> = vals.iter().map(message_from_row).collect();
        out.sort_by_key(|m| m.ts);
        if let Ok(mut map) = older_page_cache().lock() {
            if map.len() >= 16 {
                map.clear();
            }
            map.insert((tid, before_ts), out);
        }
    });
}

/// Nạp sẵn 35 tin gần nhất của top hội thoại vào RAM cache ở nền sau khi danh sách hội thoại tải xong.
pub fn prewarm_top_threads(tids: Vec<String>) {
    if tids.is_empty() {
        return;
    }
    crate::app::tokio_rt().spawn_blocking(move || {
        for tid in tids.into_iter().take(6) {
            if tid.is_empty() {
                continue;
            }
            let already = thread_msg_cache()
                .lock()
                .map(|m| m.contains_key(&tid))
                .unwrap_or(false);
            if already {
                continue;
            }
            if let Ok(vals) = core().history_local(&tid, None, None, INITIAL_HISTORY_LIMIT) {
                let mut out: Vec<Message> = vals.iter().map(message_from_row).collect();
                out.sort_by_key(|m| m.ts);
                update_thread_msg_cache(&tid, &out);
            }
        }
    });
}

/// Xoá toàn bộ cache trong RAM của tầng UI/API khi đăng xuất hoặc đổi tài khoản.
pub fn shrink_db_memory() {
    core().db.shrink_memory();
}

pub fn clear_all_caches() {
    if let Ok(mut map) = thread_msg_cache().lock() {
        map.clear();
    }
    if let Ok(mut map) = older_page_cache().lock() {
        map.clear();
    }
    if let Ok(mut map) = thread_media_cache().lock() {
        map.clear();
    }
    if let Ok(mut map) = user_mini_cache().lock() {
        map.clear();
    }
    if let Ok(mut map) = image_cache().lock() {
        map.clear();
    }
    if let Ok(mut cache) = sticker_sprite_cache().lock() {
        cache.clear();
    }
    if let Ok(mut cache) = emoji_cells_cache().lock() {
        cache.clear();
    }
    drop_emoji_sheet();
    if let Ok(mut g) = hello_sticker_cache().lock() {
        *g = None;
    }
    if let Ok(mut map) = suggest_stickers_cache().lock() {
        map.clear();
    }
    if let Ok(mut map) = img_locks_map().lock() {
        map.retain(|_, v| std::sync::Arc::strong_count(v) > 1);
    }
    if let Ok(mut g) = labels_cache().lock() {
        *g = LabelState {
            version: 0,
            labels: default_label_palette(),
        };
    }
    if let Ok(mut g) = last_online_cache().lock() {
        g.clear();
    }
    if let Ok(mut g) = aux_thread_cache().lock() {
        *g = (String::new(), Vec::new(), Vec::new(), Vec::new());
    }
    if let Ok(mut g) = send2me_id_cache().lock() {
        *g = None;
    }
}

/// Số tin nhắn nạp mỗi trang khi cuộn lên xem lịch sử cũ (`history_before` / `prewarm_older`).
pub const OLDER_PAGE_LIMIT: usize = 45;

/// Số lượng tin nhắn nạp ban đầu khi mở hội thoại (đủ lấp >2 viewport,
/// mở nhóm nặng tức thì; cuộn lên trên sẽ phân trang mượt qua `history_before`).
pub const INITIAL_HISTORY_LIMIT: u32 = 35;

/// Đọc lịch sử tức thì CHỈ TỪ RAM CACHE (0ms, tuyệt đối không chặn UI thread bằng SQLite).
pub fn history_cached_only(tid: &str) -> Option<Vec<Message>> {
    thread_msg_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(tid).cloned())
}

/// Đọc lịch sử tức thì (< 1ms): ưu tiên cache RAM, hụt thì đọc thẳng SQLite cục bộ
/// (không chờ bất kỳ request HTTP nào). Chỉ nên gọi từ luồng nền hoặc khi đã biết cache nóng.
pub fn history_instant(tid: &str) -> Result<Vec<Message>, String> {
    if let Ok(map) = thread_msg_cache().lock() {
        if let Some(hit) = map.get(tid) {
            return Ok(hit.clone());
        }
    }
    let vals = core().history_local(tid, None, None, INITIAL_HISTORY_LIMIT)?;
    let mut out: Vec<Message> = vals.iter().map(message_from_row).collect();
    out.sort_by_key(|m| m.ts);
    update_thread_msg_cache(tid, &out);
    Ok(out)
}

/// Đọc lại SQLite cục bộ bỏ qua RAM cache (dùng sau khi có tin realtime/reaction/sync).
pub fn history_local_fresh(tid: &str) -> Result<Vec<Message>, String> {
    let vals = core().history_local(tid, None, None, INITIAL_HISTORY_LIMIT)?;
    let mut out: Vec<Message> = vals.iter().map(message_from_row).collect();
    out.sort_by_key(|m| m.ts);
    update_thread_msg_cache(tid, &out);
    Ok(out)
}

/// Phiên bản chạy trên blocking pool của `history_local_fresh` để không chặn luồng UI chính.
pub async fn history_local_fresh_async(tid: &str) -> Result<Vec<Message>, String> {
    let tid = tid.to_string();
    tokio::task::spawn_blocking(move || history_local_fresh(&tid))
        .await
        .map_err(|e| e.to_string())?
}

/// Đồng bộ nền lịch sử nhóm + reaction cũ từ server; trả `Some(list)` nếu SQLite có
/// tin nhắn mới hoặc khác bản cũ để UI cập nhật êm.
pub async fn sync_history_remote(tid: &str) -> Result<Option<Vec<Message>>, String> {
    let tid = tid.to_string();
    tokio::spawn(async move {
        let touched = core().sync_history_remote(&tid, INITIAL_HISTORY_LIMIT).await?;
        let resolved = core().resolve_unknown_senders(Some(&tid), 80).await;
        if !touched && resolved == 0 {
            return Ok(None);
        }
        let fresh = history_local_fresh(&tid)?;
        Ok(Some(fresh))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[allow(dead_code)]
pub async fn history(tid: &str) -> Result<Vec<Message>, String> {
    let vals = core().history(tid, None, None, INITIAL_HISTORY_LIMIT).await?;
    let mut out: Vec<Message> = vals.iter().map(message_from_row).collect();
    out.sort_by_key(|m| m.ts);
    update_thread_msg_cache(tid, &out);
    Ok(out)
}

/// Nạp thêm tin cũ hơn mốc `before_ts` (phân trang ngược — ưu tiên lấy từ RAM pre-warm 0ms,
/// rồi tự pre-warm sẵn trang cũ kế tiếp ở nền).
pub async fn history_before(tid: &str, before_ts: i64) -> Result<Vec<Message>, String> {
    if before_ts > 0 {
        // Phải nhả khoá `older_page_cache` TRƯỚC khi gọi `prewarm_older` (tránh tự deadlock mutex!).
        let cached = older_page_cache()
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&(tid.to_string(), before_ts)));
        if let Some(hit) = cached {
            if let Some(next_oldest) = hit
                .first()
                .map(|m| m.ts)
                .filter(|&t| t > 0 && t < before_ts)
            {
                prewarm_older(tid.to_string(), next_oldest);
            }
            return Ok(hit);
        }
    }
    let tid_s = tid.to_string();
    let tid_pw = tid_s.clone();
    let out = tokio::task::spawn_blocking(move || {
        let vals = core().history_local(
            &tid_s,
            if before_ts > 0 { Some(before_ts) } else { None },
            None,
            OLDER_PAGE_LIMIT as u32,
        )?;
        let mut out: Vec<Message> = vals.iter().map(message_from_row).collect();
        out.sort_by_key(|m| m.ts);
        Ok::<Vec<Message>, String>(out)
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Some(next_oldest) = out.first().map(|m| m.ts).filter(|&t| t > 0 && (before_ts <= 0 || t < before_ts)) {
        prewarm_older(tid_pw, next_oldest);
    }
    Ok(out)
}

/// Nạp thêm tin mới hơn mốc `after_ts` (phân trang xuôi sau khi nhảy tìm kiếm FTS5 về quá khứ).
pub async fn history_newer(tid: &str, after_ts: i64) -> Result<Vec<Message>, String> {
    let tid_s = tid.to_string();
    crate::app::tokio_rt()
        .spawn_blocking(move || {
            let vals = core().history_local(
                &tid_s,
                None,
                if after_ts > 0 { Some(after_ts) } else { None },
                OLDER_PAGE_LIMIT as u32,
            )?;
            let mut out: Vec<Message> = vals.iter().map(message_from_row).collect();
            out.sort_by_key(|m| m.ts);
            Ok::<Vec<Message>, String>(out)
        })
        .await
        .map_err(|e| e.to_string())?
}

/// Nhảy thẳng tới cửa sổ tin nhắn quanh `target_ts` trong SQLite (`read_conn`),
/// trả về `(messages_sorted_asc, has_older, has_newer)`.
pub async fn history_around(
    tid: &str,
    target_ts: i64,
    before: usize,
    after: usize,
) -> Result<(Vec<Message>, bool, bool), String> {
    let tid_s = tid.to_string();
    tokio::task::spawn_blocking(move || {
        let (vals, has_older, has_newer) = core().history_around(&tid_s, target_ts, before, after)?;
        let mut out: Vec<Message> = vals.iter().map(message_from_row).collect();
        out.sort_by_key(|m| m.ts);
        Ok::<(Vec<Message>, bool, bool), String>((out, has_older, has_newer))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn sent_ids(v: &Value) -> (String, String) {
    let val_to_str = |x: &Value| -> String {
        match x {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        }
    };
    let cli = v.get("clientId").map(val_to_str).unwrap_or_default();
    let mid = v
        .get("msgId")
        .or_else(|| v.pointer("/msg/data/msgId"))
        .or_else(|| v.pointer("/msg/msgId"))
        .map(val_to_str)
        .unwrap_or_default();
    (cli, mid)
}

/// Trả (clientId, msgId) của tin vừa gửi.
pub async fn send_text(tid: &str, text: &str) -> Result<(String, String), String> {
    let v = core().send_text(tid, text).await?;
    invalidate_thread_msg_cache(tid);
    Ok(sent_ids(&v))
}

/// Gửi kèm trích dẫn (shape quote theo PC; backend có thể từ chối nếu chưa verify).
pub async fn send_text_quote(
    tid: &str,
    text: &str,
    quote: Value,
) -> Result<(String, String), String> {
    let v = core().send_text_with(tid, text, Some(quote), None).await?;
    invalidate_thread_msg_cache(tid);
    Ok(sent_ids(&v))
}

/// Gửi tin nhắn văn bản có định dạng RTF (`textProperties.styles`) + tuỳ chọn trích dẫn.
pub async fn send_text_styled(
    tid: &str,
    text: &str,
    quote: Option<Value>,
    styles: Option<Value>,
) -> Result<(String, String), String> {
    send_text_full(tid, text, quote, None, styles).await
}

/// Gửi tin nhắn văn bản kèm trích dẫn, nhắc tên nhóm có cấu trúc (`mentionInfo` UTF-16) và RTF styles.
pub async fn send_text_full(
    tid: &str,
    text: &str,
    quote: Option<Value>,
    mentions: Option<Value>,
    styles: Option<Value>,
) -> Result<(String, String), String> {
    let v = core()
        .send_text_with_styles(tid, text, quote, mentions, styles)
        .await?;
    invalidate_thread_msg_cache(tid);
    Ok(sent_ids(&v))
}

pub fn cancel_pending_text(client_id: i64) {
    core().cancel_pending_text(client_id);
}

pub fn is_pending_text_cancelled(client_id: i64) -> bool {
    core().is_pending_text_cancelled(client_id)
}

pub async fn send_pending_text(
    text: &str,
    pending: &PendingText,
) -> Result<(String, bool), String> {
    if current_session_gen() != pending.session_gen {
        return Err("Phiên đăng nhập đã thay đổi".into());
    }
    if is_pending_text_cancelled(pending.client_id) {
        return Err("Tin nhắn đã bị huỷ".into());
    }
    let (v, without_quote) = core()
        .send_text_with_id(
            &pending.thread_id,
            text,
            pending.client_id,
            pending.quote.clone(),
            pending.mentions.clone(),
            pending.styles.clone(),
        )
        .await?;
    invalidate_thread_msg_cache(&pending.thread_id);
    Ok((sent_ids(&v).1, without_quote))
}

pub async fn mark_seen(tid: &str) -> Result<(), String> {
    let cfg = crate::system::window_state::settings();
    if cfg.hide_delivered && cfg.hide_seen {
        tracing::debug!("[privacy] blocked deliveredv2 + seenv2 for thread={tid}");
        return Ok(());
    }
    let tid = tid.to_string();
    tokio::spawn(async move {
        if !cfg.hide_delivered {
            core().mark_delivered(&tid, &[]).await.ok();
        } else {
            tracing::debug!("[privacy] blocked deliveredv2 for thread={tid}");
        }
        if !cfg.hide_seen {
            core().mark_seen(&tid, &[]).await.map(|_| ())
        } else {
            tracing::debug!("[privacy] blocked seenv2 for thread={tid}");
            Ok(())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Gửi ACK Đã nhận (`deliveredv2`) ở nền khi có tin nhắn mới đến qua WS
/// (tôn trọng cài đặt Riêng tư `hide_delivered`).
pub async fn mark_delivered_bg(tid: &str) {
    if crate::system::window_state::settings().hide_delivered {
        tracing::debug!("[privacy] blocked background deliveredv2 for thread={tid}");
        return;
    }
    let _ = core().mark_delivered(tid, &[]).await;
}

/// Watermark trạng thái Đã nhận / Đã xem của từng người nhận trong hội thoại.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MsgStatusEntry {
    pub uid: String,
    pub name: String,
    pub avatar: String,
    pub seen_msg_id: i64,
    pub deliver_msg_id: i64,
    pub updated_ts: i64,
}

fn parse_status_entries(v: &Value) -> Vec<MsgStatusEntry> {
    arr_of(v, "entries")
        .iter()
        .filter_map(|e| {
            let uid = str_of(e, "uid");
            if uid.is_empty() {
                return None;
            }
            Some(MsgStatusEntry {
                uid,
                name: str_of(e, "name"),
                avatar: str_of(e, "avatar"),
                seen_msg_id: num_of(e, "seenMsgId"),
                deliver_msg_id: num_of(e, "deliverMsgId"),
                updated_ts: num_of(e, "updatedTs"),
            })
        })
        .collect()
}

/// Đọc ngay watermark Đã xem / Đã nhận đã lưu trong SQLite (không chờ mạng).
pub fn get_msg_status_cached(tid: &str) -> Vec<MsgStatusEntry> {
    parse_status_entries(&core().get_msg_status_cached(tid))
}

/// Gọi API server (`getStatusMsg` 1-1 / nhóm) lấy danh sách watermark mới nhất.
pub async fn get_msg_status(tid: &str, member_ids: &[String]) -> Result<Vec<MsgStatusEntry>, String> {
    let v = core().get_msg_status(tid, member_ids).await?;
    Ok(parse_status_entries(&v))
}

/// Đọc trạng thái cài đặt tài khoản Zalo `display_seen_status` trên máy chủ Zalo.
pub async fn get_account_display_seen() -> Result<bool, String> {
    core().get_account_display_seen().await
}

/// Bật/tắt cài đặt tài khoản Zalo `display_seen_status` (`1` = hiện, `0` = ẩn) trên máy chủ Zalo.
pub async fn set_account_display_seen(show: bool) -> Result<(), String> {
    core().set_account_display_seen(show).await
}

/// Phân loại danh sách người Đã xem, Đã nhận & Chưa xem cho một tin nhắn
/// (so sánh `globalMsgId`: `msg_id <= seen_msg_id` → Đã xem; `msg_id <= deliver_msg_id` → Đã nhận).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MsgReceiptReport {
    pub overall: &'static str,
    pub seen: Vec<MsgStatusEntry>,
    pub delivered: Vec<MsgStatusEntry>,
    pub unseen: Vec<MsgStatusEntry>,
}

pub fn classify_msg_receipts(
    m: &Message,
    entries: &[MsgStatusEntry],
    my_uid: &str,
    peer_name: &str,
    peer_avatar: &str,
    is_group: bool,
    group_members: &[GroupMember],
) -> MsgReceiptReport {
    let msg_num = m.id.trim().parse::<i64>().unwrap_or(0);
    let member_map: HashMap<&str, &GroupMember> = group_members
        .iter()
        .filter(|gm| !gm.uid.is_empty())
        .map(|gm| (gm.uid.as_str(), gm))
        .collect();
    let sender_uid = m.sender_uid.trim();
    let sender_name = m.sender.trim();
    let is_excluded = |uid: &str, name: &str| -> bool {
        if uid.is_empty() || uid == "0" {
            return true;
        }
        if !my_uid.is_empty() && uid == my_uid {
            return true;
        }
        if !m.mine {
            if !sender_uid.is_empty() && uid == sender_uid {
                return true;
            }
            if sender_uid.is_empty() && !sender_name.is_empty() && !name.is_empty() && name == sender_name {
                return true;
            }
        }
        false
    };

    let mut seen = Vec::new();
    let mut delivered = Vec::new();
    let mut accounted: std::collections::HashSet<String> = std::collections::HashSet::new();
    for e in entries {
        let mut item = e.clone();
        if let Some(gm) = member_map.get(item.uid.as_str()) {
            if item.name.trim().is_empty() && !gm.name.trim().is_empty() {
                item.name = gm.name.clone();
            }
            if item.avatar.trim().is_empty() && !gm.avatar.trim().is_empty() {
                item.avatar = gm.avatar.clone();
            }
        }
        if is_excluded(&item.uid, item.name.trim()) {
            continue;
        }
        if item.name.trim().is_empty() && !is_group && !peer_name.trim().is_empty() {
            item.name = peer_name.to_string();
        }
        if item.avatar.trim().is_empty() && !is_group && !peer_avatar.trim().is_empty() {
            item.avatar = peer_avatar.to_string();
        }
        if item.name.trim().is_empty() {
            item.name = "Thành viên".to_string();
        }
        if msg_num > 0 && item.seen_msg_id > 0 && msg_num <= item.seen_msg_id {
            accounted.insert(item.uid.clone());
            seen.push(item);
        } else if msg_num > 0 && item.deliver_msg_id > 0 && msg_num <= item.deliver_msg_id {
            accounted.insert(item.uid.clone());
            delivered.push(item);
        }
    }

    let mut unseen = Vec::new();
    if is_group {
        for gm in group_members {
            if accounted.contains(&gm.uid) || is_excluded(&gm.uid, gm.name.trim()) {
                continue;
            }
            unseen.push(MsgStatusEntry {
                uid: gm.uid.clone(),
                name: if gm.name.trim().is_empty() {
                    "Thành viên".to_string()
                } else {
                    gm.name.clone()
                },
                avatar: gm.avatar.clone(),
                seen_msg_id: 0,
                deliver_msg_id: 0,
                updated_ts: 0,
            });
        }
    }

    let overall = if m.failed {
        "Gửi thất bại"
    } else if m.pending {
        "Đang gửi…"
    } else if !seen.is_empty() || m.seen {
        "Đã xem"
    } else if !delivered.is_empty() || m.delivered || !m.mine {
        "Đã nhận"
    } else {
        "Đã gửi"
    };
    MsgReceiptReport {
        overall,
        seen,
        delivered,
        unseen,
    }
}

/// Đánh dấu thread đã đọc ở máy này: reset số chưa đọc trong registry + đẩy
/// mốc đọc. Gọi khi mở/focus thread (kể cả khi `mark_seen` lỗi) để số đếm
/// cục bộ khớp với những gì người dùng thực sự đã xem.
pub async fn clear_unread_local(tid: &str) {
    core().mark_thread_read(tid);
}

/// Chỉ xoá số chưa đọc cục bộ khi `msg_ts` đạt mốc tin mới nhất trong SQLite,
/// tránh replay tin cũ của chính mình xoá nhầm unread của các tin mới hơn.
pub async fn clear_unread_local_if_latest(tid: &str, msg_ts: i64) {
    let tid = tid.to_string();
    let _ = tokio::task::spawn_blocking(move || {
        core().db.mark_thread_read_if_latest(&tid, msg_ts);
    })
    .await;
}

pub async fn typing(tid: &str) {
    if crate::system::window_state::settings().hide_typing {
        return;
    }
    let _ = core().typing_start(tid).await;
}

pub async fn typing_stop(tid: &str) {
    if crate::system::window_state::settings().hide_typing {
        return;
    }
    let _ = core().typing_stop(tid).await;
}

pub async fn react(tid: &str, mid: &str, cid: &str, emoji: &str) -> Result<(), String> {
    let res = core().send_reaction(tid, mid, cid, emoji).await.map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res
}

pub async fn recall(tid: &str, mid: &str, cid: &str) -> Result<(), String> {
    let res = core().recall_message(tid, mid, cid).await.map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res
}

pub async fn delete_for_me(
    tid: &str,
    mid: &str,
    cid: &str,
    owner_uid: &str,
) -> Result<(), String> {
    let res = core()
        .delete_message(tid, mid, cid, owner_uid, true)
        .await
        .map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res
}

pub async fn pin(
    tid: &str,
    mid: &str,
    cid: &str,
    sender_uid: &str,
    sender_name: &str,
    text: &str,
    msg_type: &str,
) -> Result<(), String> {
    core()
        .pin_message(
            tid,
            mid,
            cid,
            sender_uid,
            sender_name,
            text,
            if msg_type.is_empty() { "text" } else { msg_type },
            "",
            2,
            1,
        )
        .await
        .map(|_| ())
}
