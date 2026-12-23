use super::*;
use super::media::StrNonEmpty;

/// Chuẩn hoá mốc `lastOnline` (ms hoặc s) sang chuỗi trạng thái hoạt động.
pub fn format_last_online(last_raw: i64) -> Option<String> {
    if last_raw <= 0 {
        return None;
    }
    let last_ms = if last_raw < 10_000_000_000 {
        last_raw * 1000
    } else {
        last_raw
    };
    let now = crate::ui::common::now_ms();
    let diff_s = ((now - last_ms).max(0)) / 1000;
    let en = crate::i18n::current().is_en();
    // Zalo client thật ping `/api/social/profile/ping` mỗi ~60s khi đang mở; ngưỡng 95s giúp
    // người đang hoạt động không bị nhấp nháy, đồng thời chuyển sang "Truy cập X phút trước"
    // ngay sau ~1.5 phút kể từ lúc họ offline thay vì treo "Đang hoạt động" suốt 5 phút.
    if diff_s < 95 {
        Some("online".to_string())
    } else if diff_s < 3600 {
        let mins = (diff_s / 60).max(1);
        Some(if en {
            format!("Active {mins}m ago")
        } else {
            format!("Truy cập {mins} phút trước")
        })
    } else if diff_s < 86_400 {
        let hrs = diff_s / 3600;
        Some(if en {
            format!("Active {hrs}h ago")
        } else {
            format!("Truy cập {hrs} giờ trước")
        })
    } else {
        let days = diff_s / 86_400;
        if days == 1 {
            Some(if en {
                "Active yesterday".to_string()
            } else {
                "Truy cập hôm qua".to_string()
            })
        } else if days <= 7 {
            Some(if en {
                format!("Active {days}d ago")
            } else {
                format!("Truy cập {days} ngày trước")
            })
        } else {
            let d = crate::ui::common::full_datetime(last_ms);
            let date_part = d.split('·').nth(1).map(str::trim).unwrap_or(&d);
            Some(if en {
                format!("Last seen {date_part}")
            } else {
                format!("Truy cập {date_part}")
            })
        }
    }
}

pub(super) static LAST_ONLINE_CACHE: OnceLock<Mutex<HashMap<String, (Option<String>, i64)>>> =
    OnceLock::new();

pub(super) const PRESENCE_CACHE_TTL_MS: i64 = 300_000;
pub(super) const LAST_ONLINE_CACHE_CAP: usize = 2048;

pub(super) fn last_online_cache() -> &'static Mutex<HashMap<String, (Option<String>, i64)>> {
    LAST_ONLINE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn record_friend_presence_capped(
    map: &mut HashMap<String, (Option<String>, i64)>,
    uid: &str,
    status: Option<String>,
    now: i64,
) {
    if !map.contains_key(uid) && map.len() >= LAST_ONLINE_CACHE_CAP {
        map.retain(|_, (_, ts)| now.saturating_sub(*ts) <= PRESENCE_CACHE_TTL_MS);
        if map.len() >= LAST_ONLINE_CACHE_CAP {
            let mut by_age: Vec<(String, i64)> =
                map.iter().map(|(k, (_, ts))| (k.clone(), *ts)).collect();
            by_age.sort_by_key(|(_, ts)| *ts);
            let evict_n = (map.len() - LAST_ONLINE_CACHE_CAP + 1).max(map.len() / 4);
            for (k, _) in by_age.into_iter().take(evict_n) {
                map.remove(&k);
            }
        }
    }
    map.insert(uid.to_string(), (status, now));
}

pub fn note_friend_presence(uid: &str, status: Option<String>) {
    if uid.trim().is_empty() {
        return;
    }
    let now = crate::ui::common::now_ms();
    if let Ok(mut g) = last_online_cache().lock() {
        record_friend_presence_capped(&mut g, uid, status, now);
    }
}

pub fn cached_friend_presence(uid: &str) -> Option<Option<String>> {
    let now = crate::ui::common::now_ms();
    let g = last_online_cache().lock().ok()?;
    let (status, ts) = g.get(uid)?;
    if now.saturating_sub(*ts) <= PRESENCE_CACHE_TTL_MS {
        Some(status.clone())
    } else {
        None
    }
}

/// Tuổi cache trạng thái online (ms) của 1 UID; `None` nếu chưa có trong cache.
pub fn friend_presence_age_ms(uid: &str) -> Option<i64> {
    let now = crate::ui::common::now_ms();
    let g = last_online_cache().lock().ok()?;
    let (_, ts) = g.get(uid)?;
    Some(now.saturating_sub(*ts))
}

