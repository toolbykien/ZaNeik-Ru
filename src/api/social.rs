use super::*;
use super::media::{num_or_str_str, StrNonEmpty};

pub async fn call_invite(peer_uid: &str, video: bool) -> Result<Value, String> {
    zalo_app::call::invite(&shared().core, peer_uid, video).await
}

pub async fn call_accept_with_options(
    call_id: &str,
    cam_start_off: bool,
) -> Result<Value, String> {
    zalo_app::call::accept_with_options(&shared().core, call_id, cam_start_off).await
}

pub async fn call_decline(call_id: &str) -> Result<Value, String> {
    zalo_app::call::decline(&shared().core, call_id).await
}

pub async fn call_hangup(call_id: &str) -> Result<Value, String> {
    zalo_app::call::hangup(shared().core.as_ref(), call_id).await
}

pub async fn call_mute(call_id: &str, muted: bool) -> Result<Value, String> {
    zalo_app::call::mute(shared().core.as_ref(), call_id, muted).await
}

pub async fn call_speaker_off(off: bool) -> Result<Value, String> {
    zalo_app::call::set_speaker_off(&shared().core, off).await
}

pub async fn call_camera(on: bool) -> Result<Value, String> {
    zalo_app::call::set_camera(&shared().core, on).await
}

pub async fn call_set_audio_device(
    input: Option<String>,
    output: Option<String>,
) -> Result<Value, String> {
    zalo_app::call::set_audio_device(&shared().core, input, output).await
}

pub fn list_audio_devices() -> (Vec<(String, String)>, Vec<(String, String)>) {
    zalo_app::call::list_audio_devices()
}

pub fn default_audio_devices() -> (String, String) {
    zalo_app::call::default_audio_devices(&shared().core)
}

pub fn saved_audio_device_prefs() -> (String, String) {
    zalo_app::call::saved_audio_device_prefs(&shared().core)
}

pub fn saved_video_device_pref() -> String {
    zalo_app::call::saved_video_device_pref(&shared().core)
}

pub fn list_video_devices() -> Vec<(String, String, bool)> {
    zalo_app::call::list_video_devices()
}

pub fn default_video_device() -> String {
    zalo_app::call::default_video_device(&shared().core)
}

pub fn set_video_device(path: &str) {
    zalo_app::call::set_video_device(&shared().core, path);
}

pub async fn group_set_video_device(path: String) -> Result<Value, String> {
    zalo_app::call::set_video_device(&shared().core, &path);
    zalo_app::group_engine::restart_camera_if_on(&shared().core).await
}

/// Thư mục chứa ảnh dán tạm từ clipboard (`<data_dir>/paste`).
pub fn paste_dir() -> std::path::PathBuf {
    shared().core.data_dir.join("paste")
}

pub fn rich_cache_dir() -> std::path::PathBuf {
    shared().core.data_dir.join("rich-cache")
}

// ---------------------------------------------------------------------------
// Cuộc gọi nhóm
// ---------------------------------------------------------------------------

pub async fn group_start(
    conv_id: &str,
    name: &str,
    avatar: &str,
    video: bool,
    member_ids: Option<&[String]>,
) -> Result<Value, String> {
    let info = group_info(conv_id).await;
    // Đối chiếu ZWC `group.js`: `12433/12434` BẮT BUỘC nhận `userId` dạng số 18–19 chữ số (`m.uid`),
    // TUYỆT ĐỐI KHÔNG gửi `globalId` 32 ký tự chữ-số (server trả err=114 và không đổ chuông).
    let members: Vec<(String, String, String)> = info
        .members
        .iter()
        .filter(|m| !m.uid.trim().is_empty())
        .filter(|m| match member_ids {
            None => true,
            Some(ids) => {
                ids.is_empty()
                    || ids
                        .iter()
                        .any(|i| i == &m.uid || (!m.global.is_empty() && i == &m.global))
            }
        })
        .map(|m| (m.uid.trim().to_string(), m.name.clone(), m.avatar.clone()))
        .collect();
    zalo_app::group_engine::start(&shared().core, conv_id, name, avatar, video, &members).await
}

pub async fn group_accept(call_id: &str) -> Result<Value, String> {
    zalo_app::group_engine::accept(&shared().core, call_id).await
}

pub async fn group_decline(call_id: &str) -> Result<Value, String> {
    zalo_app::group_engine::decline(&shared().core, call_id).await
}

pub async fn group_hangup() -> Result<Value, String> {
    zalo_app::group_engine::hangup(&shared().core).await
}

pub async fn group_mute(muted: bool) -> Result<Value, String> {
    zalo_app::group_engine::set_muted(&shared().core, muted).await
}

pub async fn group_camera(on: bool) -> Result<Value, String> {
    zalo_app::group_engine::set_camera(&shared().core, on).await
}

pub async fn group_speaker_off(off: bool) -> Result<Value, String> {
    zalo_app::group_engine::set_speaker_off(&shared().core, off).await
}

pub async fn group_set_audio_device(
    input: Option<String>,
    output: Option<String>,
) -> Result<Value, String> {
    zalo_app::group_engine::set_audio_device(&shared().core, input, output).await
}

pub async fn group_screen_share(on: bool) -> Result<Value, String> {
    zalo_app::group_engine::set_screen_share(&shared().core, on).await
}

pub async fn call_screen_share(on: bool) -> Result<Value, String> {
    zalo_app::call_engine::set_screen_share(&shared().core, on).await
}

pub async fn group_invite_call(user_ids: &[String]) -> Result<Value, String> {
    zalo_app::group_engine::invite_members(&shared().core, user_ids).await
}

pub async fn group_rejoin(
    call_id: &str,
    group_id: &str,
    host_id: &str,
    name: &str,
    avatar: &str,
    video: bool,
) -> Result<Value, String> {
    zalo_app::group_engine::rejoin(&shared().core, call_id, group_id, host_id, name, avatar, video)
        .await
}

/// Parse một row JSON backend thành `Thread` (pure để test): ghim/mute theo
/// id trần lẫn prefix `g`/`u`, cờ nhóm/OA/cloud/derived và sĩ số nhóm persist.
pub(super) fn thread_from_value(v: &Value, pin_ids: &[String], mute_ids: &[String]) -> Thread {
    let id = str_of(v, "id");
    let group = bool_of(v, "group");
    let prefix = if group { "g" } else { "u" };
    let prefixed = format!("{prefix}{id}");
    let pin_order = pin_ids
        .iter()
        .position(|p| p == &id || p == &prefixed);
    let member_avatars: Vec<String> = v
        .get("memberAvatars")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::trim))
                .filter(|s| !s.is_empty() && !s.ends_with("/default"))
                .take(4)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Thread {
        pinned: pin_order.is_some() || bool_of(v, "pinned"),
        pin_order,
        muted: bool_of(v, "muted") || mute_ids.iter().any(|m| m == &id),
        hidden: bool_of(v, "hidden"),
        archived: bool_of(v, "archived"),
        last_mine: bool_of(v, "lastMine"),
        has_my_msg: bool_of(v, "hasMyMsg") || bool_of(v, "lastMine"),
        last_sender: str_of(v, "lastSender"),
        label_ids: Vec::new(),
        last_ts: num_of(v, "lastTs"),
        unread: num_of(v, "unread"),
        pin_protected: false,
        avatar: {
            let a = str_of(v, "avatar");
            if a.is_empty() {
                str_of(v, "avt")
            } else {
                a
            }
        },
        group,
        oa: bool_of(v, "oa"),
        member: num_of(v, "member"),
        cloud: bool_of(v, "cloud"),
        is_friend: bool_of(v, "isFriend"),
        member_avatars,
        derived: bool_of(v, "derived"),
        presence: str_of(v, "presence"),
        last: str_of(v, "last"),
        alias: str_of(v, "alias"),
        name: str_of(v, "name"),
        id,
        last_reaction: None,
    }
}