/// Truy vấn trạng thái hoạt động / lần truy cập cuối của 1 người (`GET /api/social/profile/lastOnline`, 12090).
/// Phân biệt rõ `Ok(None)` (người dùng ẩn trạng thái hoạt động / không có dữ liệu) với `Err(())` (lỗi mạng)
/// để UI xoá chấm xanh cũ khi người dùng thực sự đã offline hoặc tắt hiển thị online.
pub async fn friend_last_online_checked(uid: &str) -> Result<Option<String>, ()> {
    let uid = uid.to_string();
    let uid_ret = uid.clone();
    let res = tokio::spawn(async move {
        let v = core().get_last_online(&uid).await.map_err(|_| ())?;
        let show = match v
            .pointer("/settings/show_online_status")
            .or_else(|| v.pointer("/data/settings/show_online_status"))
        {
            Some(Value::Bool(b)) => *b,
            Some(Value::Number(n)) => n.as_i64().unwrap_or(1) != 0,
            _ => true,
        };
        if !show {
            return Ok(None);
        }
        let last_raw = v
            .get("lastOnline")
            .or_else(|| v.get("lastActionTime"))
            .or_else(|| v.pointer("/data/lastOnline"))
            .or_else(|| v.pointer("/data/lastActionTime"))
            .and_then(|x| {
                x.as_i64()
                    .or_else(|| x.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
            })
            .unwrap_or(0);
        Ok(format_last_online(last_raw))
    })
    .await
    .map_err(|_| ())?;
    if let Ok(ref status) = res {
        note_friend_presence(&uid_ret, status.clone());
    }
    res
}

/// Truy vấn trạng thái hoạt động / lần truy cập cuối của 1 người (`GET /api/social/profile/lastOnline`, 12090).
pub async fn friend_last_online(uid: &str) -> Option<String> {
    friend_last_online_checked(uid).await.ok().flatten()
}

/// Báo trạng thái hoạt động của chính bản thân lên máy chủ Zalo (`ping` khi đang focus, `deactive` khi ẩn).
pub async fn update_active_status(active: bool) -> Result<(), String> {
    tokio::spawn(async move { core().update_active_status(active).await })
        .await
        .map_err(|e| e.to_string())??;
    Ok(())
}

/// Kiểm tra chủ động trạng thái hoạt động (`lastOnline`, 12090) theo lô nhẹ cho top bạn bè
/// trên sidebar (chạy song song từng đợt 5 người, bỏ qua người còn hạn cache 55 giây).
pub async fn refresh_friends_presence_batch(uids: Vec<String>) -> Vec<(String, Option<String>)> {
    let mut results = Vec::new();
    refresh_friends_presence_chunked_with_ttl(uids, 55_000, 20, false, |chunk| {
        results.extend(chunk);
    })
    .await;
    results
}

/// Kiểm tra trạng thái hoạt động (`lastOnline`, 12090) cho danh sách UID theo từng lô nhỏ
/// (5 yêu cầu song song / lô, nghỉ nhẹ 80ms giữa các lô, bỏ qua UID còn hạn cache 5 phút
/// trừ khi `force = true`) và trả dần từng lô qua `on_chunk` để UI cập nhật chấm xanh mượt mà.
pub async fn refresh_friends_presence_chunked<F>(
    uids: Vec<String>,
    force: bool,
    max_uids: usize,
    on_chunk: F,
) where
    F: FnMut(Vec<(String, Option<String>)>),
{
    let ttl_ms = if force { 0 } else { PRESENCE_CACHE_TTL_MS };
    refresh_friends_presence_chunked_with_ttl(uids, ttl_ms, max_uids, force, on_chunk).await;
}

/// Phiên bản cấu hình ngưỡng TTL tuỳ chọn cho `refresh_friends_presence_chunked`:
/// - `ttl_ms = 55_000`: làm mới mỗi 1 phút cho top sidebar khi cửa sổ đang focus.
/// - `ttl_ms = 300_000`: làm mới mỗi 5 phút cho toàn bộ danh sách bạn bè.
pub async fn refresh_friends_presence_chunked_with_ttl<F>(
    uids: Vec<String>,
    ttl_ms: i64,
    max_uids: usize,
    force: bool,
    mut on_chunk: F,
) where
    F: FnMut(Vec<(String, Option<String>)>),
{
    let mut todo: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for uid in uids {
        let u = uid.trim();
        if u.is_empty() || !seen.insert(u.to_string()) {
            continue;
        }
        if !force
            && ttl_ms > 0
            && friend_presence_age_ms(u).is_some_and(|age| age <= ttl_ms)
        {
            continue;
        }
        todo.push(u.to_string());
        if todo.len() >= max_uids {
            break;
        }
    }
    if todo.is_empty() {
        return;
    }
    let mut consecutive_failed_chunks = 0u8;
    for (idx, chunk) in todo.chunks(5).enumerate() {
        if !force && !crate::system::window_focused() {
            break;
        }
        if idx > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            if !force && !crate::system::window_focused() {
                break;
            }
        }
        let mut set = tokio::task::JoinSet::new();
        for uid in chunk {
            let u = uid.clone();
            set.spawn(async move {
                let res = friend_last_online_checked(&u).await;
                (u, res)
            });
        }
        let mut chunk_out = Vec::with_capacity(chunk.len());
        while let Some(joined) = set.join_next().await {
            if let Ok((u, Ok(status_opt))) = joined {
                chunk_out.push((u, status_opt));
            }
        }
        if chunk_out.is_empty() {
            consecutive_failed_chunks = consecutive_failed_chunks.saturating_add(1);
            if consecutive_failed_chunks >= 2 {
                break;
            }
        } else {
            consecutive_failed_chunks = 0;
            on_chunk(chunk_out);
        }
    }
}

pub fn star(tid: &str, ts: i64, text: &str) -> Result<(), String> {
    core().toggle_star(tid, ts, text).map(|_| ())
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SearchHit {
    pub thread_id: String,
    pub msg_id: String,
    pub cli_id: String,
    pub sender: String,
    pub text: String,
    pub ts: i64,
    pub mine: bool,
}

pub async fn search_messages(tid: Option<&str>, query: &str, limit: usize) -> Vec<SearchHit> {
    let tid = tid.map(str::to_string);
    let q = query.to_string();
    tokio::task::spawn_blocking(move || {
        core()
            .search_messages(tid.as_deref(), &q, limit)
            .unwrap_or_default()
            .into_iter()
            .map(|v| SearchHit {
                thread_id: str_of(&v, "thread_id"),
                msg_id: str_of(&v, "msgId"),
                cli_id: str_of(&v, "cliMsgId"),
                sender: str_of(&v, "sender"),
                text: str_of(&v, "text"),
                ts: v.get("ts").and_then(|x| x.as_i64()).unwrap_or(0),
                mine: str_of(&v, "from") == "me",
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Gửi danh thiếp của `contact_uid` vào hội thoại `thread_id`, tuỳ chọn kèm `phone`.
pub async fn send_contact_card(
    thread_id: &str,
    contact_uid: &str,
    phone: Option<&str>,
) -> Result<(), String> {
    let res = core()
        .send_contact_card(thread_id, contact_uid, phone)
        .await
        .map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(thread_id);
    }
    res
}

pub async fn forward_many(
    from: &str,
    targets: &[String],
    payload: &Value,
    msg_type: &str,
) -> Result<(), String> {
    if targets.is_empty() {
        return Err("Chọn ít nhất một hội thoại để chuyển tiếp".into());
    }
    let res = core()
        .forward_message(from, payload, targets, msg_type, None)
        .await
        .map(|_| ());
    if res.is_ok() {
        for t in targets {
            invalidate_thread_msg_cache(t);
        }
    }
    res
}

/// Quét SQLite khôi phục các hội thoại chưa đọc đang có nhắc tên mình theo UID (`mentions[].uid` / `-1`).
pub fn unread_mention_thread_ids(
    my_uid: &str,
    unread_threads: &[(String, i64, bool)],
) -> Vec<String> {
    core().db.unread_mention_thread_ids(my_uid, unread_threads)
}

/// Chuyển tiếp tin nhắn gốc từ SQLite theo `msg_id`/`cli_id` tới danh sách hội thoại đích.
pub async fn forward_msg_by_id(
    tid: &str,
    msg_id: &str,
    cli_id: &str,
    targets: &[String],
) -> Result<(), String> {
    let res = core()
        .forward_message_by_id(tid, msg_id, cli_id, targets)
        .await
        .map(|_| ());
    if res.is_ok() {
        for t in targets {
            invalidate_thread_msg_cache(t);
        }
    }
    res
}

/// Chuyển tiếp tin nhắn gốc (tìm từ SQLite theo `msg_id`/`cli_id`) sang Cloud (`My Documents`)
/// để giữ nguyên preview ảnh/video/tệp giống thao tác chuột phải trong khung chat.
pub async fn forward_msg_by_id_to_cloud(
    tid: &str,
    msg_id: &str,
    cli_id: &str,
    cloud_id: &str,
) -> Result<(), String> {
    let res = core()
        .forward_message_by_id_to_cloud(tid, msg_id, cli_id, cloud_id)
        .await
        .map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(cloud_id);
    }
    res
}

/// Lưu trực tiếp 1 URL ảnh / video / tệp vào Cloud (`My Documents`) thông qua tải tạm + `send_file`.
pub async fn save_media_to_cloud(cloud_id: &str, url: &str, filename: &str) -> Result<(), String> {
    let res = core()
        .save_media_url_to_cloud(cloud_id, url, filename)
        .await
        .map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(cloud_id);
    }
    res.map_err(localize_send_error)
}

// ---------------------------------------------------------------------------
// Bình chọn nhóm (Group Poll — opcode 12080..12089)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PollOption {
    pub id: i64,
    pub content: String,
    pub votes: i64,
    pub voted: bool,
    pub voters: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PollInfo {
    pub poll_id: i64,
    pub question: String,
    pub options: Vec<PollOption>,
    pub allow_multi: bool,
    pub allow_add: bool,
    pub is_anonymous: bool,
    pub closed: bool,
    pub total_votes: i64,
    pub expired_time: i64,
}

/// Cập nhật lạc quan (optimistic) ngay trên UI trước khi server trả về:
/// đặt lại `voted` + cộng/trừ `votes` theo danh sách option id mới.
pub fn poll_apply_vote(poll: &mut PollInfo, ids: &[i64]) {
    for o in poll.options.iter_mut() {
        let want = ids.contains(&o.id);
        if o.voted != want {
            o.voted = want;
            if want {
                o.votes += 1;
            } else {
                o.votes = (o.votes - 1).max(0);
            }
        }
    }
    poll.total_votes = poll.options.iter().map(|o| o.votes).sum();
}

/// Trạng thái mở modal "Bình chọn": dữ liệu poll + tin nhắn gốc
/// (để ghim/gửi vào nhóm) + tên người tạo.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct PollModalState {
    pub poll: PollInfo,
    pub msg: Message,
    pub creator: String,
}

pub fn parse_poll_value(v: &Value) -> Option<PollInfo> {
    // Tin `group.poll` (create/vote) chỉ mang `params` là chuỗi JSON escape —
    // mở lớp đó trước, nếu không thì bubble rơi "[Tin nhắn]".
    let inner = v
        .get("params")
        .and_then(|x| x.as_str())
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let root = v
        .get("poll_detail")
        .or_else(|| v.get("pollDetail"))
        .or_else(|| v.get("data"))
        .filter(|x| x.is_object())
        .or_else(|| {
            inner.as_ref().filter(|p| {
                p.get("pollId").is_some()
                    || p.get("poll_id").is_some()
                    || p.get("question").is_some()
            })
        })
        .unwrap_or(v);
    let poll_id = num_of(root, "poll_id").max(num_of(root, "pollId")).max(num_of(root, "id"));
    let question = str_of(root, "question")
        .non_empty()
        .or_else(|| str_of(root, "title").non_empty())
        .unwrap_or_default();
    if poll_id <= 0 && question.is_empty() {
        return None;
    }
    let opts_raw = root
        .get("options")
        .or_else(|| root.get("option_list"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut options = Vec::new();
    let mut sum_votes = 0i64;
    for (idx, o) in opts_raw.iter().enumerate() {
        let oid = num_of(o, "option_id")
            .max(num_of(o, "optionId"))
            .max(num_of(o, "id"));
        let oid = if oid > 0 { oid } else { (idx + 1) as i64 };
        let content = str_of(o, "content")
            .non_empty()
            .or_else(|| str_of(o, "title").non_empty())
            .or_else(|| o.as_str().map(str::to_string))
            .unwrap_or_default();
        if content.is_empty() {
            continue;
        }
        let voters: Vec<String> = o
            .get("voters")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| {
                        x.as_str()
                            .map(str::to_string)
                            .or_else(|| x.as_i64().map(|n| n.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let votes = num_of(o, "votes")
            .max(num_of(o, "vote_count"))
            .max(voters.len() as i64);
        sum_votes += votes;
        options.push(PollOption {
            id: oid,
            content,
            votes,
            voted: bool_of(o, "voted"),
            voters,
        });
    }
    let total_votes = num_of(root, "total_vote")
        .max(num_of(root, "totalVote"))
        .max(sum_votes);
    Some(PollInfo {
        poll_id,
        question,
        options,
        allow_multi: bool_of(root, "allow_multi_choices") || bool_of(root, "allowMultiChoices"),
        allow_add: bool_of(root, "allow_add_new_option") || bool_of(root, "allowAddNewOption"),
        is_anonymous: bool_of(root, "is_anonymous") || bool_of(root, "isAnonymous"),
        closed: bool_of(root, "is_closed") || bool_of(root, "isClosed") || num_of(root, "status") == 2,
        total_votes,
        expired_time: num_of(root, "expired_time").max(num_of(root, "expiredTime")),
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn poll_create(
    group_id: &str,
    question: &str,
    options: &[String],
    allow_multi: bool,
    allow_add: bool,
    hide_preview: bool,
    is_anonymous: bool,
    expired_time: i64,
) -> Result<PollInfo, String> {
    let v = core()
        .poll_create(
            group_id,
            question,
            options,
            allow_multi,
            allow_add,
            hide_preview,
            is_anonymous,
            expired_time,
        )
        .await?;
    Ok(parse_poll_value(&v).unwrap_or(PollInfo {
        question: question.to_string(),
        ..Default::default()
    }))
}

/// Tên hiển thị của uid (ưu tiên RAM cache, fallback DB đã nhớ).
pub fn user_name_of(uid: &str) -> String {
    let key = uid.trim();
    if let Some(m) = cached_user_mini(key) {
        if !looks_unresolved_uid_name(&m.name, key) {
            return m.name;
        }
    }
    core()
        .db
        .user_names()
        .get(key)
        .cloned()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| key.to_string())
}

pub async fn poll_detail(poll_id: i64) -> Result<PollInfo, String> {
    let v = core().poll_detail(poll_id).await?;
    parse_poll_value(&v).ok_or_else(|| "Không đọc được chi tiết bình chọn".to_string())
}

/// Lịch sử bình chọn của nhóm: quét DB + parse đầy đủ để panel info hiển thị.
/// Tin `group.poll` (create/vote) chỉ mang `params{pollId,question,...}` —
/// chi tiết options phải fetch qua `poll_detail` khi mở.
pub fn polls_for_thread(tid: &str) -> Vec<PollHistoryEntry> {
    let mut by_id: HashMap<i64, PollHistoryEntry> = HashMap::new();
    for (ts, content) in core().db.polls_for_thread(tid, 160) {
        // Duyệt cả chuỗi JSON lồng (content.params là chuỗi escape).
        let mut candidates: Vec<serde_json::Value> = Vec::new();
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&content) {
            candidates.push(v.clone());
            // `params` là chuỗi JSON escape — unwrap thêm 1 lớp.
            if let Some(s) = v.get("params").and_then(|x| x.as_str()) {
                if let Ok(p) = serde_json::from_str::<serde_json::Value>(s) {
                    candidates.push(p);
                }
            }
            // deep: mọi chuỗi JSON lồng trong object.
            fn collect(v: &serde_json::Value, out: &mut Vec<serde_json::Value>) {
                if let serde_json::Value::String(s) = v {
                    let t = s.trim_start();
                    if t.starts_with('{') || t.starts_with('[') {
                        if let Ok(p) = serde_json::from_str::<serde_json::Value>(t) {
                            if p.get("pollId").is_some() || p.get("poll_id").is_some() {
                                out.push(p.clone());
                            }
                            collect(&p, out);
                        }
                    }
                } else if let serde_json::Value::Object(m) = v {
                    for x in m.values() {
                        collect(x, out);
                    }
                } else if let serde_json::Value::Array(a) = v {
                    for x in a {
                        collect(x, out);
                    }
                }
            }
            let mut deep: Vec<serde_json::Value> = Vec::new();
            collect(&v, &mut deep);
            candidates.extend(deep);
        }
        let mut picked: Option<PollInfo> = None;
        for c in candidates {
            if let Some(p) = parse_poll_value(&c) {
                if p.poll_id > 0 {
                    let better = match &picked {
                        None => true,
                        Some(cur) => {
                            (!p.question.trim().is_empty() && cur.question.trim().is_empty())
                                || p.options.len() > cur.options.len()
                                || p.total_votes > cur.total_votes
                        }
                    };
                    if better {
                        picked = Some(p);
                    }
                }
            }
        }
        if let Some(p) = picked {
            // Hợp nhất theo `poll_id`: tin vote sau chỉ có `pollId` không được xoá mất
            // `question`/`options` của tin tạo bình chọn gốc!
            by_id
                .entry(p.poll_id)
                .and_modify(|cur| {
                    if cur.poll.question.trim().is_empty() && !p.question.trim().is_empty() {
                        cur.poll.question = p.question.clone();
                    }
                    if p.options.len() > cur.poll.options.len() {
                        cur.poll.options = p.options.clone();
                    }
                    let sum_votes: i64 = cur.poll.options.iter().map(|o| o.votes).sum();
                    cur.poll.total_votes = cur.poll.total_votes.max(p.total_votes).max(sum_votes);
                    cur.poll.allow_multi = cur.poll.allow_multi || p.allow_multi;
                    cur.poll.allow_add = cur.poll.allow_add || p.allow_add;
                    cur.poll.is_anonymous = cur.poll.is_anonymous || p.is_anonymous;
                    cur.poll.closed = cur.poll.closed || p.closed;
                    // Giữ `ts` mới nhất khi chưa có question, hoặc ưu tiên `ts` tin có question
                    // để "Tìm lại vị trí" nhảy trúng thẻ bình chọn gốc trong chat.
                    if !p.question.trim().is_empty() && (cur.ts == 0 || ts < cur.ts) {
                        cur.ts = ts;
                    } else if cur.ts == 0 {
                        cur.ts = ts;
                    }
                })
                .or_insert_with(|| {
                    let mut p = p;
                    let sum_votes: i64 = p.options.iter().map(|o| o.votes).sum();
                    p.total_votes = p.total_votes.max(sum_votes);
                    PollHistoryEntry { poll: p, ts }
                });
        }
    }
    let mut out: Vec<PollHistoryEntry> = by_id.into_values().collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.ts));
    out.truncate(30);
    out
}

pub struct PollHistoryEntry {
    pub poll: PollInfo,
    pub ts: i64,
}

/// Một dòng nhật ký hoạt động bình chọn (từ tin `group.poll` trong lịch sử):
/// ai tạo / tham gia / đổi lựa chọn / thêm lựa chọn, lúc nào.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PollEvent {
    pub ts: i64,
    pub uid: String,
    pub d_name: String,
    /// "create" | "vote" | "change" | "add_option"
    pub kind: &'static str,
    pub question: String,
}

/// Nhật ký hoạt động của 1 bình chọn trong nhóm: quét tin `group.poll`
/// (params chứa uid/dName/template msg) — đây là nguồn duy nhất cho
/// "ai đã đổi lựa chọn lúc nào" vì API detail chỉ trả trạng thái sau cùng.
pub fn poll_events_for_thread(tid: &str, poll_id: i64, limit: usize) -> Vec<PollEvent> {
    let mut out: Vec<PollEvent> = Vec::new();
    for (ts, content) in core().db.polls_for_thread(tid, 300) {
        let Ok(v) = serde_json::from_str::<Value>(&content) else { continue };
        // `params` là chuỗi JSON escape — unwrap 1 lớp.
        let Some(p) = v
            .get("params")
            .and_then(|x| x.as_str())
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        else {
            continue;
        };
        if num_of(&p, "pollId").max(num_of(&p, "poll_id")) != poll_id {
            continue;
        }
        let vi = p
            .get("msg")
            .and_then(|m| m.get("vi"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let kind: &'static str = if vi.contains("tạo cuộc bình chọn") {
            "create"
        } else if vi.contains("đổi lựa chọn") {
            "change"
        } else if vi.contains("thêm lựa chọn") {
            "add_option"
        } else if vi.contains("tham gia cuộc bình chọn") {
            "vote"
        } else {
            continue;
        };
        out.push(PollEvent {
            ts,
            uid: p
                .get("uid")
                .and_then(Value::as_i64)
                .map(|n| n.to_string())
                .or_else(|| str_of(&p, "uid").non_empty())
                .unwrap_or_default(),
            d_name: str_of(&p, "dName").non_empty().unwrap_or_default(),
            kind,
            question: str_of(&p, "question"),
        });
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.ts));
    out.truncate(limit);
    out
}

pub async fn poll_vote(poll_id: i64, option_ids: &[i64]) -> Result<Option<PollInfo>, String> {
    let v = core().poll_vote(poll_id, option_ids).await?;
    Ok(parse_poll_value(&v))
}

pub async fn poll_add_option(
    poll_id: i64,
    new_options: &[String],
    voted_ids: &[i64],
) -> Result<Option<PollInfo>, String> {
    let v = core().poll_add_option(poll_id, new_options, voted_ids).await?;
    Ok(parse_poll_value(&v))
}

pub async fn poll_lock(poll_id: i64) -> Result<(), String> {
    core().poll_lock(poll_id).await.map(|_| ())
}

// ---------------------------------------------------------------------------
// Ẩn tin nhắn / Thùng rác cục bộ ("Mở mắt xem tin đã ẩn")
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HiddenMsgItem {
    pub thread_id: String,
    pub thread_name: String,
    pub msg_id: String,
    pub cli_id: String,
    pub sender: String,
    pub text: String,
    pub ts: i64,
    pub mine: bool,
    pub hidden: bool,
    pub trashed: bool,
    pub recalled: bool,
    pub msg_type: String,
    pub orig_type: String,
    pub file_title: String,
    pub file_url: String,
    pub file_size: i64,
    pub media_url: String,
    pub media_thumb: String,
    pub media_is_video: bool,
}

pub(super) fn extract_captured_payload(
    msg_type: &str,
    raw_text: &str,
    content: &str,
) -> (String, String, String, String, i64, String, String, bool) {
    let mut text = raw_text.trim().to_string();
    let mut orig_type = String::new();
    let mut file_title = String::new();
    let mut file_url = String::new();
    let mut file_size = 0i64;
    let mut media_url = String::new();
    let mut media_thumb = String::new();
    let mut media_is_video = false;

    let parse_inner = |cv: &Value,
                       effective_type: &str,
                       text: &mut String,
                       file_title: &mut String,
                       file_url: &mut String,
                       file_size: &mut i64,
                       media_url: &mut String,
                       media_thumb: &mut String,
                       media_is_video: &mut bool| {
        let t_txt = str_of(cv, "text");
        if !t_txt.trim().is_empty() && t_txt.trim() != "Tin nhắn đã được thu hồi" {
            *text = t_txt.trim().to_string();
        }
        let href = str_of(cv, "href");
        let title = str_of(cv, "title");
        let desc = str_of(cv, "description");
        let thumb = str_of(cv, "thumb");
        let params_raw = str_of(cv, "params");
        let params_v = serde_json::from_str::<Value>(&params_raw).ok();

        let is_file = effective_type == "share.file"
            || effective_type == "chat.file"
            || (!href.is_empty() && href.contains("dlfl.vn"));
        let is_video = effective_type == "chat.video.msg"
            || href.to_ascii_lowercase().contains(".mp4")
            || href.contains("video");
        let is_photo = effective_type == "chat.photo"
            || effective_type == "chat.gif"
            || (!href.is_empty() && !is_file && !is_video && (href.contains("zdn.vn") || !thumb.is_empty()));

        if is_file && !href.is_empty() {
            *file_url = href.clone();
            *file_title = if title.trim().is_empty() {
                "Tệp đính kèm".to_string()
            } else {
                title.trim().to_string()
            };
            if let Some(pv) = params_v.as_ref() {
                *file_size = num_of(pv, "fileSize");
            }
        } else if is_video && (!href.is_empty() || !thumb.is_empty()) {
            *media_is_video = true;
            *media_url = if !href.is_empty() { href.clone() } else { thumb.clone() };
            *media_thumb = thumb.clone();
        } else if is_photo && (!href.is_empty() || !thumb.is_empty()) {
            let hd = params_v
                .as_ref()
                .map(|pv| {
                    for k in ["hd", "hdUrl", "oriUrl", "rawUrl"] {
                        let u = str_of(pv, k);
                        if !u.is_empty() {
                            return u;
                        }
                    }
                    String::new()
                })
                .unwrap_or_default();
            *media_url = if !hd.is_empty() {
                hd
            } else if !href.is_empty() {
                href.clone()
            } else {
                thumb.clone()
            };
            *media_thumb = if !thumb.is_empty() {
                thumb.clone()
            } else {
                media_url.clone()
            };
        }

        if text.is_empty() || text == "Tin nhắn đã được thu hồi" {
            if !title.trim().is_empty() {
                *text = title.trim().to_string();
            } else if !desc.trim().is_empty() {
                *text = desc.trim().to_string();
            }
        }
    };

    if let Ok(cv) = serde_json::from_str::<Value>(content) {
        let ot = str_of(&cv, "orig_text");
        if !ot.trim().is_empty() && ot.trim() != "Tin nhắn đã được thu hồi" {
            text = ot.trim().to_string();
        }
        orig_type = str_of(&cv, "orig_type");
        let orig_content = str_of(&cv, "orig_content");
        if !orig_content.trim().is_empty() {
            if let Ok(ocv) = serde_json::from_str::<Value>(&orig_content) {
                let eff = if !orig_type.is_empty() {
                    orig_type.as_str()
                } else {
                    msg_type
                };
                parse_inner(
                    &ocv,
                    eff,
                    &mut text,
                    &mut file_title,
                    &mut file_url,
                    &mut file_size,
                    &mut media_url,
                    &mut media_thumb,
                    &mut media_is_video,
                );
            }
        }
        let eff_top = if !orig_type.is_empty() {
            orig_type.as_str()
        } else {
            msg_type
        };
        parse_inner(
            &cv,
            eff_top,
            &mut text,
            &mut file_title,
            &mut file_url,
            &mut file_size,
            &mut media_url,
            &mut media_thumb,
            &mut media_is_video,
        );
    }

    if text == "Tin nhắn đã được thu hồi" {
        text.clear();
    }

    (
        text,
        orig_type,
        file_title,
        file_url,
        file_size,
        media_url,
        media_thumb,
        media_is_video,
    )
}

pub fn set_message_hidden(
    tid: &str,
    msg_id: &str,
    cli_id: &str,
    ts: i64,
    hidden: bool,
) -> Result<usize, String> {
    invalidate_thread_msg_cache(tid);
    core().set_message_hidden(tid, msg_id, cli_id, ts, hidden)
}

pub fn set_message_trashed(
    tid: &str,
    msg_id: &str,
    cli_id: &str,
    ts: i64,
    trashed: bool,
) -> Result<usize, String> {
    invalidate_thread_msg_cache(tid);
    core().set_message_trashed(tid, msg_id, cli_id, ts, trashed)
}

pub fn permanently_delete_trashed_message(
    tid: &str,
    msg_id: &str,
    cli_id: &str,
    ts: i64,
) -> Result<usize, String> {
    let res = core().permanently_delete_trashed_message(tid, msg_id, cli_id, ts);
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res
}

pub fn clear_all_trashed_messages() -> Result<usize, String> {
    let res = core().clear_all_trashed_messages();
    if res.is_ok() {
        invalidate_all_msg_caches();
    }
    res
}

pub use zalo_app::db::ThreadInteractionStat;

pub(super) fn parse_hidden_msg_item(v: Value) -> Option<HiddenMsgItem> {
    let msg_type = str_of(&v, "msg_type");
    let content = str_of(&v, "content");
    let raw_text = str_of(&v, "text");
    let hidden = bool_of(&v, "hidden");
    let trashed = bool_of(&v, "trashed");
    let recalled = bool_of(&v, "recalled") || msg_type == "chat.undo" || msg_type == "recall";
    let (
        text,
        orig_type,
        file_title,
        file_url,
        file_size,
        media_url,
        media_thumb,
        media_is_video,
    ) = extract_captured_payload(&msg_type, &raw_text, &content);

    if recalled
        && !trashed
        && !hidden
        && text.is_empty()
        && file_url.is_empty()
        && media_url.is_empty()
        && orig_type.is_empty()
    {
        return None;
    }

    let msg_id = {
        let a = str_of(&v, "msg_id");
        if !a.is_empty() { a } else { str_of(&v, "msgId") }
    };
    let cli_id = {
        let a = str_of(&v, "cli_msg_id");
        if !a.is_empty() { a } else { str_of(&v, "cliMsgId") }
    };
    let mine = bool_of(&v, "mine") || str_of(&v, "from") == "me";
    Some(HiddenMsgItem {
        thread_id: str_of(&v, "thread_id"),
        thread_name: str_of(&v, "thread_name"),
        msg_id,
        cli_id,
        sender: str_of(&v, "sender"),
        text,
        ts: num_of(&v, "ts"),
        mine,
        hidden,
        trashed,
        recalled,
        msg_type,
        orig_type,
        file_title,
        file_url,
        file_size,
        media_url,
        media_thumb,
        media_is_video,
    })
}

pub fn hidden_or_trashed_messages(limit: usize) -> Vec<HiddenMsgItem> {
    core()
        .hidden_or_trashed_messages(limit)
        .into_iter()
        .filter_map(parse_hidden_msg_item)
        .collect()
}

pub fn recalled_messages_page(before_ts: Option<i64>, limit: usize) -> (Vec<HiddenMsgItem>, usize) {
    let (rows, total) = core().recalled_messages_page(before_ts, limit);
    let items = rows.into_iter().filter_map(parse_hidden_msg_item).collect();
    (items, total)
}

pub fn thread_interaction_stats() -> HashMap<String, ThreadInteractionStat> {
    core()
        .thread_interaction_stats()
        .into_iter()
        .map(|s| (s.thread_id.clone(), s))
        .collect()
}

/// Lưu media Zalo vào kho quản lý theo tài khoản & hội thoại (`accounts/<uid>/files/<tid>/<key>/<name>`),
/// hỗ trợ tải streaming không giới hạn 32MB.
pub async fn save_media_for_thread(
    thread_id: &str,
    msg_id: &str,
    kind: &str,
    url: &str,
    name_hint: &str,
) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("Tin nhắn không có link để lưu".into());
    }
    let path = core()
        .save_for_thread(thread_id, msg_id, kind, url, name_hint)
        .await?;
    Ok(path.to_string_lossy().to_string())
}

/// Giữ chữ ký cũ tương thích mọi caller: lưu vào kho tài khoản hiện tại.
pub async fn save_media(url: &str, name_hint: &str) -> Result<String, String> {
    save_media_for_thread("", "", "", url, name_hint).await
}

/// #84: buộc tải lại media (xoá cache hỏng + tải lại từ CDN) cho nút "Tải lại".
pub async fn redownload_media(url: &str, name_hint: &str) -> Result<String, String> {
    let path = core()
        .force_redownload_media("", "", "", url, name_hint)
        .await?;
    Ok(path.to_string_lossy().to_string())
}

/// Xuất (Save As) media/tệp ra đường dẫn do người dùng chọn (ưu tiên copy từ kho tài khoản nếu đã tải).
pub async fn export_media_to_path(
    thread_id: &str,
    url: &str,
    dest_path: &std::path::Path,
) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("Tin nhắn không có link để tải".into());
    }
    let path = core()
        .export_media_to_path(thread_id, url, dest_path)
        .await?;
    Ok(path.to_string_lossy().to_string())
}

/// Đề xuất tên tệp không trùng (`ten (1).ext`, `ten (2).ext`…) trong thư mục tải xuống mặc định.
pub fn next_download_file_name(dir: &std::path::Path, desired_name: &str) -> String {
    zalo_app::media::next_available_download_path(dir, desired_name)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| desired_name.to_string())
}