// ---------------------------------------------------------------------------
// Profile của mình (rail + self card)
// ---------------------------------------------------------------------------

/// Dữ liệu người dùng hiện tại, nạp từ `me-v2`. Mặc định rỗng — UI tự fallback
/// chữ cái đầu, không dùng ảnh/uid làm tên.
#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct MeProfile {
    pub uid: String,
    pub global: String,
    pub name: String,
    pub avatar: String,
    pub full_avatar: String,
    pub status: String,
    pub cover: String,
    pub gender: i64,
    pub sdob: String,
    pub phone: String,
}

/// Map shape phẳng từ backend (`{uid,global,name,avatar,status,...}`) thành
/// `MeProfile`. Thuần để test.
pub fn me_profile_from(v: &Value) -> MeProfile {
    MeProfile {
        uid: str_of(v, "uid"),
        global: str_of(v, "global"),
        name: str_of(v, "name"),
        avatar: str_of(v, "avatar"),
        full_avatar: str_of(v, "full_avatar"),
        status: str_of(v, "status"),
        cover: str_of(v, "cover"),
        gender: num_of(v, "gender"),
        sdob: str_of(v, "sdob"),
        phone: str_of(v, "phone"),
    }
}

/// Đọc hồ sơ cá nhân đã lưu gần nhất từ SQLite để Rail hiện ngay avatar & tên khi mở app.
pub fn cached_me_profile() -> Option<MeProfile> {
    core()
        .db
        .setting("cached_me_profile")
        .and_then(|raw| serde_json::from_str::<MeProfile>(&raw).ok())
        .filter(|m| !m.uid.is_empty() || !m.name.is_empty() || !m.avatar.is_empty())
}

pub async fn own_profile() -> MeProfile {
    match core().own_profile().await {
        Ok(v) => {
            let me = me_profile_from(&v);
            if !me.uid.is_empty() || !me.name.is_empty() || !me.avatar.is_empty() {
                if let Ok(json_str) = serde_json::to_string(&me) {
                    core().db.set_setting("cached_me_profile", &json_str);
                }
            }
            me
        }
        Err(_) => cached_me_profile().unwrap_or_default(),
    }
}

pub async fn update_own_profile(name: &str, gender: i64, dob: &str) -> Result<(), String> {
    core().update_own_profile(name, gender, dob).await.map(|_| ())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FriendItem {
    pub uid: String,
    pub name: String,
    pub zalo_name: String,
    pub avatar: String,
    pub status: String,
    pub online: bool,
    pub gender: i64,
    pub sdob: String,
    pub phone: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FriendRequest {
    pub uid: String,
    pub name: String,
    pub avatar: String,
    pub msg: String,
    pub ts: i64,
    pub incoming: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserProfileDetail {
    pub uid: String,
    pub name: String,
    pub zalo_name: String,
    pub avatar: String,
    pub full_avatar: String,
    pub cover: String,
    pub status: String,
    pub sdob: String,
    pub phone: String,
    pub gender: i64,
    pub is_friend: bool,
    pub online: bool,
    pub oa: bool,
    /// Cờ đồng bộ từ máy chủ Zalo (`isBlockFeed`) nếu payload có trả về.
    pub is_block_feed: Option<bool>,
}

pub(super) fn flag_of(v: &Value, key: &str) -> bool {
    v.get(key).and_then(|x| x.as_bool()).unwrap_or(false)
}

pub(super) fn user_profile_from(v: &Value) -> UserProfileDetail {
    UserProfileDetail {
        uid: str_of(v, "uid"),
        name: str_of(v, "name"),
        zalo_name: str_of(v, "zalo_name"),
        avatar: str_of(v, "avatar"),
        full_avatar: str_of(v, "full_avatar"),
        cover: str_of(v, "cover"),
        status: str_of(v, "status"),
        sdob: str_of(v, "sdob"),
        phone: str_of(v, "phone"),
        gender: v.get("gender").and_then(|x| x.as_i64()).unwrap_or(-1),
        is_friend: flag_of(v, "is_friend"),
        online: flag_of(v, "online"),
        oa: flag_of(v, "oa"),
        is_block_feed: v.get("is_block_feed").and_then(|x| x.as_bool()),
    }
}

pub async fn user_profile(uid: &str) -> Result<UserProfileDetail, String> {
    core().user_profile(uid).await.map(|v| user_profile_from(&v))
}

/// Map uid -> alias; có thể chạm đĩa, gọi trong `spawn_bg`.
pub fn user_aliases() -> HashMap<String, String> {
    core().cached_aliases_for_session()
}

pub async fn friends_list() -> Result<Vec<FriendItem>, String> {
    friends_list_refresh(false).await
}

pub async fn friends_list_refresh(force: bool) -> Result<Vec<FriendItem>, String> {
    let rows = core().friends_list_refresh(force).await?;
    Ok(rows
        .into_iter()
        .map(|v| FriendItem {
            uid: str_of(&v, "uid"),
            name: str_of(&v, "name"),
            zalo_name: str_of(&v, "zalo_name"),
            avatar: str_of(&v, "avatar"),
            status: str_of(&v, "status"),
            online: flag_of(&v, "online"),
            gender: num_of(&v, "gender"),
            sdob: str_of(&v, "sdob"),
            phone: str_of(&v, "phone"),
        })
        .collect())
}

pub async fn probe_all_apis() -> Value {
    core().probe_all_apis().await
}

/// Một mục sự kiện thực tế hiển thị trong Trung tâm Thông báo (`rail_tab == 2`).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct NotificationItem {
    pub id: String,
    /// `friend_req` | `friend` | `reminder` | `call` | `activity` | `unread`
    pub kind: String,
    pub thread_id: String,
    pub thread_name: String,
    pub avatar: String,
    pub title: String,
    pub body: String,
    pub ts: i64,
    pub due_ts: i64,
    pub msg_id: String,
    pub cli_id: String,
    pub missed: bool,
    pub done: bool,
    /// Khi là `friend_req`, chứa UID người gửi để thao tác Đồng ý / Từ chối ngay.
    pub action_uid: String,
}

/// Tổng hợp sự kiện thật cho màn Thông báo: lời mời kết bạn đang chờ, nhắc hẹn từ API & lịch sử,
/// cuộc gọi nhỡ/gần đây, bình chọn nhóm, bạn mới, @mention và hội thoại chưa đọc.
/// Chuẩn hoá mã nhắc hẹn cũ (`rem-api:<id>`, `rem-<id>`) về 1 khoá thống nhất `rem:<id>`
/// để trạng thái đã đọc không bị lệch giữa nhánh API và nhánh SQLite khi khởi động lại.
pub(super) fn canonical_notif_id(raw: &str) -> String {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix("rem-api:") {
        return format!("rem:{rest}");
    }
    if let Some(rest) = s.strip_prefix("rem:rem-") {
        return format!("rem:{rest}");
    }
    if let Some(rest) = s.strip_prefix("rem-") {
        return format!("rem:{rest}");
    }
    s.to_string()
}

/// Đọc trạng thái đã xem thông báo bền vững của tài khoản hiện tại từ SQLite `settings`.
pub fn load_notif_read_state() -> (i64, std::collections::HashSet<String>) {
    let seen_ts = core()
        .db
        .setting("notifs_seen_ts")
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let read_ids: std::collections::HashSet<String> = core()
        .db
        .setting("notifs_read_ids")
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|id| canonical_notif_id(&id))
        .filter(|id| !id.is_empty())
        .collect();
    (seen_ts, read_ids)
}

pub(super) static NOTIF_READ_SAVE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Lưu bền vững mốc `notifs_seen_ts` & danh sách ID thông báo đã xem vào SQLite `settings`
/// trên luồng nền `spawn_blocking` (0ms chặn luồng UI chính GPUI).
/// Luôn hợp nhất với bản đã lưu trong SQLite (lấy `max(seen_ts)` + hợp tập `read_ids`)
/// để thao tác đọc sớm trước khi hydrate không bao giờ ghi đè `notifs_seen_ts = 0` hay làm mất ID đã đọc.
pub fn save_notif_read_state(seen_ts: i64, read_ids: &std::collections::HashSet<String>) {
    let incoming: Vec<String> = read_ids
        .iter()
        .map(|id| canonical_notif_id(id))
        .filter(|id| !id.is_empty())
        .collect();
    let seq = NOTIF_READ_SAVE_SEQ
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        .wrapping_add(1);
    let expected_gen = current_session_gen();
    crate::app::tokio_rt().spawn_blocking(move || {
        if current_session_gen() != expected_gen
            || NOTIF_READ_SAVE_SEQ.load(std::sync::atomic::Ordering::SeqCst) != seq
        {
            return;
        }
        let (prev_seen, mut merged) = load_notif_read_state();
        let eff_seen = prev_seen.max(seen_ts);
        merged.extend(incoming);
        let mut vec: Vec<String> = merged.into_iter().collect();
        vec.sort();
        if vec.len() > 1024 {
            vec.drain(0..vec.len() - 1024);
        }
        core()
            .db
            .set_setting("notifs_seen_ts", &eff_seen.to_string());
        if let Ok(json) = serde_json::to_string(&vec) {
            core().db.set_setting("notifs_read_ids", &json);
        }
    });
}

/// Đọc danh sách hội thoại "Tìm gần đây" bền vững của tài khoản hiện tại từ SQLite `settings`.
pub fn load_recent_searches() -> Vec<String> {
    let mut out = Vec::new();
    let Some(raw) = core().db.setting("recent_searches") else {
        return out;
    };
    if let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) {
        for id in list {
            let clean = id.trim();
            if !clean.is_empty() && !out.iter().any(|x| x == clean) {
                out.push(clean.to_string());
                if out.len() >= 10 {
                    break;
                }
            }
        }
    }
    out
}