/// File đã từng tải về máy trong kho tài khoản (`local_files`, fallback `downloads/` cũ).
pub async fn lookup_saved_file(title: &str, href: &str) -> Option<String> {
    core().saved_file(title, href)
}

/// Nạp bản đồ URL → đường dẫn đã lưu ngoài kho nội bộ (per-account, bền qua restart).
pub fn load_saved_file_records(uid: &str) -> std::collections::HashMap<String, String> {
    core().load_saved_file_records(uid)
}

/// Ghi nhớ đường dẫn đã lưu cho URL (gọi trên luồng nền — có I/O file JSON).
pub fn remember_saved_file(uid: &str, url: &str, path: &str) {
    core().remember_saved_file_record(uid, url, path);
}

/// Ghi nhận thư mục đã giải nén trên máy vào bảng `local_files` (`kind = "folder"`).
pub fn register_local_folder(
    thread_id: &str,
    url: &str,
    folder_name: &str,
    local_dir: &std::path::Path,
    size_bytes: u64,
) {
    core().register_local_folder(thread_id, url, folder_name, local_dir, size_bytes);
}

/// Pha 1 siêu nhanh (`< 5ms`): thống kê ổ đĩa, dung lượng DB và chỉ mục `local_files`.
pub fn storage_summary_fast() -> zalo_app::media::AccountStorageSummary {
    core().storage_summary_fast()
}