pub(super) static RECENT_SEARCHES_SAVE_SEQ: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Lưu bền vững danh sách "Tìm gần đây" (tối đa 10 mục) vào SQLite `settings` trên luồng nền.
/// Dùng sequence guard đơn điệu để các thao tác xoá/cập nhật liên tiếp không ghi đè ngược thứ tự.
pub fn save_recent_searches(ids: &[String]) {
    let trimmed: Vec<String> = ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(10)
        .collect();
    let Ok(json) = serde_json::to_string(&trimmed) else {
        return;
    };
    let seq = RECENT_SEARCHES_SAVE_SEQ
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        .wrapping_add(1);
    let expected_gen = current_session_gen();
    crate::app::tokio_rt().spawn_blocking(move || {
        if current_session_gen() != expected_gen
            || RECENT_SEARCHES_SAVE_SEQ.load(std::sync::atomic::Ordering::SeqCst) != seq
        {
            return;
        }
        core().db.set_setting("recent_searches", &json);
    });
}

pub async fn load_notifications(
    my_name: &str,
    threads: &[Thread],
    incoming_reqs: &[FriendRequest],
) -> Vec<NotificationItem> {
    // Chạy toàn bộ tổng hợp thông báo (API + SQLite) trên Tokio worker pool — 0ms chặn UI chính!
    let my_name = my_name.to_string();
    let threads = threads.to_vec();
    let incoming_reqs = incoming_reqs.to_vec();
    tokio::spawn(async move {
        load_notifications_inner(&my_name, &threads, &incoming_reqs).await
    })
    .await
    .unwrap_or_default()
}

pub(super) async fn load_notifications_inner(
    my_name: &str,
    threads: &[Thread],
    incoming_reqs: &[FriendRequest],
) -> Vec<NotificationItem> {
    let mut out: Vec<NotificationItem> = Vec::new();
    let mut seen = std::collections::HashSet::<String>::new();

    let lookup_thread = |tid: &str| -> (String, String) {
        threads
            .iter()
            .find(|t| t.id == tid)
            .map(|t| (t.name.clone(), t.avatar.clone()))
            .unwrap_or_default()
    };

    // 1) Lời mời kết bạn đến (live API)
    for r in incoming_reqs.iter().filter(|r| r.incoming) {
        let key = format!("freq:{}", r.uid);
        if seen.insert(key.clone()) {
            out.push(NotificationItem {
                id: key,
                kind: "friend_req".into(),
                thread_id: r.uid.clone(),
                thread_name: r.name.clone(),
                avatar: r.avatar.clone(),
                title: format!("{} muốn kết bạn", r.name),
                body: if r.msg.trim().is_empty() {
                    "Gửi lời mời kết bạn đến bạn".into()
                } else {
                    r.msg.trim().to_string()
                },
                ts: r.ts,
                action_uid: r.uid.clone(),
                ..Default::default()
            });
        }
    }

    // 2) Hội thoại chưa đọc thật (ưu tiên không muted/hidden)
    for t in threads
        .iter()
        .filter(|t| t.unread > 0 && !t.muted && !t.hidden)
    {
        let key = format!("unread:{}", t.id);
        if seen.insert(key.clone()) {
            out.push(NotificationItem {
                id: key,
                kind: "unread".into(),
                thread_id: t.id.clone(),
                thread_name: t.name.clone(),
                avatar: t.avatar.clone(),
                title: format!("{} ({} tin chưa đọc)", t.name, t.unread),
                body: if t.last.trim().is_empty() {
                    "Tin nhắn mới".into()
                } else {
                    t.last.trim().to_string()
                },
                ts: t.last_ts,
                ..Default::default()
            });
        }
    }

    // 3) Nhắc hẹn thật từ Zalo API trên tối đa 3 hội thoại gần nhất (chạy SONG SONG + timeout 1.2s)
    //    đồng thời đọc song song sự kiện SQLite (`recent_activity_events`) để tab Thông báo mở tức thì.
    let rem_targets: Vec<(String, String, String)> = threads
        .iter()
        .filter(|t| !t.oa && !t.cloud && !t.hidden)
        .take(3)
        .map(|t| (t.id.clone(), t.name.clone(), t.avatar.clone()))
        .collect();
    let mut rem_set = tokio::task::JoinSet::new();
    for (tid, tname, tav) in rem_targets {
        rem_set.spawn(async move {
            let items =
                tokio::time::timeout(std::time::Duration::from_millis(1200), reminders(&tid))
                    .await
                    .unwrap_or_default();
            (tid, tname, tav, items)
        });
    }
    let my_name_owned = my_name.to_string();
    let activity_fut = tokio::task::spawn_blocking(move || {
        core().recent_activity_events(&my_name_owned, 60)
    });
    let rem_all_fut = async move {
        let mut results = Vec::new();
        while let Some(res) = rem_set.join_next().await {
            if let Ok(item) = res {
                results.push(item);
            }
        }
        results
    };
    let (rem_results, activity_res) = tokio::join!(rem_all_fut, activity_fut);

    for (tid, tname, tav, items) in rem_results {
        for r in items {
            let key = canonical_notif_id(&format!("rem:{}", r.id));
            if r.title.trim().is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            out.push(NotificationItem {
                id: key,
                kind: "reminder".into(),
                thread_id: tid.clone(),
                thread_name: tname.clone(),
                avatar: tav.clone(),
                title: r.title,
                body: if tname.is_empty() {
                    "Nhắc hẹn".into()
                } else {
                    format!("Nhắc hẹn · {tname}")
                },
                ts: r.ts,
                due_ts: r.ts,
                ..Default::default()
            });
        }
    }

    // 4) Sự kiện thật từ SQLite (nhắc hẹn, cuộc gọi nhỡ/gần đây, bình chọn nhóm, bạn mới, @mention)
    // Bỏ qua hoạt động / @mention / cuộc gọi đến từ các hội thoại đã tắt thông báo (muted/hidden).
    for ev in activity_res.unwrap_or_default() {
        let raw_id = str_of(&ev, "id");
        let kind = str_of(&ev, "kind");
        let id = if kind == "reminder" {
            canonical_notif_id(&raw_id)
        } else {
            raw_id
        };
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let tid = str_of(&ev, "thread_id");
        let suppressed = threads
            .iter()
            .find(|t| t.id == tid)
            .map(|t| t.hidden || (t.muted && kind != "reminder"))
            .unwrap_or_else(|| kind != "reminder" && is_thread_muted_in_db(&tid));
        if suppressed {
            continue;
        }
        let (tname, tav) = lookup_thread(&tid);
        let sender = str_of(&ev, "sender");
        let display_who = if !tname.is_empty() { tname } else { sender };
        out.push(NotificationItem {
            id,
            kind,
            thread_id: tid,
            thread_name: display_who,
            avatar: tav,
            title: str_of(&ev, "title"),
            body: str_of(&ev, "body"),
            ts: num_of(&ev, "ts"),
            due_ts: num_of(&ev, "due_ts"),
            msg_id: str_of(&ev, "msg_id"),
            cli_id: str_of(&ev, "cli_id"),
            missed: flag_of(&ev, "missed"),
            done: flag_of(&ev, "done"),
            action_uid: String::new(),
        });
    }

    // Sắp xếp toàn bộ thông báo đúng theo trình tự thời gian (mới nhất lên đầu).
    out.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| a.id.cmp(&b.id)));
    out.truncate(80);
    out
}

pub async fn friend_requests_incoming() -> Result<Vec<FriendRequest>, String> {
    let rows = core().friend_requests_incoming().await?;
    Ok(rows
        .into_iter()
        .map(|v| FriendRequest {
            uid: str_of(&v, "uid"),
            name: str_of(&v, "name"),
            avatar: str_of(&v, "avatar"),
            msg: str_of(&v, "msg"),
            ts: num_of(&v, "ts"),
            incoming: flag_of(&v, "incoming"),
        })
        .collect())
}

pub async fn friend_requests_sent() -> Result<Vec<FriendRequest>, String> {
    let rows = core().friend_requests_sent().await?;
    Ok(rows
        .into_iter()
        .map(|v| FriendRequest {
            uid: str_of(&v, "uid"),
            name: str_of(&v, "name"),
            avatar: str_of(&v, "avatar"),
            msg: str_of(&v, "msg"),
            ts: num_of(&v, "ts"),
            incoming: false,
        })
        .collect())
}

pub async fn find_user_by_phone(phone: &str) -> Result<UserProfileDetail, String> {
    core()
        .find_user_by_phone(phone)
        .await
        .map(|v| user_profile_from(&v))
}

pub async fn send_friend_request(to_uid: &str, msg: &str) -> Result<(), String> {
    core().send_friend_request(to_uid, msg).await.map(|_| ())
}

pub async fn accept_friend(fid: &str) -> Result<(), String> {
    core().accept_friend_request(fid).await.map(|_| ())
}

pub async fn reject_friend(fid: &str) -> Result<(), String> {
    core().reject_friend_request(fid).await.map(|_| ())
}

pub async fn undo_friend_request(fid: &str) -> Result<(), String> {
    core().undo_friend_request(fid).await.map(|_| ())
}

pub async fn remove_friend(fid: &str) -> Result<(), String> {
    core().remove_friend(fid).await.map(|_| ())
}

pub async fn set_block_friend(fid: &str, block: bool) -> Result<(), String> {
    core().set_block_friend(fid, block).await.map(|_| ())
}

pub async fn set_block_feed(fid: &str, block: bool) -> Result<(), String> {
    core().set_block_feed(fid, block).await.map(|_| ())
}

pub async fn blocked_feed_uids_async() -> std::collections::HashSet<String> {
    tokio::task::spawn_blocking(|| core().blocked_feed_uids())
        .await
        .unwrap_or_default()
}

pub async fn related_groups(fid: &str) -> Result<Vec<String>, String> {
    core().related_groups(fid).await
}

pub async fn create_group(name: &str, members: &[String]) -> Result<String, String> {
    let raw = core().create_group(name, members).await?;
    let gid = raw
        .pointer("/data/groupId")
        .or_else(|| raw.get("groupId"))
        .and_then(|x| {
            x.as_str()
                .map(str::to_string)
                .or_else(|| x.as_i64().map(|n| n.to_string()))
        })
        .unwrap_or_default();
    Ok(gid)
}

pub async fn group_invite_members(gid: &str, members: &[String]) -> Result<(), String> {
    core().group_invite_members(gid, members).await.map(|_| ())
}

pub async fn group_remove_members(gid: &str, members: &[String]) -> Result<(), String> {
    core().group_remove_members(gid, members).await.map(|_| ())
}

pub async fn group_leave(gid: &str, silent: bool) -> Result<(), String> {
    core().group_leave(gid, silent).await.map(|_| ())
}

pub async fn group_disperse(gid: &str) -> Result<(), String> {
    core().group_disperse(gid).await.map(|_| ())
}

pub async fn group_link(gid: &str, action: &str) -> Result<String, String> {
    core().group_link(gid, action).await
}