/// Thống kê dung lượng sử dụng đầy đủ của tài khoản hiện tại + dung lượng ổ đĩa.
pub fn storage_summary() -> zalo_app::media::AccountStorageSummary {
    core().storage_summary()
}

/// Dọn dữ liệu tệp/ảnh cục bộ của các hội thoại đã chọn (TUYỆT ĐỐI không xoá tin nhắn DB).
pub fn clear_account_storage(
    thread_ids: &[String],
    scope: &str,
    clear_thumbs: bool,
    clear_legacy: bool,
) -> (usize, u64) {
    core().clear_account_storage(thread_ids, scope, clear_thumbs, clear_legacy)
}

/// Bảo trì nền mặc định 1 lần (không chặn UI, không cần người dùng bấm nút):
/// - Chuyển các tệp cũ trong `downloads/` vào đúng thư mục riêng từng hội thoại `accounts/<uid>/files/<tid>/`.
/// - Nâng cấp index gọn, dọn telemetry `propertyExt` vô nghĩa và `VACUUM` DB.
pub fn run_background_storage_maintenance() {
    let c = core();
    zalo_app::session::cleanup_trashed_account_dirs(&c.data_dir);
    let moved = c.migrate_legacy_downloads();
    if moved > 0 {
        tracing::info!("[storage] đã chuyển {moved} tệp cũ vào thư mục riêng theo hội thoại");
    }
    if let Some((before, after)) = c.db.optimize_storage_if_needed() {
        tracing::info!(
            "[db] tối ưu dung lượng nền hoàn tất: {:.1} MB → {:.1} MB (giảm {:.1} MB)",
            before as f64 / 1_048_576.0,
            after as f64 / 1_048_576.0,
            before.saturating_sub(after) as f64 / 1_048_576.0
        );
    }
}

/// Link preview (endpoint 11285 `/api/message/parselink`) cho URL trong tin
/// text thuần. Chỉ tối đa 4 request song song + hoãn nhẹ để mở hội thoại cũ
/// nhiều link không dồn dập máy chủ.
pub async fn parse_link_preview(url: &str) -> Result<serde_json::Value, String> {
    static LINK_SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    let sem = LINK_SEM.get_or_init(|| tokio::sync::Semaphore::new(4));
    let _permit = sem.acquire().await.map_err(|_| "semaphore đóng".to_string())?;
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    core().parse_link(url).await
}

#[allow(clippy::too_many_arguments)]
pub async fn send_link_with_id(
    tid: &str,
    url: &str,
    title: &str,
    desc: &str,
    thumb: &str,
    thumb_w: u32,
    thumb_h: u32,
    msg_text: &str,
    client_id: i64,
) -> Result<serde_json::Value, String> {
    core()
        .send_link_with_id(
            tid, url, title, desc, thumb, thumb_w, thumb_h, msg_text, client_id,
        )
        .await
}

pub async fn conv(tid: &str, kind: &str, on: bool) -> Result<(), String> {
    match kind {
        "pin" => core().set_pin_conversation(tid, on).await.map(|_| ()),
        "mute" => core()
            .set_mute(tid, if on { 1 } else { 3 }, -1)
            .await
            .map(|_| ()),
        "archive" => core().set_archived_conversation(tid, on).await.map(|_| ()),
        "unread" => core().set_unread_mark(tid, on).await.map(|_| ()),
        _ => core().set_hidden(tid, on).await.map(|_| ()),
    }
}