/// Thông tin nhóm xem trước từ link mời công khai (`/api/group/link/ginfo`, #122).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupLinkInfo {
    pub group_id: String,
    pub global_id: String,
    pub name: String,
    pub desc: String,
    pub avatar: String,
    pub full_avatar: String,
    pub total_member: i64,
}

pub(super) fn parse_group_link_info(v: &Value) -> GroupLinkInfo {
    GroupLinkInfo {
        group_id: str_of(v, "groupId"),
        global_id: str_of(v, "globalId"),
        name: str_of(v, "name"),
        desc: str_of(v, "desc"),
        avatar: str_of(v, "avt"),
        full_avatar: str_of(v, "fullAvt"),
        total_member: num_of(v, "totalMember"),
    }
}

/// Giải mã một globalId 32 ký tự sang uid số (rỗng nếu không giải được).
pub async fn decrypt_global_id(gid: &str) -> String {
    core()
        .decrypt_global_ids(&[gid.to_string()])
        .await
        .get(gid)
        .cloned()
        .unwrap_or_default()
}

pub async fn group_link_info(link: &str) -> Result<GroupLinkInfo, String> {
    let v = core().group_link_info(link).await?;
    Ok(parse_group_link_info(&v))
}

/// Tham gia nhóm qua link mời; trả `error_code` từ server
/// (0 = thành công, 240 = nhóm bật phê duyệt, 178 = đã là thành viên).
pub async fn join_group_by_link(link: &str) -> Result<i64, String> {
    let v = core().join_group_by_link(link).await?;
    Ok(v.get("error_code").and_then(Value::as_i64).unwrap_or(0))
}

/// Mã mời nếu `url` là link tham gia nhóm Zalo (`zalo.me/g/<code>`), để mở
/// xem trước trong app thay vì trình duyệt (#122). Chấp nhận cả dạng thiếu scheme.
pub fn group_invite_link_code(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let after_host = rest
        .strip_prefix("zalo.me/")
        .or_else(|| rest.strip_prefix("www.zalo.me/"))?;
    let code = after_host.strip_prefix("g/")?;
    let code = code
        .split(['?', '#', '/'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if code.is_empty() {
        None
    } else {
        Some(code)
    }
}

pub async fn update_group_settings(gid: &str, settings: &GroupSettings) -> Result<(), String> {
    core()
        .update_group_settings(gid, &settings.to_patch_value())
        .await
        .map(|_| ())
}

pub async fn set_group_link_enabled(gid: &str, enabled: bool) -> Result<(), String> {
    core()
        .update_group_settings(gid, &json!({ "enableLink": enabled }))
        .await
        .map(|_| ())
}

/// Cắt vuông 480×480 JPEG và tải ảnh đại diện nhóm lên Zalo (`/api/group/upavatar`).
pub async fn upload_group_avatar(gid: &str, path: &str) -> Result<String, String> {
    let p = std::path::PathBuf::from(path);
    let (jpeg, w, _) = tokio::task::spawn_blocking(move || {
        zalo_app::AppCore::crop_avatar_jpeg(&p, 1.0, 0.0, 0.0)
    })
    .await
    .map_err(|e| e.to_string())??;
    core().upload_group_avatar(gid, jpeg, w.clamp(120, 480)).await
}

// ---------------------------------------------------------------------------
// Panel thông tin
// ---------------------------------------------------------------------------

pub async fn media(tid: &str) -> Media {
    let Ok(v) = core().thread_media(tid).await else {
        return Media::default();
    };
    let photos = arr_of(&v, "photos")
        .iter()
        .map(|p| MediaPhoto {
            url: str_of(p, "url"),
            thumb: str_of(p, "thumb"),
            href: str_of(p, "href"),
            kind: str_of(p, "type"),
            ts: num_of(p, "ts"),
            msg_id: str_of(p, "msg_id"),
            cli_id: str_of(p, "cli_id"),
        })
        .collect();
    let files = arr_of(&v, "files")
        .iter()
        .map(|f| MediaFile {
            title: str_of(f, "title"),
            href: str_of(f, "href"),
            size: num_of(f, "size"),
            description: str_of(f, "description"),
            ts: num_of(f, "ts"),
            ext: str_of(f, "ext"),
            synced: bool_of(f, "synced"),
            local_path: str_of(f, "local_path"),
            msg_id: str_of(f, "msg_id"),
            cli_id: str_of(f, "cli_id"),
        })
        .collect();
    let links = arr_of(&v, "links")
        .iter()
        .map(|l| MediaLink {
            url: str_of(l, "url"),
            title: str_of(l, "title"),
            host: str_of(l, "host"),
            thumb: str_of(l, "thumb"),
            ts: num_of(l, "ts"),
            msg_id: str_of(l, "msg_id"),
            cli_id: str_of(l, "cli_id"),
        })
        .collect();
    let media = Media { photos, files, links };
    if let Ok(mut map) = thread_media_cache().lock() {
        if map.len() >= 12 && !map.contains_key(tid) {
            map.clear();
        }
        map.insert(tid.to_string(), media.clone());
    }
    media
}

pub async fn get_auto_delete_ttl(tid: &str) -> i64 {
    core()
        .get_auto_delete_convers()
        .await
        .ok()
        .and_then(|m| m.get(tid).copied())
        .unwrap_or(0)
}

pub async fn set_auto_delete_ttl(tid: &str, ttl_ms: i64) -> Result<(), String> {
    core()
        .update_auto_delete_convers(tid, ttl_ms)
        .await
        .map(|_| ())
}

pub async fn group_info(tid: &str) -> GroupInfo {
    let tid = tid.to_string();
    tokio::spawn(async move {
        let Ok(v) = core().group_info(&tid).await else {
            return GroupInfo::default();
        };
        let mut seen_uids = std::collections::HashSet::new();
        let members: Vec<GroupMember> = arr_of(&v, "members")
            .iter()
            .filter_map(|m| {
                let uid = str_of(m, "uid").trim().to_string();
                if uid.is_empty() || uid == "0" || !seen_uids.insert(uid.clone()) {
                    return None;
                }
                let mut name = str_of(m, "name").trim().to_string();
                let mut avatar = str_of(m, "avatar").trim().to_string();
                let global = str_of(m, "global").trim().to_string();
                if looks_unresolved_uid_name(&name, &uid) || avatar.is_empty() {
                    if let Some(mini) = cached_user_mini(&uid)
                        .or_else(|| (!global.is_empty()).then(|| cached_user_mini(&global)).flatten())
                    {
                        if looks_unresolved_uid_name(&name, &uid) && !mini.name.is_empty() {
                            name = mini.name;
                        }
                        if avatar.is_empty() && !mini.avatar.is_empty() {
                            avatar = mini.avatar;
                        }
                    }
                }
                if name.is_empty() {
                    name = uid.clone();
                }
                let gm = GroupMember {
                    uid,
                    name,
                    avatar,
                    global,
                    admin: m.get("admin").and_then(|x| x.as_bool()).unwrap_or(false),
                };
                seed_user_mini(&gm.uid, &gm.global, &gm.name, &gm.avatar);
                Some(gm)
            })
            .collect();
        let creator_id = {
            let c = str_of(&v, "creator_id");
            if !c.is_empty() { c } else { str_of(&v, "creator") }
        };
        let admin_ids: Vec<String> = v
            .get("admin_ids")
            .or_else(|| v.get("admins"))
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| {
                        x.as_str()
                            .map(str::to_string)
                            .or_else(|| x.as_i64().map(|n| n.to_string()))
                    })
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let member_avatars: Vec<String> = v
            .get("member_avatars")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::trim))
                    .filter(|s| !s.is_empty() && !s.ends_with("/default"))
                    .take(4)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_else(|| {
                members
                    .iter()
                    .map(|m| m.avatar.trim())
                    .filter(|s| !s.is_empty() && !s.ends_with("/default"))
                    .take(4)
                    .map(str::to_string)
                    .collect()
            });
        let s = v.get("setting").unwrap_or(&Value::Null);
        let settings = GroupSettings {
            block_name: bool_of(s, "blockName"),
            sign_admin_msg: bool_of(s, "signAdminMsg"),
            set_topic_only: bool_of(s, "setTopicOnly"),
            enable_msg_history: bool_of(s, "enableMsgHistory"),
            lock_create_post: bool_of(s, "lockCreatePost"),
            lock_create_poll: bool_of(s, "lockCreatePoll"),
            lock_send_msg: bool_of(s, "lockSendMsg"),
            join_appr: bool_of(s, "joinAppr"),
            add_member_only: bool_of(s, "addMemberOnly"),
            enable_link: bool_of(s, "enableLink"),
        };
        GroupInfo {
            id: str_of(&v, "id"),
            name: str_of(&v, "name"),
            desc: str_of(&v, "desc"),
            avatar: str_of(&v, "avatar"),
            total: num_of(&v, "total"),
            creator_id,
            admin_ids,
            member_avatars,
            settings,
            members,
        }
    })
    .await
    .unwrap_or_default()
}

pub async fn rename_group(tid: &str, name: &str) -> Result<Value, String> {
    core().rename_group(tid, name).await
}

pub async fn update_group_info(
    tid: &str,
    name: &str,
    desc: Option<&str>,
) -> Result<Value, String> {
    core().update_group_info(tid, name, desc).await
}

pub async fn pinned(tid: &str) -> Vec<PinnedItem> {
    let tid = tid.to_string();
    tokio::spawn(async move {
        let Ok(v) = core().get_pinned(&tid).await else {
            return Vec::new();
        };
        arr_of(&v, "items")
            .iter()
            .map(|p| PinnedItem {
                id: {
                    let id = num_or_str_str(p.get("topicId"));
                    if id.is_empty() {
                        num_or_str_str(p.get("id"))
                    } else {
                        id
                    }
                },
                msg_id: num_or_str_str(p.get("msgId")),
                cli_id: num_or_str_str(p.get("cliMsgId")),
                title: str_of(p, "title"),
                sender: str_of(p, "senderName"),
                ts: num_of(p, "ts"),
            })
            .filter(|p| !p.title.is_empty() || !p.id.is_empty())
            .collect()
    })
    .await
    .unwrap_or_default()
}

pub async fn unpin(tid: &str, topic_id: &str) -> Result<(), String> {
    core()
        .unpin_message(tid, topic_id, 2)
        .await
        .map(|_| ())
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct TodoItem {
    pub id: String,
    pub content: String,
    pub done: bool,
    pub due_ms: i64,
    pub created_ms: i64,
}

pub async fn todo_list() -> Result<Vec<TodoItem>, String> {
    let v = core().todo_list().await?;
    let arr = v
        .as_array()
        .cloned()
        .or_else(|| v.get("items").and_then(|x| x.as_array()).cloned())
        .or_else(|| v.get("tasks").and_then(|x| x.as_array()).cloned())
        .or_else(|| v.get("data").and_then(|x| x.as_array()).cloned())
        .unwrap_or_default();
    Ok(arr
        .iter()
        .filter_map(|it| {
            let id = num_or_str_str(it.get("id").or_else(|| it.get("taskId")));
            let content = str_of(it, "content")
                .non_empty()
                .or_else(|| str_of(it, "title").non_empty())
                .unwrap_or_default();
            if id.is_empty() && content.is_empty() {
                return None;
            }
            let status = num_of(it, "status");
            Some(TodoItem {
                id,
                content,
                done: status == 2 || bool_of(it, "done"),
                due_ms: num_of(it, "dueDate"),
                created_ms: num_of(it, "createdTime").max(num_of(it, "createTime")),
            })
        })
        .collect())
}

pub async fn todo_create(content: &str, assignees: &[String], due_ms: i64, tid: Option<&str>) -> Result<(), String> {
    core()
        .todo_create(content, assignees, due_ms, tid)
        .await
        .map(|_| ())
}

pub async fn todo_set_done(id: &str, done: bool) -> Result<(), String> {
    core().todo_update_status(id, done).await.map(|_| ())
}

pub async fn todo_delete(id: &str) -> Result<(), String> {
    core().todo_delete(id).await.map(|_| ())
}

pub async fn reminders(tid: &str) -> Vec<Reminder> {
    let Ok(v) = core().reminder_list(tid).await else {
        return Vec::new();
    };
    let list = v
        .get("data")
        .map(|d| {
            let owned;
            let node = match d {
                Value::String(s) => {
                    owned = parse_jsonish(s);
                    &owned
                }
                other => other,
            };
            if let Some(a) = node.as_array() {
                a.clone()
            } else {
                node.get("items")
                    .or_else(|| node.get("reminders"))
                    .or_else(|| node.get("data"))
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default()
            }
        })
        .unwrap_or_default();
    let out: Vec<Reminder> = list
        .iter()
        .filter(|r| {
            r.get("deleted").and_then(Value::as_bool) != Some(true)
                && r.get("status").and_then(Value::as_i64) != Some(-1)
        })
        .map(|r| {
            let params = match r.get("params") {
                Some(Value::String(s)) => parse_jsonish(s),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => Value::Null,
            };
            let title = {
                let t = str_of(&params, "title");
                if t.is_empty() {
                    let t2 = str_of(r, "title");
                    if t2.is_empty() {
                        str_of(r, "description")
                    } else {
                        t2
                    }
                } else {
                    t
                }
            };
            Reminder {
                id: {
                    let id = num_or_str_str(r.get("reminderId"));
                    if id.is_empty() {
                        let id = num_or_str_str(r.get("topicId"));
                        if id.is_empty() {
                            num_or_str_str(r.get("id"))
                        } else {
                            id
                        }
                    } else {
                        id
                    }
                },
                title,
                emoji: {
                    let e = str_of(r, "emoji");
                    if e.is_empty() {
                        "⏰".into()
                    } else {
                        e
                    }
                },
                ts: {
                    let t = num_of(r, "startTime");
                    if t > 0 {
                        t
                    } else {
                        num_of(r, "createTime")
                    }
                },
            }
        })
        .filter(|r| !r.id.is_empty() || !r.title.is_empty())
        .collect();
    let live_ids: Vec<String> = out
        .iter()
        .map(|r| r.id.clone())
        .filter(|id| !id.is_empty())
        .collect();
    core().db.reconcile_live_reminders(tid, &live_ids);
    out
}

#[allow(dead_code)]
pub async fn reminder_create(tid: &str, title: &str) -> Result<(), String> {
    reminder_create_at(tid, title, 0).await
}

pub async fn reminder_create_at(tid: &str, title: &str, start_ms: i64) -> Result<(), String> {
    core()
        .reminder_create(tid, title, start_ms, "⏰")
        .await
        .map(|_| ())
}

pub async fn reminder_remove(tid: &str, rid: &str) -> Result<(), String> {
    core().reminder_remove(tid, rid).await.map(|_| ())
}

pub async fn reminder_edit(
    tid: &str,
    rid: &str,
    title: &str,
    start_ms: i64,
) -> Result<(), String> {
    core()
        .reminder_edit(tid, rid, title, start_ms, "⏰")
        .await
        .map(|_| ())
}

// ---------------------------------------------------------------------------
// Sticker
// ---------------------------------------------------------------------------

pub async fn search_stickers(keyword: &str) -> Result<Vec<StickerHit>, String> {
    let v = core().search_stickers(keyword).await?;
    Ok(arr_of(&v, "stickers")
        .iter()
        .filter_map(|s| {
            let id = s.get("id")?.as_i64()?;
            let cat = s.get("catId")?.as_i64()?;
            let raw_u = sanitize_pack_url(&str_of(s, "url"));
            let url = if raw_u.is_empty() {
                sticker_url(id, 130)
            } else {
                raw_u
            };
            Some(StickerHit {
                id,
                cat_id: cat,
                kind: s.get("type").and_then(|x| x.as_i64()).unwrap_or(7),
                url,
            })
        })
        .take(30)
        .collect())
}

pub(super) fn sticker_hits_from_val(v: &Value, cap: usize) -> Vec<StickerHit> {
    arr_of(v, "stickers")
        .iter()
        .filter_map(|s| {
            let id = num_of(s, "id");
            if id <= 0 {
                return None;
            }
            let cat = num_of(s, "catId").max(num_of(s, "cateId"));
            let kind = num_of(s, "type");
            Some(StickerHit {
                id,
                cat_id: cat,
                kind: if kind > 0 { kind } else { 7 },
                url: sanitize_pack_url(&str_of(s, "url")),
            })
        })
        .take(cap)
        .collect()
}

pub async fn pack_stickers(cat_id: i64) -> Result<Vec<StickerHit>, String> {
    let v = core().get_pack_stickers(cat_id).await?;
    Ok(sticker_hits_from_val(&v, 60))
}

pub(super) fn hello_sticker_cache() -> &'static Mutex<Option<Vec<StickerHit>>> {
    static HELLO_CACHE: OnceLock<Mutex<Option<Vec<StickerHit>>>> = OnceLock::new();
    HELLO_CACHE.get_or_init(|| Mutex::new(None))
}