/// Đặt mã ẩn trò chuyện cấp tài khoản trên server (4 chữ số) — áp dụng cho
/// hội thoại đã ẩn trên mọi thiết bị (opcode 10050 `hiddenconvers/update-pin`).
pub async fn set_hidden_chat_pin(pin: &str) -> Result<(), String> {
    core().set_hidden_chat_pin(pin).await.map(|_| ())
}

/// DEBUG: probe no-op `hiddenconvers/add-remove` tới 2 host (conversation thật
/// + dev-wpa) — xác định host phục vụ endpoint cho tài khoản này.
pub async fn probe_hidden_hosts() -> String {
    core().probe_hidden_hosts().await
}

pub async fn set_mute_duration(tid: &str, mute: bool, duration_sec: i64) -> Result<(), String> {
    core()
        .set_mute(tid, if mute { 1 } else { 3 }, if mute { duration_sec } else { -1 })
        .await
        .map(|_| ())
}

/// Đặt / xoá mật mã ẩn hội thoại (cục bộ, đúng 4 chữ số; `None` = xoá mã).
pub fn set_thread_pin(tid: &str, pin: Option<&str>) -> Result<(), String> {
    core().set_thread_pin(tid, pin)
}

/// Kiểm tra PIN nhập vào khớp mật mã hội thoại (chưa đặt mã → true).
pub fn verify_thread_pin(tid: &str, pin: &str) -> bool {
    core().verify_thread_pin(tid, pin)
}

/// Kiểm tra PIN hội thoại ẩn trên worker blocking pool (không bao giờ chạy Argon2id trên luồng render 120Hz).
pub async fn verify_thread_pin_async(tid: String, pin: String) -> bool {
    crate::app::tokio_rt()
        .spawn_blocking(move || verify_thread_pin(&tid, &pin))
        .await
        .unwrap_or(false)
}

pub async fn delete_conversation(tid: &str) -> Result<(), String> {
    invalidate_thread_msg_cache(tid);
    core().delete_conversation(tid).await.map(|_| ())
}

/// Gắn hoặc gỡ một thẻ phân loại (`convlabel/update`) cho hội thoại `tid`.
pub async fn toggle_thread_label(tid: &str, is_group: bool, label_id: i64) -> Result<LabelState, String> {
    let mut state = cached_labels();
    if state.labels.is_empty() {
        state.labels = default_label_palette();
    }
    let prefix = if is_group { "g" } else { "u" };
    let key = format!("{prefix}{tid}");
    // Định dạng khoá nhãn phân loại: nhóm dùng tiền tố `"g{tid}"`, 1-1 dùng `"{tid}"`.
    let push_key = if is_group {
        format!("g{tid}")
    } else {
        tid.to_string()
    };
    for lb in state.labels.iter_mut() {
        if lb.id == label_id {
            if let Some(pos) = lb
                .conversations
                .iter()
                .position(|c| c == tid || c == &key)
            {
                lb.conversations.remove(pos);
            } else {
                lb.conversations.push(push_key.clone());
            }
        }
    }
    save_conversation_labels(state.labels).await
}

/// Lưu toàn bộ danh sách thẻ phân loại (`convlabel/update`) lên server Zalo (thêm / đổi tên / đổi màu / xoá).
pub async fn save_conversation_labels(labels: Vec<ConvLabel>) -> Result<LabelState, String> {
    let mut state = cached_labels();
    state.labels = labels;
    let arr: Vec<Value> = state
        .labels
        .iter()
        .enumerate()
        .map(|(offset, lb)| {
            json!({
                "id": lb.id,
                "text": lb.text,
                "color": lb.color,
                "offset": offset,
                "conversations": lb.conversations,
            })
        })
        .collect();
    let payload = serde_json::to_string(&arr).unwrap_or_else(|_| "[]".into());
    let _ = core().update_conversation_labels(&payload, state.version).await;
    state.version += 1;
    if let Ok(mut g) = labels_cache().lock() {
        *g = state.clone();
    }
    Ok(state)
}

/// Tìm nhanh tin nhắn cục bộ trên toàn bộ SQLite cho Search Mode ở sidebar.
pub fn search_messages_global(query: &str, limit: usize) -> Vec<(String, Message)> {
    let Ok(vals) = core().search_messages(None, query, limit) else {
        return Vec::new();
    };
    vals.iter()
        .filter_map(|v| {
            let tid = str_of(v, "thread_id");
            if tid.is_empty() {
                return None;
            }
            Some((tid, message_from_row(v)))
        })
        .collect()
}

/// Lọc nhanh toàn bộ tin nhắn cục bộ theo `"mentions"` (Nhắc bạn) hoặc `"reactions"` (Biểu cảm).
pub fn filter_messages_global(
    mode: &str,
    own_uid: &str,
    own_name: &str,
    limit: usize,
) -> Vec<(String, Message)> {
    let Ok(vals) = core().filter_messages_global(mode, own_uid, own_name, limit) else {
        return Vec::new();
    };
    vals.iter()
        .filter_map(|v| {
            let tid = str_of(v, "thread_id");
            if tid.is_empty() {
                return None;
            }
            Some((tid, message_from_row(v)))
        })
        .collect()
}

pub async fn set_alias(uid: &str, alias: &str) -> Result<(), String> {
    core().set_alias(uid, alias).await.map(|_| ())
}

pub use zalo_app::media::{FolderSendMeta, PhotoGroupMeta};

/// Định dạng thông báo vượt dung lượng theo MB nhị phân khớp `fmt_size`:
/// làm tròn 2 chữ số, nhưng khi hai vế bằng nhau thì mở rộng 6 chữ số.
pub(super) fn format_file_too_large(size: u64, limit: u64, lang: crate::i18n::Lang) -> String {
    const BYTES_PER_MB: f64 = 1024.0 * 1024.0;
    const DISPLAY_DECIMALS: usize = 2;
    const BYTE_DECIMALS: usize = 6;
    let size_mb = size as f64 / BYTES_PER_MB;
    let limit_mb = limit as f64 / BYTES_PER_MB;
    let precision =
        if format!("{size_mb:.DISPLAY_DECIMALS$}") == format!("{limit_mb:.DISPLAY_DECIMALS$}") {
            BYTE_DECIMALS
        } else {
            DISPLAY_DECIMALS
        };
    match lang {
        crate::i18n::Lang::Vi => format!(
            "Tệp quá lớn ({size_mb:.precision$} MB). Giới hạn cho loại tệp này là {limit_mb:.precision$} MB."
        ),
        crate::i18n::Lang::En => format!(
            "File too large ({size_mb:.precision$} MB). The limit for this file type is {limit_mb:.precision$} MB."
        ),
    }
}

/// Dịch mã lỗi cấu trúc `file_too_large:{size}:{limit}` của backend `zalo-app`
/// sang thông báo i18n tại facade; lỗi khác giữ nguyên văn.
pub(super) fn localize_send_error_for(err: String, lang: crate::i18n::Lang) -> String {
    let Some(rest) = err.strip_prefix(zalo_app::media::FILE_TOO_LARGE_PREFIX) else {
        return err;
    };
    let Some((size_s, limit_s)) = rest.split_once(':') else {
        return err;
    };
    match (size_s.parse::<u64>(), limit_s.parse::<u64>()) {
        (Ok(size), Ok(limit)) => format_file_too_large(size, limit, lang),
        _ => err,
    }
}