/// Sticker chào mừng gợi ý (`11751 suggestion` + `"xin chào"` / `"hello"`), cache RAM 1 lần/phiên.
pub async fn greeting_stickers() -> Vec<StickerHit> {
    let slot = hello_sticker_cache();
    if let Ok(g) = slot.lock() {
        if let Some(list) = g.as_ref() {
            if !list.is_empty() {
                return list.clone();
            }
        }
    }
    let list = match core().get_sticker_hello().await {
        Ok(v) => sticker_hits_from_val(&v, 24),
        Err(_) => Vec::new(),
    };
    if !list.is_empty() {
        if let Ok(mut g) = slot.lock() {
            *g = Some(list.clone());
        }
    }
    list
}

#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct StickerPack {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: String,
    /// Ảnh bìa lớn (`thumbImg`) phân biệt rõ từng bộ — tránh `iconUrl` trùng `ami3_icon.png`.
    #[serde(default)]
    pub cover: String,
    /// Giá bộ (0 = miễn phí) để tách "Miễn phí"/"Trả phí" trong kho.
    #[serde(default)]
    pub price: i64,
    /// Tổng số sticker bộ khai báo trong kho.
    #[serde(default)]
    pub total: i64,
}

impl StickerPack {
    /// Ảnh preview tốt nhất của bộ: ưu tiên `cover` (nếu có), tránh `icon` dùng chung `ami3_icon.png`/`icon.png`.
    pub fn preview_img(&self) -> &str {
        if !self.cover.is_empty() {
            return &self.cover;
        }
        if !self.icon.is_empty()
            && !self.icon.ends_with("/ami3_icon.png")
            && !self.icon.ends_with("/icon.png")
        {
            return &self.icon;
        }
        if !self.icon.is_empty() {
            &self.icon
        } else {
            ""
        }
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct GifItem {
    pub id: String,
    pub url: String,
    pub preview: String,
    pub width: i64,
    pub height: i64,
    pub title: String,
}

/// Một sticker gần đây: đủ id + bộ + loại để gửi lại mà không cần tra cứu.
/// `kind` (serde default cho file cũ) giữ nguyên `type` gốc — sticker động
/// (frames > 1) gửi sai type sẽ rớt ở server.
#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RecentSticker {
    pub id: i64,
    #[serde(default)]
    pub cat_id: i64,
    #[serde(default)]
    pub kind: i64,
}

/// File `zaneik-packs.json` v2: bộ đã lưu + sticker gần đây.
/// Bản cũ là mảng `Vec<StickerPack>` — `packs_file_from_json` đọc được cả hai.
#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PacksFile {
    #[serde(default)]
    pub packs: Vec<StickerPack>,
    #[serde(default)]
    pub recent: Vec<RecentSticker>,
}

/// Parse nội dung `zaneik-packs.json`: chấp nhận mảng cũ (chỉ packs) hoặc
/// object v2 (`{packs, recent}`). Trả `None` khi file rỗng/hỏng hoàn toàn.
pub fn packs_file_from_json(txt: &str) -> Option<PacksFile> {
    let v = serde_json::from_str::<Value>(txt).ok()?;
    match v {
        Value::Array(_) => {
            let packs = serde_json::from_value::<Vec<StickerPack>>(v).ok()?;
            Some(PacksFile {
                packs: valid_packs(packs),
                recent: Vec::new(),
            })
        }
        Value::Object(_) => {
            let f = serde_json::from_value::<PacksFile>(v).ok()?;
            Some(PacksFile {
                packs: valid_packs(f.packs),
                recent: f.recent.into_iter().filter(|r| r.id > 0).collect(),
            })
        }
        _ => None,
    }
}

/// Chuẩn hoá danh sách bộ: id > 0, không trùng, giữ thứ tự.
pub(super) fn valid_packs(packs: Vec<StickerPack>) -> Vec<StickerPack> {
    let mut out: Vec<StickerPack> = Vec::new();
    for p in packs {
        if p.id <= 0 || out.iter().any(|x| x.id == p.id) {
            continue;
        }
        out.push(p);
    }
    out
}

pub(super) fn packs_file() -> Option<std::path::PathBuf> {
    if let Some(st) = SHARED.get() {
        let dir = st.core.account_data_dir();
        return Some(dir.join("zaneik-packs.json"));
    }
    zalo_app::default_data_dir()
        .ok()
        .map(|d| d.join("zaneik-packs.json"))
}