pub(super) fn localize_send_error(err: String) -> String {
    localize_send_error_for(err, crate::i18n::current())
}

pub async fn send_folder(
    tid: &str,
    zip_path: &str,
    folder: &FolderSendMeta,
) -> Result<(), String> {
    let res = core().send_folder(tid, zip_path, folder).await.map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res.map_err(localize_send_error)
}

pub async fn send_file(tid: &str, path: &str) -> Result<(), String> {
    let res = core().send_file(tid, path).await.map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res.map_err(localize_send_error)
}

pub async fn send_file_with_caption(tid: &str, path: &str, caption: &str) -> Result<(), String> {
    let res = core().send_file_with_caption(tid, path, caption).await.map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res.map_err(localize_send_error)
}

pub async fn send_file_with_options(
    tid: &str,
    path: &str,
    caption: &str,
    photo_group: Option<&PhotoGroupMeta>,
    mentions: Option<&Value>,
) -> Result<(), String> {
    let res = core()
        .send_file_with_options(tid, path, caption, photo_group, mentions)
        .await
        .map(|_| ());
    if res.is_ok() {
        invalidate_thread_msg_cache(tid);
    }
    res.map_err(localize_send_error)
}

/// Nhận diện tin nhắn thư mục chuẩn Zalo PC trong `params` của `share.file` (`fType == 2` hoặc
/// `fdata` chứa `"suffix": "[ZaloPC_Folder]"`) và trích tổng số tệp (`fdata.total` / `fileCount`).
pub(super) fn parse_zalo_folder_meta(params: &Value) -> (bool, usize) {
    let f_type = num_of(params, "fType");
    let fdata = match params.get("fdata") {
        Some(Value::String(s)) if !s.trim().is_empty() => parse_jsonish(s),
        Some(v @ Value::Object(_)) => v.clone(),
        _ => Value::Null,
    };
    let has_suffix = str_of(&fdata, "suffix") == "[ZaloPC_Folder]";
    let is_folder = f_type == 2 || has_suffix;
    if !is_folder {
        return (false, 0);
    }
    let total = num_of(&fdata, "total")
        .max(num_of(params, "fileCount"))
        .max(0) as usize;
    (true, total)
}

/// Kiểm tra tin có phải ảnh hoặc video gom được vào cụm album (không gồm GIF/sticker/reply).
pub fn is_groupable_photo(m: &Message) -> bool {
    if !matches!(m.kind.as_str(), "chat.photo" | "chat.video.msg" | "chat.video")
        || m.sticker.is_some()
        || m.rich.is_some()
        || m.hidden
        || is_e2ee_message(m)
    {
        return false;
    }
    let Some(att) = m.attachment.as_ref() else {
        return false;
    };
    if !matches!(att.kind.as_str(), "image" | "video") {
        return false;
    }
    if crate::ui::bubbles::sticker_url_hint(att).is_some() {
        return false;
    }
    m.quote.is_none() && crate::ui::bubbles::quote_of(m).is_none()
}

/// Trích xuất `(group_layout_id, id_in_group)` từ JSON content của tin `chat.photo`.
pub fn photo_group_meta(raw: &str) -> Option<(String, usize)> {
    let t = raw.trim();
    if t.is_empty() || !t.starts_with('{') {
        return None;
    }
    let v = serde_json::from_str::<Value>(t).ok()?;
    let read_str = |obj: &Value, keys: &[&str]| -> Option<String> {
        for k in keys {
            if let Some(val) = obj.get(*k) {
                let s = match val {
                    Value::String(s) => s.trim().to_string(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                };
                if !s.is_empty() && s != "0" {
                    return Some(s);
                }
            }
        }
        None
    };
    let read_idx = |obj: &Value| -> usize {
        for k in ["id_in_group", "idInGroup"] {
            if let Some(val) = obj.get(k) {
                if let Some(n) = val
                    .as_u64()
                    .or_else(|| val.as_str().and_then(|s| s.parse::<u64>().ok()))
                {
                    return n as usize;
                }
            }
        }
        0
    };
    let params = match v.get("params") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
        Some(p @ Value::Object(_)) => p.clone(),
        _ => Value::Null,
    };
    let gid = read_str(&params, &["group_layout_id", "groupLayoutId"])
        .or_else(|| read_str(&v, &["group_layout_id", "groupLayoutId"]))
        .or_else(|| {
            v.get("extMsgProp")
                .and_then(|x| match x {
                    Value::String(s) => serde_json::from_str::<Value>(s).ok(),
                    other => Some(other.clone()),
                })
                .and_then(|ext| {
                    ext.pointer("/groupMediaMsg/groupLayoutId")
                        .and_then(|g| match g {
                            Value::String(s) => Some(s.trim().to_string()),
                            Value::Number(n) => Some(n.to_string()),
                            _ => None,
                        })
                })
                .filter(|s| !s.is_empty() && s != "0")
        })?;
    let idx = read_idx(&params).max(read_idx(&v));
    Some((gid, idx))
}

/// Rút chữ chú thích (caption) thực của tin ảnh/media từ `content.title` / `description` / `m.text`
/// (bỏ các nhãn giữ chỗ `[Ảnh]`, `[Hình ảnh]`, `[Video]`, `[GIF]`).
pub fn photo_caption_of(m: &Message) -> String {
    let clean = |s: &str| -> Option<String> {
        let t = s.trim();
        if t.is_empty()
            || looks_like_raw_json(t)
            || matches!(
                t,
                "[Ảnh]" | "[Hình ảnh]" | "[Video]" | "[GIF]" | "[Tin nhắn]"
            )
        {
            None
        } else {
            Some(t.to_string())
        }
    };
    if let Some(att) = m.attachment.as_ref() {
        if let Some(c) = clean(&att.detail) {
            return c;
        }
        if let Some(c) = clean(&att.title) {
            return c;
        }
    }
    if let Some(c) = clean(&m.text) {
        return c;
    }
    String::new()
}

// ---------------------------------------------------------------------------
// Đồng bộ / cuộc gọi / gọi nhóm
// ---------------------------------------------------------------------------

pub async fn sync_status() -> Result<Value, String> {
    zalo_app::sync::status(&shared().core.sync)
}

pub async fn sync_start() -> Result<Value, String> {
    zalo_app::sync::start(&shared().core).await
}

pub async fn sync_start_full() -> Result<Value, String> {
    zalo_app::sync::start_full(&shared().core).await
}

pub async fn sync_cancel() -> Result<Value, String> {
    zalo_app::sync::cancel(shared().core.as_ref())
        .await
        .map(|_| json!({"ok": true}))
}

/// Dừng khẩn cấp phiên đồng bộ đang chạy (gửi `CMD_SYNC_RELEASE` không chặn trước khi thoát app).
/// Trả `true` nếu thực sự có phiên đồng bộ vừa được giải phóng.
pub fn force_stop_sync_now() -> bool {
    zalo_app::sync::force_stop(shared().core.as_ref())
}