pub(super) fn read_packs_file() -> PacksFile {
    let Some(path) = packs_file() else {
        return PacksFile::default();
    };
    let Ok(txt) = std::fs::read_to_string(path) else {
        return PacksFile::default();
    };
    packs_file_from_json(&txt).unwrap_or_default()
}

pub(super) fn write_packs_file(f: &PacksFile) -> Result<(), String> {
    let path = packs_file().ok_or_else(|| "không xác định được thư mục dữ liệu".to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let txt = serde_json::to_string_pretty(f).map_err(|e| e.to_string())?;
    std::fs::write(path, txt).map_err(|e| e.to_string())
}

/// Các bộ sticker người dùng đã lưu cục bộ trên thiết bị.
pub fn saved_packs() -> Vec<StickerPack> {
    read_packs_file().packs
}

/// Sticker gần đây (đã dùng trong panel).
pub fn recent_stickers() -> Vec<RecentSticker> {
    read_packs_file().recent
}

/// Bật/tắt "đã lưu" cho 1 bộ trong danh sách; không tạo bản trùng.
/// Trả `(danh sách mới, true nếu vừa thêm)`.
pub fn toggle_pack_in_list(list: Vec<StickerPack>, pack: &StickerPack) -> (Vec<StickerPack>, bool) {
    let existed = list.iter().any(|p| p.id == pack.id);
    let mut out = list;
    if existed {
        out.retain(|p| p.id != pack.id);
    } else {
        out.insert(0, pack.clone());
    }
    (out, !existed)
}

/// Ghi nhận sticker vừa dùng vào "Gần đây": dedupe theo id, mới nhất lên
/// đầu, tối đa 24 mục như bản Zalo; giữ kèm `type` gốc để gửi lại đúng loại.
pub fn note_recent_in_list(
    list: Vec<RecentSticker>,
    id: i64,
    cat_id: i64,
    kind: i64,
) -> Vec<RecentSticker> {
    if id <= 0 {
        return list;
    }
    let mut out: Vec<RecentSticker> = list
        .into_iter()
        .filter(|r| r.id != id)
        .take(RECENT_MAX - 1)
        .collect();
    out.insert(0, RecentSticker { id, cat_id, kind });
    out
}

pub(super) const RECENT_MAX: usize = 24;

pub fn save_pack(pack: &StickerPack) -> Result<(), String> {
    let mut f = read_packs_file();
    let (packs, _) = toggle_pack_in_list(f.packs, pack);
    f.packs = packs;
    write_packs_file(&f)
}

pub fn unsave_pack(id: i64) -> Result<(), String> {
    let mut f = read_packs_file();
    f.packs.retain(|p| p.id != id);
    write_packs_file(&f)
}

/// Lưu nguyên danh sách bộ sticker đã sắp xếp vào bộ nhớ cục bộ.
pub fn reorder_saved_packs(ordered: &[StickerPack]) -> Result<(), String> {
    let mut f = read_packs_file();
    f.packs = ordered.to_vec();
    write_packs_file(&f)
}

/// Ghi nhận sticker vừa dùng/nhận vào "Gần đây" (persist cùng packs file).
pub fn note_recent(id: i64, cat_id: i64, kind: i64) -> Vec<RecentSticker> {
    let mut f = read_packs_file();
    f.recent = note_recent_in_list(f.recent, id, cat_id, kind);
    let _ = write_packs_file(&f);
    f.recent
}

/// Tên dự phòng do bộ lưu khi kho chưa nạp xong (meta placeholder):
/// tên rỗng hoặc đúng dạng `Bộ {id}` sinh ra từ lần merge trước.
pub(super) fn is_placeholder_name(id: i64, name: &str) -> bool {
    let t = name.trim();
    t.is_empty() || t == format!("Bộ {id}")
}

/// Gộp các bộ đã tải: lưu cục bộ trước, rồi bộ sở hữu trên server.
/// Không trùng id, đếm mỗi bộ đúng 1 lần; bộ owned thiếu meta mượn từ kho,
/// cuối cùng fallback tên `Bộ {id}`.
///
/// Meta của bộ **đã lưu** thiếu/placeholder được BỔ SUNG từ kho — bộ lưu lúc
/// kho chưa tải không bị kẹt tên "Bộ {id}" và icon trống vĩnh viễn (bug
/// "tải nhầm bộ": ô đã tải hiển thị sai tên/ảnh của bộ vừa chọn).
pub(super) fn sanitize_pack_url(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    let https = if let Some(rest) = s.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        s.to_string()
    };
    https.replace(' ', "%20")
}

pub(super) fn is_internal_test_pack(name: &str) -> bool {
    let lo = name.trim().to_lowercase();
    lo.contains("kwd_test") || lo.contains("testupload") || lo.contains("test 3 fss") || lo == "test"
}

pub fn merge_packs(
    saved: &[StickerPack],
    owned: &[i64],
    store: &[StickerPack],
) -> Vec<StickerPack> {
    let mut out: Vec<StickerPack> = Vec::new();
    for p in saved {
        if p.id <= 0 || out.iter().any(|x| x.id == p.id) {
            continue;
        }
        let mut p = p.clone();
        p.icon = sanitize_pack_url(&p.icon);
        p.cover = sanitize_pack_url(&p.cover);
        if let Some(m) = store.iter().find(|s| s.id == p.id) {
            if (is_placeholder_name(p.id, &p.name) || p.name.trim().is_empty())
                && !m.name.trim().is_empty()
            {
                p.name = m.name.clone();
            }
            if p.cover.is_empty() && !m.cover.is_empty() {
                p.cover = m.cover.clone();
            }
            if p.icon.is_empty()
                || p.icon.ends_with("/ami3_icon.png")
                || p.icon.ends_with("/icon.png")
            {
                if !m.cover.is_empty() {
                    p.cover = m.cover.clone();
                }
                if !m.icon.is_empty() {
                    p.icon = m.icon.clone();
                }
            }
            if p.total <= 0 {
                p.total = m.total;
            }
        }
        out.push(p);
    }
    for id in owned {
        if *id <= 0 || out.iter().any(|x| x.id == *id) {
            continue;
        }
        let meta = store.iter().find(|p| p.id == *id);
        out.push(StickerPack {
            id: *id,
            name: meta.map(|p| p.name.clone()).unwrap_or_default(),
            icon: meta.map(|p| p.icon.clone()).unwrap_or_default(),
            cover: meta.map(|p| p.cover.clone()).unwrap_or_default(),
            price: meta.map(|p| p.price).unwrap_or(0),
            total: meta.map(|p| p.total).unwrap_or(0),
        });
    }
    out.into_iter()
        .map(|p| {
            if p.name.trim().is_empty() {
                StickerPack {
                    name: format!("Bộ {}", p.id),
                    ..p
                }
            } else {
                p
            }
        })
        .collect()
}

/// Bộ sticker của tài khoản (catId).
pub async fn my_sticker_packs() -> Vec<i64> {
    let Ok(v) = core().my_sticker_packs().await else {
        return Vec::new();
    };
    arr_of(&v, "catIds")
        .iter()
        .filter_map(|x| x.as_i64())
        .collect()
}
