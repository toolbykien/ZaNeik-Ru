//! Quản lý danh sách hội thoại, lịch sử tin nhắn và gửi/nhận tin nhắn văn bản.
//!
//! Giữ nguyên shape JSON:
//! - `threads()` → `[{id,name,last,avatar,group?,unread?,lastTs?,...}]`
//! - `history()` → `[{from,text,sender,ts,msg_type,content}]`
//! - `send_text()` → `{ok:true,msg:<inner>}`

use serde_json::{json, Value};
use zalo_core::context::{Context, PC_API_TYPE, PC_API_VERSION};

use crate::core::AppCore;

mod conv_ops;
mod helpers;
mod social;
#[cfg(test)]
mod tests;

pub(crate) use helpers::*;

impl AppCore {
    /// Thread này là nhóm? Ưu tiên registry id nhóm lấy từ `getlg/v3` + mọi
    /// nguồn phát hiện (preload `isGroup`, sync `conv_type=2`, WS msgKey
    /// `group/`). Id nhóm thật có thể toàn chữ số nên heuristic
    /// `is_group_thread` không đủ; fallback heuristic cho id kiểu cũ.
    pub(crate) fn is_group(&self, thread_id: &str) -> bool {
        let clean = normalize_group_id(thread_id);
        if is_group_thread(thread_id) {
            return true;
        }
        let gids = self.db.group_ids();
        gids.contains(thread_id)
            || gids.contains(&clean)
            || self.db.conversation_type(&clean).as_deref() == Some("group")
    }

    pub async fn threads(&self) -> Result<Vec<Value>, String> {
        let parts = self.session_parts()?;
        let guard = self.session_guard_for_uid(parts.uid.clone());
        let mut ctx = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let secret = parts.secret;
        let imei = parts.imei;
        let cookies = parts.cookies;

        // Dọn globalId 32 ký tự rác từng lọt vào group_ids / conversations ở bản cũ.
        if self.check_session_guard(&guard) {
            self.db.prune_stale_global_id_groups();
        }

        let group_host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());

        // Bạn bè & OA đã theo dõi (1-1): dùng cache singleflight dùng chung `fetch_friends_raw`
        // (`count: 20000, incInvalid: 1, actiontime: 0`), dùng chung giữa Danh bạ và Đồng bộ.
        let raw_friends = self.fetch_friends_raw(false).await?;
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        let mut out = Vec::new();
        let mut seen_friend = std::collections::HashSet::<String>::new();
        let mut gid_pairs: Vec<(String, String, String)> = Vec::new();
        let mut send2me_id_found: Option<String> = None;
        let mut friend_db_ops: Vec<FriendDbEntry> = Vec::with_capacity(raw_friends.len());
        for f in &raw_friends {
            let id = id_text(f.get("userId").or_else(|| f.get("uid")));
            if id.is_empty() || !seen_friend.insert(id.clone()) {
                continue;
            }
            let name = f
                .get("displayName")
                .or_else(|| f.get("zaloName"))
                .or_else(|| f.get("username"))
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&id);
            let ftype = f.get("type").and_then(|x| x.as_i64()).unwrap_or(0);
            let avatar = clean_media_url(f.get("avatar").and_then(|x| x.as_str()).unwrap_or(""));
            let is_cloud = is_my_documents_profile(f, name, &avatar);
            let is_oa = !is_cloud && friend_is_oa(f, name, ftype);
            if is_cloud {
                send2me_id_found = Some(id.clone());
            }
            if let Some(real_name) = f
                .get("displayName")
                .or_else(|| f.get("zaloName"))
                .or_else(|| f.get("name"))
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
            {
                let mode = if is_cloud {
                    FriendConvMode::Cloud
                } else if !is_oa {
                    // Chỉ cập nhật tên/avatar cho hội thoại đã tồn tại trong DB; không chèn
                    // hàng trăm bạn bè chưa từng nhắn tin (`last_ts = 0`) vào bảng conversations.
                    FriendConvMode::ExistingUser
                } else {
                    FriendConvMode::None
                };
                friend_db_ops.push(FriendDbEntry {
                    uid: id.clone(),
                    name: real_name.to_string(),
                    avatar: avatar.clone(),
                    mode,
                });
            }
            if let Some(gid) = f
                .get("globalId")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty() && *s != id)
            {
                gid_pairs.push((gid.to_string(), id.clone(), name.to_string()));
            }
            out.push(build_friend_thread_row(
                f,
                &id,
                name,
                &avatar,
                ftype,
                is_oa,
                is_cloud,
            ));
        }
        if send2me_id_found.is_some() || !friend_db_ops.is_empty() {
            let db_fr = self.db.clone();
            let core_chk = self.clone();
            let guard_chk = guard.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if core_chk.check_session_guard(&guard_chk) {
                    batch_persist_friend_identities(&db_fr, send2me_id_found.as_deref(), &friend_db_ops);
                }
            })
            .await;
        }
        let me_uid_hint = ctx.uid.clone().unwrap_or_default();
        let me_global = self
            .own_profile()
            .await
            .ok()
            .and_then(|p| p.get("global").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        if !me_global.is_empty() {
            self.db.set_setting("me_global", &me_global);
        }
        if !me_global.is_empty() && !me_uid_hint.is_empty() {
            gid_pairs.push((me_global.clone(), me_uid_hint.clone(), "Cloud của tôi".into()));
        }
        // Di trú mọi bản ghi globalId cũ trong SQLite về uid số thật trên blocking pool
        // (chỉ chạy 1 lần mỗi phiên đăng nhập; khi có `idx_messages_sender` chỉ mất vài ms).
        static GID_MIGRATED_KEY: std::sync::OnceLock<std::sync::Mutex<(u64, String)>> =
            std::sync::OnceLock::new();
        let need_gid_migrate = {
            let m = GID_MIGRATED_KEY.get_or_init(|| std::sync::Mutex::new((0, String::new())));
            let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
            let key = (guard.session_gen, me_uid_hint.clone());
            if *g != key {
                *g = key;
                true
            } else {
                false
            }
        };
        if need_gid_migrate && !gid_pairs.is_empty() {
            let db_mig = self.db.clone();
            let core_chk = self.clone();
            let guard_chk = guard.clone();
            let me_g = me_global.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if core_chk.check_session_guard(&guard_chk) {
                    db_mig.migrate_global_ids(&gid_pairs, &me_g);
                }
            })
            .await;
        }

        // Nhóm: gọi `getlg/v4` dạng plain GET trước để lấy
        // TOÀN BỘ `gridVerMap` (đầy đủ hơn v3 vốn incremental), sau đó vẫn giữ `getlg/v3`.
        let mut seen_groups = std::collections::HashSet::<String>::new();
        if let Ok(g4) = zalo_core::api::pc_get_plain(
            &ctx,
            &secret,
            &group_host,
            "/api/group/getlg/v4",
            Some(&cookies),
        )
        .await
        {
            if !self.check_session_guard(&guard) {
                return Err("phiên đã thay đổi".into());
            }
            if let Some(map) = g4.pointer("/data/gridVerMap").and_then(Value::as_object) {
                let v4_ids: Vec<String> = map
                    .keys()
                    .map(|k| normalize_group_id(k))
                    .filter(|id| !id.is_empty() && !looks_like_global_id(id))
                    .collect();
                if !v4_ids.is_empty() {
                    self.db.merge_group_ids(&v4_ids);
                }
            }
        }

        let mut groups_fetched = false;
        for page in 1..=5u32 {
            let Ok(g) = zalo_core::api::pc_get_with_cookies(
                &ctx,
                &secret,
                &group_host,
                "/api/group/getlg/v3",
                &json!({
                    "page": page,
                    "count": 50,
                    "avatar_size": 120,
                    "member_avatar_size": 60,
                    "imei": imei,
                }),
                Some(&cookies),
            )
            .await
            else {
                break;
            };
            if !self.check_session_guard(&guard) {
                return Err("phiên đã thay đổi".into());
            }
            let Some(arr) = g
                .get("data")
                .and_then(|d| d.get("groups"))
                .and_then(|x| x.as_array())
            else {
                break;
            };
            if arr.is_empty() {
                break;
            }
            groups_fetched = true;
            let group_ids = collect_getlg_groups(self, arr, &mut out);
            for gid in &group_ids {
                seen_groups.insert(gid.clone());
            }
            self.db.merge_group_ids(&group_ids);
            if arr.len() < 50 {
                break;
            }
        }
        if !groups_fetched {
            // Fallback shape cũ (payload rỗng) — sống cùng server cũ.
            if let Ok(g) = zalo_core::api::pc_get_with_cookies(
                &ctx,
                &secret,
                &group_host,
                "/api/group/getlg/v3",
                &json!({}),
                Some(&cookies),
            )
            .await
            {
                if !self.check_session_guard(&guard) {
                    return Err("phiên đã thay đổi".into());
                }
                if let Some(arr) = g
                    .get("data")
                    .and_then(|d| d.get("groups"))
                    .and_then(|x| x.as_array())
                {
                    let group_ids = collect_getlg_groups(self, arr, &mut out);
                    for gid in &group_ids {
                        seen_groups.insert(gid.clone());
                    }
                    self.db.merge_group_ids(&group_ids);
                }
            }
        }
        let _ = seen_groups;

        // Tin nhắn cuối + số chưa đọc (preloadconvers/get-last-msgs) và cache SQLite.
        let mut unread: std::collections::HashSet<String> = std::collections::HashSet::new();
        // Mốc đọc server (`clearUnreads[].lastMsgId`): mọi tin đến mốc này đã
        // đọc trên thiết bị nào đó — tin sau mốc mới là chưa đọc (đối chiếu
        // app PC chính thức: UnreadManager.update + isRead).
        let mut watermarks: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut last_by_thread: std::collections::HashMap<String, (String, i64, i64)> =
            std::collections::HashMap::new();
        let me_uid = ctx.uid.clone().unwrap_or_default();
        let db_lmm = self.db.clone();
        let (local_map, local_ts_before) = tokio::task::spawn_blocking(move || {
            db_lmm.local_latest_ts_and_msg_map(
                crate::db::Db::LOCAL_MSG_MAP_MAX_THREADS,
                crate::db::Db::LOCAL_MSG_MAP_MAX_BYTES,
            )
        })
        .await
        .unwrap_or_else(|_| ("{}".into(), std::collections::HashMap::new()));
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        let preload_res = match zalo_core::api::pc_get_with_cookies(
            &ctx,
            &secret,
            "https://tt-convers-wpa.chat.zalo.me",
            "/api/preloadconvers/get-last-msgs",
            &json!({"threadIdLocalMsgId": local_map, "imei": imei}),
            Some(&cookies),
        )
        .await
        {
            Ok(p) => Ok(p),
            Err(e) => {
                // Lỗi có thể do phiên hết hạn (`Coded{600}: zpw_sek bị thiếu hoặc không đúng`)
                // -> validate & force_logout về màn QR thay vì nằm trong shell "không gửi được" (#79).
                self.note_session_error_if_auth(&e);
                eprintln!(
                    "[chat] get-last-msgs lỗi ({e}) -> thử lại với threadIdLocalMsgId rỗng"
                );
                match zalo_core::api::pc_get_with_cookies(
                    &ctx,
                    &secret,
                    "https://tt-convers-wpa.chat.zalo.me",
                    "/api/preloadconvers/get-last-msgs",
                    &json!({"threadIdLocalMsgId": "{}", "imei": imei}),
                    Some(&cookies),
                )
                .await
                {
                    Ok(p) => Ok(p),
                    Err(e2) => {
                        self.note_session_error_if_auth(&e2);
                        eprintln!("[chat] get-last-msgs fallback lỗi: {e2}");
                        Err(e2)
                    }
                }
            }
        };
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        let mut group_tip_ts: std::collections::HashMap<String, i64> =
            std::collections::HashMap::new();
        let mut had_new_1v1 = false;
        let mut had_new_oa = false;
        if let Ok(p) = preload_res {
            if let Some(arr) = p
                .get("data")
                .and_then(|d| d.get("clearUnreads"))
                .and_then(|x| x.as_array())
            {
                for u in arr {
                    let id = u.get("idTo").and_then(|x| x.as_str()).unwrap_or("");
                    if id.is_empty() {
                        continue;
                    }
                    // `clearUnreads` là danh sách MỐC ĐÃ ĐỌC trên server (`lastMsgId`).
                    // KHÔNG nhét mù quáng vào `unread` (làm nhóm trống kẹt unread=1 mãi);
                    // chỉ lưu `watermarks` để `resolve_unread` đối chiếu tin mới sau mốc.
                    let last_msg = u
                        .get("lastMsgId")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    if !last_msg.is_empty() && last_msg != "0" {
                        watermarks.insert(id.to_string(), last_msg);
                    }
                }
            }
            let preload_msgs: Vec<(Value, bool, bool)> = p
                .pointer("/data/msgs")
                .and_then(|x| x.as_array())
                .into_iter()
                .flatten()
                .map(|m| (m.clone(), false, false))
                .chain(
                    p.pointer("/data/groupMsgs")
                        .and_then(|x| x.as_array())
                        .into_iter()
                        .flatten()
                        .map(|m| (m.clone(), true, false)),
                )
                .chain(
                    p.pointer("/data/pageMsgs")
                        .and_then(|x| x.as_array())
                        .into_iter()
                        .flatten()
                        .map(|m| (m.clone(), false, true)),
                )
                .chain(
                    p.pointer("/data/oaMsgs")
                        .and_then(|x| x.as_array())
                        .into_iter()
                        .flatten()
                        .map(|m| (m.clone(), false, true)),
                )
                .chain(
                    p.pointer("/data/znsMsgs")
                        .and_then(|x| x.as_array())
                        .into_iter()
                        .flatten()
                        .map(|m| (m.clone(), false, true)),
                )
                .collect();
            if !preload_msgs.is_empty() {
                let core_pre = self.clone();
                let guard_pre = guard.clone();
                let me_uid_pre = me_uid.clone();
                let local_ts_pre = local_ts_before.clone();
                let ingested = tokio::task::spawn_blocking(move || {
                    ingest_preload_messages_blocking(
                        &core_pre,
                        &guard_pre,
                        &me_uid_pre,
                        &local_ts_pre,
                        preload_msgs,
                    )
                })
                .await
                .map_err(|e| e.to_string())?;
                let Some((pre_unread, pre_last, new_gaps, pre_tips, new_1v1, new_oa)) = ingested
                else {
                    return Err("phiên đã thay đổi".into());
                };
                for tid in pre_unread {
                    unread.insert(tid);
                }
                last_by_thread.extend(pre_last);
                group_tip_ts.extend(pre_tips);
                had_new_1v1 = new_1v1;
                had_new_oa = new_oa;
                if !new_gaps.is_empty() {
                    if let Ok(mut map) = self.pending_group_gaps.lock() {
                        for (gid, prev_ts) in new_gaps {
                            map.entry(gid).or_insert(prev_ts);
                        }
                    }
                }
            }
        }

        // Silent catchup:
        // - Nếu 1:1 có tin mới hơn mốc SQLite cục bộ -> kích hoạt kéo hàng đợi WS 510 (debounce 20s)
        //   để lấp mọi tin chưa về qua push mà không cần xác nhận trên điện thoại.
        // - Nếu OA có tin mới hơn mốc cục bộ -> kích hoạt kéo bổ sung các hàng đợi OA WS (513/516/518).
        // - Nếu nhóm đang có khoảng trống trong `pending_group_gaps` -> kéo ngầm `/api/group/history`
        //   tối đa 5 nhóm mới nhất mỗi chu kỳ; CHỈ xoá khỏi `pending_group_gaps` khi `sync_group_history_catchup`
        //   thực sự hoàn tất, để nhóm #6..N tự động được bù đầy đủ ở chu kỳ kế tiếp mà không bị tin ngọn che lấp!
        if had_new_1v1 {
            let _ = self.request_old_messages(false);
        }
        if had_new_oa {
            let _ = self.request_old_oa_messages();
        }
        let pending_snapshot: Vec<(String, i64)> = self
            .pending_group_gaps
            .lock()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
            .unwrap_or_default();
        if !pending_snapshot.is_empty() {
            let mut g_list: Vec<(i64, String)> = pending_snapshot
                .into_iter()
                .filter(|(gid, _)| !self.group_hist_cooling(gid))
                .map(|(gid, prev_ts)| {
                    let sort_ts = group_tip_ts
                        .get(&gid)
                        .copied()
                        .or_else(|| last_by_thread.get(&gid).map(|x| x.1))
                        .or_else(|| local_ts_before.get(&gid).copied())
                        .unwrap_or(prev_ts);
                    (sort_ts, gid)
                })
                .collect();
            g_list.sort_by(|a, b| b.0.cmp(&a.0));
            g_list.truncate(10);
            if !g_list.is_empty() {
                let mut set = tokio::task::JoinSet::new();
                for (_, gid) in g_list {
                    self.mark_group_hist(&gid);
                    let core = self.clone();
                    set.spawn(async move {
                        let ok = core.sync_group_history_catchup(&gid, 100).await.is_some();
                        (gid, ok)
                    });
                }
                let mut completed_gids = Vec::new();
                let _ = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                    while let Some(joined) = set.join_next().await {
                        if let Ok((done_gid, true)) = joined {
                            completed_gids.push(done_gid);
                        }
                    }
                })
                .await;
                if !completed_gids.is_empty() && self.check_session_guard(&guard) {
                    if let Ok(mut map) = self.pending_group_gaps.lock() {
                        for done_gid in completed_gids {
                            map.remove(&done_gid);
                        }
                    }
                }
            }
        }

        // Hợp nhất các hội thoại người dùng chủ động đánh dấu "Chưa đọc" trên server (`getUnreadMark`).
        if let Ok(marked) = self.get_unread_marks().await {
            for id in marked {
                // Xoá `last_seen_ts` cục bộ để `resolve_unread` không bị `locally_read` đè về 0.
                self.db.mark_thread_unread(&id);
                unread.insert(id);
            }
        }
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }

        // Nạp preview tin cuối theo lô trong 1 lần khóa DB trên blocking pool (tận dụng index
        // `idx_messages_thread_type_ts` + `idx_messages_thread_ts_id` -> ~3ms cho 700 hội thoại).
        let out_ids: Vec<String> = out
            .iter()
            .filter_map(|t| t.get("id").and_then(|x| x.as_str()).map(str::to_string))
            .filter(|id| !id.is_empty())
            .collect();
        let db_prev = self.db.clone();
        let local_previews = tokio::task::spawn_blocking(move || db_prev.latest_previews_batch(&out_ids))
            .await
            .unwrap_or_default();

        for t in out.iter_mut() {
            let id = t.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if let Some((text, ts, count)) = last_by_thread.get(&id) {
                if !text.is_empty() {
                    let preview: String = text.chars().take(120).collect();
                    t["last"] = json!(preview);
                }
                t["lastTs"] = json!(ts);
                if *count > 0 {
                    t["unread"] = json!(count);
                }
            }
            if unread.contains(&id) {
                if t.get("unread").and_then(|x| x.as_i64()).unwrap_or(0) == 0 {
                    t["unread"] = json!(1);
                }
                if t.get("last").and_then(|x| x.as_str()).unwrap_or("").is_empty() {
                    t["last"] = json!("Tin nhắn mới");
                }
            }
            let is_group = t.get("group").and_then(Value::as_bool).unwrap_or(false);
            if let Some((mt, text, ts, dir, sender)) = local_previews.get(&id) {
                let ts = *ts;
                let cur_ts = t.get("lastTs").and_then(|x| x.as_i64()).unwrap_or(0);
                // `get-last-msgs` đã ghi sẵn vào SQLite phía trên, nên luôn dùng `local_previews`
                // làm nguồn chuẩn duy nhất khi `ts >= cur_ts` để tránh nháy qua lại giữa 2 dạng preview.
                if ts > 0 && ts >= cur_ts {
                    let base = if text.trim().is_empty() || text == "[Tin nhắn]" {
                        media_label(mt).to_string()
                    } else {
                        text.chars().take(120).collect()
                    };
                    let formatted = format_sidebar_preview(is_group, dir, sender, &base);
                    if !formatted.is_empty() {
                        t["last"] = json!(formatted);
                    }
                    if ts > cur_ts {
                        t["lastTs"] = json!(ts);
                    }
                }
            }
        }
        // Giải mã mọi `globalId` 32 ký tự còn sót trong SQLite (nhóm, OA chưa kết bạn,
        // Cloud `My Documents`, người lạ từ sync-v2) qua `GET /api/gid/decrypt` rồi di trú
        // về ID số trước khi gộp danh sách hội thoại.
        // QUAN TRỌNG: Tách riêng nhóm (`conv_type == "group"`) để gọi `group_infos_bulk`
        // (getmg-v2), TUYỆT ĐỐI KHÔNG truyền ID nhóm vào `user_profiles_bulk` (getprofiles/v2)
        // vì không gian ID số nhóm và cá nhân độc lập nhau — gọi nhầm sẽ ghi đè tên nhóm thành tên user lạ!
        let mut unresolved_group_gids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut unresolved_gids: Vec<String> = Vec::new();
        for r in self.db.conversations() {
            if looks_like_global_id(&r.id) {
                if r.conv_type == "group" {
                    unresolved_group_gids.insert(r.id.clone());
                }
                unresolved_gids.push(r.id);
            }
        }
        if !unresolved_gids.is_empty() {
            let dec = self.decrypt_global_ids(&unresolved_gids).await;
            if !self.check_session_guard(&guard) {
                return Err("phiên đã thay đổi".into());
            }
            if !dec.is_empty() {
                let mut dec_group_ids: Vec<String> = Vec::new();
                let mut dec_user_uids: Vec<String> = Vec::new();
                let mut dec_pairs: Vec<(String, String, String)> = Vec::with_capacity(dec.len());
                for (gid, uid) in dec {
                    if unresolved_group_gids.contains(&gid) || self.is_group(&uid) {
                        if !dec_group_ids.iter().any(|x| x == &uid) {
                            dec_group_ids.push(uid.clone());
                        }
                    } else if !dec_user_uids.iter().any(|x| x == &uid) {
                        dec_user_uids.push(uid.clone());
                    }
                    dec_pairs.push((gid, uid, String::new()));
                }
                self.db.migrate_global_ids(&dec_pairs, &me_global);
                if !dec_group_ids.is_empty() {
                    self.db.merge_group_ids(&dec_group_ids);
                    let _ = self.group_infos_bulk(&dec_group_ids).await;
                    if !self.check_session_guard(&guard) {
                        return Err("phiên đã thay đổi".into());
                    }
                }
                if !dec_user_uids.is_empty() {
                    let _ = self.user_profiles_bulk(&dec_user_uids).await;
                    if !self.check_session_guard(&guard) {
                        return Err("phiên đã thay đổi".into());
                    }
                }
            }
        }

        // Đồng bộ danh sách hội thoại tắt thông báo từ server (`getmute`, best-effort)
        // vào SQLite (không tạo dòng ma) + giữ tập overlay cho cả nhóm/bạn bè chưa nằm trong `conversations`.
        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let server_muted: std::collections::HashSet<String> = match self.get_mute().await {
            Ok(v) => {
                if !self.check_session_guard(&guard) {
                    return Err("phiên đã thay đổi".into());
                }
                let muted_ids = parse_muted_ids(&v, now_sec);
                self.db.sync_muted_flags(&muted_ids);
                muted_ids.into_iter().collect()
            }
            Err(_) => {
                if !self.check_session_guard(&guard) {
                    return Err("phiên đã thay đổi".into());
                }
                self.db.server_muted_ids()
            }
        };

        // Chỉ chạy quét nâng cấp OA đúng 1 lần mỗi phiên đăng nhập (tránh quét messages mỗi 45s).
        static OA_UPGRADED_KEY: std::sync::OnceLock<std::sync::Mutex<(u64, String)>> =
            std::sync::OnceLock::new();
        let need_oa_scan = {
            let m = OA_UPGRADED_KEY.get_or_init(|| std::sync::Mutex::new((0, String::new())));
            let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
            let key = (guard.session_gen, me_uid.clone());
            if *g != key {
                *g = key;
                true
            } else {
                false
            }
        };
        if need_oa_scan {
            let friend_ids: std::collections::HashSet<String> = out
                .iter()
                .filter(|t| {
                    t.get("isFriend").and_then(Value::as_bool).unwrap_or(false)
                        && !t.get("group").and_then(Value::as_bool).unwrap_or(false)
                        && !t.get("oa").and_then(Value::as_bool).unwrap_or(false)
                        && !t.get("cloud").and_then(Value::as_bool).unwrap_or(false)
                })
                .filter_map(|t| t.get("id").and_then(Value::as_str).map(str::to_string))
                .collect();
            let db_oa = self.db.clone();
            let core_chk = self.clone();
            let guard_chk = guard.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if core_chk.check_session_guard(&guard_chk) {
                    let _ = db_oa.upgrade_oa_conversations_from_messages(&friend_ids);
                }
            })
            .await;
        }
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }

        // Vật chất hoá đầy đủ: hội thoại ngoài friends/groups (Cloud của tôi,
        // My Documents, người lạ, OA chưa có trong danh bạ) hiện nếu có tin cuối,
        // và mọi thread đã sync được lưu trong registry — kể cả khi server
        // `get-last-msgs` không trả. Thread ẩn vẫn trả về kèm cờ `hidden`.
        let registry = self.db.conversations();
        let group_ids = self.db.group_ids();
        let names = self.db.user_names();
        merge_thread_sources(
            &mut out,
            &last_by_thread,
            &unread,
            &watermarks,
            &registry,
            &self.db,
            &me_uid,
            &names,
            &group_ids,
        );
        // Đảm bảo hội thoại Cloud của tôi / My Documents luôn hiện trong danh sách nếu đã biết `send2me_id`
        // (từ `getLoginInfo` hoặc lần đồng bộ trước), kể cả khi tài khoản chưa gửi tin Cloud nào.
        if !out
            .iter()
            .any(|t| t.get("cloud").and_then(Value::as_bool).unwrap_or(false))
        {
            if let Some(cloud_id) = self.send2me_id() {
                if let Some(existing) = out
                    .iter_mut()
                    .find(|t| t.get("id").and_then(Value::as_str) == Some(cloud_id.as_str()))
                {
                    existing["cloud"] = json!(true);
                    existing["isFriend"] = json!(false);
                    existing["oa"] = json!(false);
                } else {
                    self.db
                        .remember_conversation(&cloud_id, "Cloud của tôi", "", "cloud");
                    out.push(json!({
                        "id": cloud_id,
                        "name": "Cloud của tôi",
                        "avatar": "",
                        "group": false,
                        "oa": false,
                        "cloud": true,
                        "isFriend": false,
                        "last": "",
                        "lastTs": 0,
                        "unread": 0,
                        "derived": true,
                    }));
                }
            }
        }
        if !server_muted.is_empty() {
            for t in out.iter_mut() {
                let id = t.get("id").and_then(|x| x.as_str()).unwrap_or("");
                if !id.is_empty() && server_muted.contains(id) {
                    t["muted"] = json!(true);
                }
            }
        }
        // Backfill tên nhóm còn thiếu ("Nhóm <id>"/fallback id) qua getmg-v2,
        // và tự chữa lành đúng 1 lần các nhóm `derived` (ngoài 5 trang getlg/v3) từng bị
        // `user_profiles_bulk` phiên bản cũ ghi đè tên user lạ lên tên nhóm.
        enrich_missing_group_names(self, &mut out).await;
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        if self.db.setting("group_names_healed_v1").as_deref() != Some("1") {
            let derived_gids: Vec<String> = out
                .iter()
                .filter(|t| {
                    t.get("group").and_then(Value::as_bool).unwrap_or(false)
                        && t.get("derived").and_then(Value::as_bool).unwrap_or(false)
                })
                .filter_map(|t| t.get("id").and_then(Value::as_str).map(str::trim))
                .filter(|id| !id.is_empty() && !looks_like_global_id(id))
                .map(str::to_string)
                .collect();
            if !derived_gids.is_empty() {
                let infos = self.group_infos_bulk(&derived_gids).await;
                if !self.check_session_guard(&guard) {
                    return Err("phiên đã thay đổi".into());
                }
                let gmap_heal: std::collections::HashMap<&str, &Value> = infos
                    .iter()
                    .filter_map(|g| {
                        let id = g.get("id").and_then(Value::as_str)?;
                        (!id.is_empty()).then_some((id, g))
                    })
                    .collect();
                if !gmap_heal.is_empty() {
                    for t in out.iter_mut() {
                        let id = t.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let Some(g) = gmap_heal.get(id.as_str()) else {
                            continue;
                        };
                        let name = g.get("name").and_then(Value::as_str).unwrap_or("").trim();
                        if !name.is_empty() {
                            t["name"] = json!(name);
                        }
                        let avatar = g.get("avatar").and_then(Value::as_str).unwrap_or("");
                        if !avatar.is_empty()
                            && t.get("avatar")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .is_empty()
                        {
                            t["avatar"] = json!(avatar);
                        }
                        if let Some(avs) = g
                            .get("memberAvatars")
                            .and_then(Value::as_array)
                            .filter(|a| !a.is_empty())
                        {
                            let has_avs = t
                                .get("memberAvatars")
                                .and_then(Value::as_array)
                                .map(|a| !a.is_empty())
                                .unwrap_or(false);
                            if !has_avs {
                                t["memberAvatars"] = json!(avs);
                            }
                        }
                        let total = g.get("total").and_then(Value::as_i64).unwrap_or(0);
                        if total > 0 {
                            t["member"] = json!(total);
                        }
                    }
                    self.db.set_setting("group_names_healed_v1", "1");
                }
            } else {
                self.db.set_setting("group_names_healed_v1", "1");
            }
        }
        enrich_missing_user_names(self, &mut out).await;
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        // Hợp nhất tên gợi nhớ (alias) người dùng đã đặt (`GET /api/alias/list/v2`, 12205).
        // Giữ bản alias gần nhất theo `(session_gen, me_uid)` nếu API alias tạm lỗi để tên gợi nhớ không bị nháy
        // về tên gốc trên hàng loạt thẻ hội thoại.
        let aliases_map = match self.get_aliases().await {
            Ok(m) => {
                if !self.check_session_guard(&guard) {
                    return Err("phiên đã thay đổi".into());
                }
                self.replace_alias_cache(&m);
                m
            }
            Err(_) => {
                if !self.check_session_guard(&guard) {
                    return Err("phiên đã thay đổi".into());
                }
                self.cached_aliases_for_session()
            }
        };
        if !aliases_map.is_empty() {
            for t in out.iter_mut() {
                if t.get("group").and_then(|x| x.as_bool()).unwrap_or(false) {
                    continue;
                }
                let id = t.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if let Some(al) = aliases_map.get(&id).filter(|s| !s.trim().is_empty()) {
                    t["name"] = json!(al);
                    t["alias"] = json!(al);
                }
            }
        }
        // Gắn metadata người gửi tin cuối (`lastMine`, `lastSender`) theo lô trong 1 lần đọc WAL,
        // tái sử dụng bảng `names` đã nạp thay vì truy vấn N+1 dưới khóa writer.
        let meta_ids: Vec<String> = out
            .iter()
            .filter_map(|t| t.get("id").and_then(|x| x.as_str()).map(str::to_string))
            .filter(|id| !id.is_empty())
            .collect();
        let sender_meta = self.db.latest_sender_meta_batch(&meta_ids, &names);
        let my_msg_threads = self.db.threads_with_my_messages();
        for t in out.iter_mut() {
            let id = t.get("id").and_then(|x| x.as_str()).unwrap_or("");
            let mut has_my_msg = my_msg_threads.contains(id);
            if let Some((mine, sender)) = sender_meta.get(id) {
                t["lastMine"] = json!(*mine);
                if *mine {
                    has_my_msg = true;
                }
                if !sender.is_empty() {
                    t["lastSender"] = json!(sender);
                }
            }
            if has_my_msg {
                t["hasMyMsg"] = json!(true);
            }
        }
        self.db.shrink_memory();
        let unread_count = out
            .iter()
            .filter(|t| t.get("unread").and_then(|x| x.as_i64()).unwrap_or(0) > 0)
            .count();
        eprintln!(
            "[chat] threads -> {} hội thoại ({} unread)",
            out.len(),
            unread_count
        );
        Ok(out)
    }

    /// Đọc lịch sử thuần SQLite cục bộ (< 1ms, không gọi mạng) để mở hội thoại
    /// tức thì theo cơ chế Stale-While-Revalidate.
    pub fn history_local(
        &self,
        thread_id: &str,
        before_ts: Option<i64>,
        after_ts: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Value>, String> {
        let limit = limit.clamp(1, 200);
        self.db.history(thread_id, before_ts, after_ts, limit)
    }

    /// Đọc trực tiếp cửa sổ tin nhắn xung quanh một mốc thời gian `target_ts`
    /// (`before` tin cũ hơn + `after` tin mới hơn) từ SQLite cục bộ (< 2ms),
    /// phục vụ nhảy thẳng tới kết quả tìm kiếm rất xa mà không cần cuộn từng trang.
    pub fn history_around(
        &self,
        thread_id: &str,
        target_ts: i64,
        before: usize,
        after: usize,
    ) -> Result<(Vec<Value>, bool, bool), String> {
        self.db.history_around(thread_id, target_ts, before, after)
    }

    /// Đồng bộ nền lịch sử từ server cho hội thoại đang mở:
    /// - Xin server đẩy lại reaction cũ (WS 610/611) và hàng đợi tin nhắn gần đây (WS 510/511,
    ///   debounce 20s — chạy ngầm không bật popup điện thoại).
    /// - Nếu là nhóm, gọi `GET /api/group/history` và cache vào SQLite.
    /// Trả về `Ok(true)` nếu có thêm/cập nhật tin nhắn trong SQLite.
    pub async fn sync_history_remote(&self, thread_id: &str, limit: u32) -> Result<bool, String> {
        let is_group = self.is_group(thread_id);
        if let Err(e) = self.request_old_reactions(thread_id) {
            eprintln!("[chat] requestOldReactions {thread_id}: {e}");
        }
        if let Err(e) = self.request_old_messages(is_group) {
            eprintln!("[chat] requestOldMessages {thread_id}: {e}");
        }
        if !is_group {
            // Với hội thoại OA / ZNS: đồng thời kéo bổ sung các queue OA WS (513/516/518) có debounce 20s.
            let is_oa_thread = self
                .db
                .conversations()
                .into_iter()
                .any(|c| c.id == thread_id && c.conv_type == "oa");
            if is_oa_thread {
                let _ = self.request_old_oa_messages();
            }
            return Ok(false);
        }
        self.sync_group_history_once(thread_id, limit).await
    }

    /// Kéo lịch sử nhóm qua `GET /api/group/history` và lưu trực tiếp vào SQLite.
    pub(crate) async fn sync_group_history_once(
        &self,
        thread_id: &str,
        limit: u32,
    ) -> Result<bool, String> {
        let _ = self.session_parts()?;
        Ok(self
            .sync_group_history_catchup(thread_id, limit)
            .await
            .unwrap_or(false))
    }

    /// Bản nội bộ trả `Some(touched)` khi HTTP `/api/group/history` thực sự thành công và commit xong
    /// dưới đúng `SessionGuard`, hoặc `None` khi lỗi mạng / timeout / đổi tài khoản giữa chừng.
    async fn sync_group_history_catchup(
        &self,
        thread_id: &str,
        limit: u32,
    ) -> Option<bool> {
        let limit = limit.clamp(1, 200);
        let parts = self.session_parts().ok()?;
        let guard = self.session_guard_for_uid(parts.uid.clone());
        let mut ctx = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let secret = parts.secret;
        let cookies = parts.cookies;

        let fetch_count = limit.clamp(40, 100);
        let group_host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &secret,
            &group_host,
            "/api/group/history",
            &json!({"grid": thread_id, "count": fetch_count}),
            Some(&cookies),
        )
        .await
        .ok()?;
        if !self.check_session_guard(&guard) {
            return None;
        }
        let msgs_arr = v
            .pointer("/data/groupMsgs")
            .or_else(|| v.get("groupMsgs"))
            .or_else(|| v.pointer("/data/msgs"))
            .or_else(|| v.get("msgs"))
            .and_then(|x| x.as_array())?
            .clone();

        let core_bg = self.clone();
        let guard_bg = guard.clone();
        let tid_bg = thread_id.to_string();
        let my_uid = ctx.uid.clone().unwrap_or_default();
        let (touched_init, had_unresolved_sender) = tokio::task::spawn_blocking(move || {
            if !core_bg.check_session_guard(&guard_bg) {
                return None;
            }
            let known_names = core_bg.db.user_names();
            let val_id = |obj: &Value, key: &str| -> String {
                match obj.get(key) {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                }
            };
            let mut touched = false;
            let mut had_unresolved = false;
            let mut newest: Option<(i64, String, String, String, String)> = None;
            let mut user_ops: Vec<FriendDbEntry> = Vec::new();
            for m in &msgs_arr {
                if !core_bg.check_session_guard(&guard_bg) {
                    return None;
                }
                let uid_from = val_id(m, "uidFrom");
                let mine =
                    uid_from == "0" || (!uid_from.is_empty() && uid_from == my_uid);
                let mtype = m.get("msgType").and_then(|x| x.as_str()).unwrap_or("");
                let content_value = m.get("content").cloned().unwrap_or(Value::Null);
                let mentions_val = extract_mentions_from_msg(m);
                let content = embed_meta_in_content(
                    m.get("content"),
                    m.get("quote"),
                    m.get("propertyExt"),
                    mentions_val.as_ref(),
                );
                let text = match group_history_text(mtype, &content_value) {
                    Some(text) => text,
                    None => {
                        let ids = deleted_ids_from_content(&content);
                        if !ids.is_empty() {
                            let (_, touched_tids) =
                                core_bg.db.delete_messages_by_ids_with_threads(&ids);
                            let mut notify_tids = touched_tids;
                            if !notify_tids.iter().any(|t| t == &tid_bg) {
                                notify_tids.push(tid_bg.clone());
                            }
                            for dtid in notify_tids {
                                core_bg.emit(
                                    "chat-event",
                                    json!({
                                        "type": "delete",
                                        "thread_id": dtid,
                                        "ids": ids,
                                    }),
                                );
                            }
                            touched = true;
                        }
                        continue;
                    }
                };
                let ts = m
                    .get("ts")
                    .and_then(|x| x.as_str())
                    .and_then(|s| s.parse::<i64>().ok())
                    .or_else(|| m.get("ts").and_then(|x| x.as_i64()))
                    .unwrap_or(0);
                if ts <= 0 {
                    continue;
                }
                let raw_sender = m.get("dName").and_then(|x| x.as_str()).unwrap_or("");
                if !raw_sender.is_empty() && !uid_from.is_empty() && uid_from != "0" {
                    user_ops.push(FriendDbEntry {
                        uid: uid_from.clone(),
                        name: raw_sender.to_string(),
                        avatar: String::new(),
                        mode: FriendConvMode::None,
                    });
                }
                let sender = if mine {
                    String::new()
                } else if !raw_sender.is_empty() {
                    raw_sender.to_string()
                } else if let Some(known) =
                    known_names.get(&uid_from).filter(|s| !s.trim().is_empty())
                {
                    known.clone()
                } else if !uid_from.is_empty() && uid_from != "0" {
                    had_unresolved = true;
                    uid_from.clone()
                } else {
                    String::new()
                };
                let mid = val_id(m, "msgId");
                let cid = val_id(m, "cliMsgId");
                let mid_opt = if mid.is_empty() { None } else { Some(mid.as_str()) };
                let cid_opt = if cid.is_empty() { None } else { Some(cid.as_str()) };
                if core_bg.db.is_message_deleted(&tid_bg, mid_opt, cid_opt, ts)
                    || core_bg.db.is_message_trashed_or_hidden(&tid_bg, mid_opt, cid_opt, ts)
                {
                    continue;
                }
                if mtype == "chat.undo" {
                    let ids = recalled_ids_from_content(&content);
                    if !ids.is_empty() && core_bg.db.recall_messages_by_ids(&ids) > 0 {
                        touched = true;
                        if newest.as_ref().map(|n| ts > n.0).unwrap_or(true) {
                            newest = Some((
                                ts,
                                "Tin nhắn đã được thu hồi".to_string(),
                                "chat.undo".to_string(),
                                mid,
                                cid,
                            ));
                        }
                        continue;
                    }
                }
                let sender_uid = if mine {
                    my_uid.clone()
                } else {
                    uid_from.clone()
                };
                let inserted = core_bg.db.cache_message_with_uid(
                    &tid_bg,
                    mine,
                    &sender,
                    &sender_uid,
                    &text,
                    ts,
                    mid_opt,
                    cid_opt,
                    mtype,
                    &content,
                );
                let retimed = !matches!(mtype, "chat.delete" | "chat.undo" | "recall")
                    && core_bg.db.adopt_server_ts(&tid_bg, mid_opt, ts);
                if inserted || retimed {
                    touched = true;
                }
                if mtype != "chat.delete" && newest.as_ref().map(|n| ts > n.0).unwrap_or(true) {
                    let already_recalled = !inserted
                        && is_message_recalled_in_db(&core_bg.db, &tid_bg, mid_opt, cid_opt);
                    let (eff_label, eff_type) = if already_recalled {
                        ("Tin nhắn đã được thu hồi".to_string(), "chat.undo".to_string())
                    } else {
                        (text.chars().take(120).collect(), mtype.to_string())
                    };
                    newest = Some((ts, eff_label, eff_type, mid, cid));
                }
            }
            if !user_ops.is_empty() && core_bg.check_session_guard(&guard_bg) {
                batch_persist_friend_identities(&core_bg.db, None, &user_ops);
            }
            if let Some((ts, label, mtype, mid, cid)) = newest {
                if core_bg.check_session_guard(&guard_bg) {
                    core_bg.db.update_conversation_last(
                        &tid_bg,
                        "group",
                        &label,
                        &mtype,
                        ts,
                        &mid,
                        &cid,
                    );
                }
            }
            Some((touched, had_unresolved))
        })
        .await
        .ok()
        .flatten()?;

        let mut touched = touched_init;
        if had_unresolved_sender && self.check_session_guard(&guard) {
            if self.resolve_unknown_senders(Some(thread_id), 80).await > 0 {
                touched = true;
            }
        }
        self.check_session_guard(&guard).then_some(touched)
    }

    /// Giải mã tên thật cho các người gửi chưa có tên trong `messages.sender`
    /// (thành viên nhóm ngoài danh bạ: globalId 32 ký tự hoặc uid số thuần).
    pub async fn resolve_unknown_senders(&self, thread_id: Option<&str>, limit: usize) -> usize {
        let guard = self.session_guard();
        if !self.check_session_guard(&guard) {
            return 0;
        }
        let db_read = self.db.clone();
        let tid_owned = thread_id.map(str::to_string);
        let (mut total, unresolved) = tokio::task::spawn_blocking(move || {
            let t = db_read.backfill_cached_sender_names();
            let u = db_read.unresolved_sender_ids(tid_owned.as_deref(), limit);
            (t, u)
        })
        .await
        .unwrap_or_default();
        if unresolved.is_empty() {
            return total;
        }
        let mut gids = Vec::new();
        let mut direct_uids = Vec::new();
        for s in &unresolved {
            if looks_like_global_id(s) {
                gids.push(s.clone());
            } else if s.len() >= 6 && s.bytes().all(|b| b.is_ascii_digit()) {
                direct_uids.push(s.clone());
            }
        }
        let gid_to_uid = if gids.is_empty() {
            std::collections::HashMap::new()
        } else {
            self.decrypt_global_ids(&gids).await
        };
        if !self.check_session_guard(&guard) {
            return total;
        }
        let mut uids_to_fetch: Vec<String> = direct_uids;
        for uid in gid_to_uid.values() {
            if !uid.is_empty() && !uids_to_fetch.iter().any(|x| x == uid) {
                uids_to_fetch.push(uid.clone());
            }
        }
        if uids_to_fetch.is_empty() {
            return total;
        }
        let mut profs = self.user_profiles_bulk(&uids_to_fetch).await;
        if !self.check_session_guard(&guard) {
            return total;
        }
        let extract_name = |p: &Value, uid: &str| -> String {
            p.get("name")
                .or_else(|| p.get("displayName"))
                .or_else(|| p.get("dName"))
                .or_else(|| p.get("zaloName"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != uid)
                .unwrap_or("")
                .to_string()
        };
        let missing_uids: Vec<String> = uids_to_fetch
            .iter()
            .filter(|uid| {
                profs
                    .get(uid.as_str())
                    .map(|p| extract_name(p, uid).is_empty())
                    .unwrap_or(true)
            })
            .cloned()
            .collect();
        if !missing_uids.is_empty() {
            let extra = self.group_member_profiles_bulk(&missing_uids).await;
            for (uid, p) in extra {
                profs.entry(uid).or_insert(p);
            }
        }
        if profs.is_empty() || !self.check_session_guard(&guard) {
            return total;
        }
        let mut mapping: Vec<(String, String)> = Vec::new();
        for (uid, p) in &profs {
            let name = extract_name(p, uid);
            if !name.is_empty() {
                mapping.push((uid.clone(), name));
            }
        }
        for (gid, uid) in &gid_to_uid {
            if let Some(p) = profs.get(uid) {
                let name = extract_name(p, uid);
                if !name.is_empty() {
                    mapping.push((gid.clone(), name));
                }
            }
        }
        if self.check_session_guard(&guard) {
            let db_write = self.db.clone();
            total += tokio::task::spawn_blocking(move || db_write.resolve_sender_names(&mapping))
                .await
                .unwrap_or(0);
        }
        total
    }

    pub async fn history(
        &self,
        thread_id: &str,
        before_ts: Option<i64>,
        after_ts: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Value>, String> {
        let guard = self.session_guard();
        let limit = limit.clamp(1, 200);
        if before_ts.is_none() {
            let _ = self.sync_history_remote(thread_id, limit).await;
        }
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        let _ = self.resolve_unknown_senders(Some(thread_id), 80).await;
        if !self.check_session_guard(&guard) {
            return Err("phiên đã thay đổi".into());
        }
        self.history_local(thread_id, before_ts, after_ts, limit)
    }

    pub async fn send_text(&self, thread_id: &str, text: &str) -> Result<Value, String> {
        self.send_text_with(thread_id, text, None, None).await
    }

    /// Gửi tin nhắn văn bản kèm trích dẫn (quote) hoặc nhắc tên (mention):
    /// - 1-1 text: `POST {chat}/api/message/sms` (11151)
    /// - Nhóm text: `POST {group}/api/group/sendmsg` (11163)
    /// - 1-1 quote: `POST {chat}/api/message/quote` (11771)
    /// - Nhóm quote: `POST {group}/api/group/quote` (11197)
    /// - Nhóm mention (không quote): `POST {group}/api/group/mention` (11198)
    pub async fn send_text_with(
        &self,
        thread_id: &str,
        text: &str,
        quote: Option<Value>,
        mentions: Option<Value>,
    ) -> Result<Value, String> {
        self.send_text_with_styles(thread_id, text, quote, mentions, None)
            .await
    }

    /// Gửi tin nhắn văn bản kèm quote/mention và tuỳ chọn định dạng Rich Text (`textProperties.styles`).
    pub async fn send_text_with_styles(
        &self,
        thread_id: &str,
        text: &str,
        quote: Option<Value>,
        mentions: Option<Value>,
        styles: Option<Value>,
    ) -> Result<Value, String> {
        self.send_text_with_id(thread_id, text, now_millis(), quote, mentions, styles)
            .await
            .map(|(value, _)| value)
    }

    /// Giữ cùng clientId cho tin tạm, các lần thử và bản lưu trong DB.
    pub async fn send_text_with_id(
        &self,
        thread_id: &str,
        text: &str,
        client_id: i64,
        mut quote: Option<Value>,
        mentions: Option<Value>,
        styles: Option<Value>,
    ) -> Result<(Value, bool), String> {
        let parts = self.session_parts()?;
        if self.is_pending_text_cancelled(client_id) {
            return Err("Tin nhắn đã bị huỷ".to_string());
        }
        let guard = self.session_guard_for_uid(parts.uid.clone());
        let my_uid = parts.uid.clone();
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let secret = parts.secret;
        let cookies = parts.cookies;
        let imei = ctx.imei.clone().unwrap_or_default();
        let is_group = self.is_group(thread_id);

        let text_props_str = styles
            .as_ref()
            .filter(|s| s.as_array().is_some_and(|a| !a.is_empty()))
            .map(|s| json!({ "styles": s, "ver": 0 }).to_string());
        let mut without_quote = false;
        let inner = loop {
            let (host_keys, fallback_host, path, mut payload) = build_send_route(
                is_group,
                thread_id,
                text,
                client_id,
                &imei,
                quote.as_ref(),
                mentions.as_ref(),
            );
            if let Some(tp) = text_props_str.as_ref() {
                payload["textProperties"] = Value::String(tp.clone());
            }
            let host = zalo_core::api::resolve_host(&self.service_map_value(), host_keys)
                .unwrap_or_else(|| fallback_host.to_string());
            let result =
                zalo_core::api::post_text(&ctx, &secret, &host, path, &payload, &cookies, || {
                    self.check_session_guard(&guard) && !self.is_pending_text_cancelled(client_id)
                })
                .await;
            if quote.as_ref().is_some_and(|q| !q.is_null()) && quote_rejected(&result) {
                quote = None;
                without_quote = true;
                continue;
            }
            // Lỗi transport nghi "phiên hết hạn" -> validate & force_logout nếu server xác nhận (#79).
            if let Err(e) = &result {
                self.note_session_error_if_auth(e);
            }
            let inner = result.map_err(|e| e.to_string())?;
            // Lỗi logic 600 (phiên hết hạn) từ chính response gửi tin -> validate (#79).
            let inner_ec = inner
                .get("error_code")
                .or_else(|| inner.pointer("/data/error_code"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if inner_ec == 600 {
                self.spawn_session_validate();
            }
            check_zalo_ec(&inner, "Gửi tin nhắn")?;
            break inner;
        };

        // Lưu msgId server trả về (hỗ trợ cả string lẫn number, cả /data/msgId lẫn /msgId) + clientId.
        let sent_msg_id = inner
            .get("data")
            .and_then(|d| d.get("msgId"))
            .or_else(|| inner.get("msgId"))
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();
        let cli_str = client_id.to_string();
        let base_content_val = match (quote.as_ref(), text_props_str.as_ref()) {
            (Some(q), Some(tp)) => Some(json!({
                "action": "rtf",
                "title": text,
                "text": text,
                "params": tp,
                "quote": q
            })),
            (None, Some(tp)) => Some(json!({
                "action": "rtf",
                "title": text,
                "text": text,
                "params": tp
            })),
            (Some(q), None) => Some(json!({ "text": text, "quote": q })),
            (None, None) => None,
        };
        let content_json = match (base_content_val, mentions.as_ref()) {
            (Some(v), m) => embed_meta_in_content(Some(&v), None, None, m),
            (None, Some(m)) => {
                let text_val = Value::String(text.to_string());
                let embedded = embed_meta_in_content(Some(&text_val), None, None, Some(m));
                if embedded == text {
                    String::new()
                } else {
                    embedded
                }
            }
            (None, None) => String::new(),
        };
        if self.check_session_guard(&guard) {
            self.db.cache_message_with_uid(
                thread_id,
                true,
                "",
                &my_uid,
                text,
                client_id,
                if sent_msg_id.is_empty() {
                    None
                } else {
                    Some(&sent_msg_id)
                },
                Some(&cli_str),
                "webchat",
                &content_json,
            );
            self.db.update_conversation_last(
                thread_id,
                if is_group { "group" } else { "user" },
                text,
                "webchat",
                client_id,
                &sent_msg_id,
                &cli_str,
            );
        }
        // Gửi xong thì hết "đang nhập".
        self.clear_typing(thread_id);
        Ok((
            json!({"ok": true, "msg": inner, "clientId": client_id, "msgId": sent_msg_id}),
            without_quote,
        ))
    }

    /// Gửi tin nhắn liên kết kèm thẻ xem trước (`POST {chat}/api/message/link` cho 1-1,
    /// `POST {group}/api/group/sendlink` cho nhóm) để cả ZaNeik lẫn điện thoại người nhận
    /// hiển thị đúng ảnh/tiêu đề/mô tả xem trước. Nếu máy chủ từ chối endpoint link,
    /// tự động fallback gửi văn bản thường kèm URL để tin nhắn luôn đi thành công.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_link_with_id(
        &self,
        thread_id: &str,
        url: &str,
        title: &str,
        desc: &str,
        thumb: &str,
        thumb_w: u32,
        thumb_h: u32,
        msg_text: &str,
        client_id: i64,
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        if self.is_pending_text_cancelled(client_id) {
            return Err("Tin nhắn đã bị huỷ".to_string());
        }
        let guard = self.session_guard_for_uid(parts.uid.clone());
        let my_uid = parts.uid.clone();
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let secret = parts.secret;
        let cookies = parts.cookies;
        let imei = ctx.imei.clone().unwrap_or_default();
        let is_group = self.is_group(thread_id);

        let clean_url = url.trim();
        let host = url::Url::parse(clean_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();
        let clean_title = if title.trim().is_empty() {
            if host.is_empty() { clean_url } else { &host }
        } else {
            title.trim()
        };
        let clean_desc = desc.trim();
        let clean_thumb = thumb.trim();
        let clean_msg = msg_text.trim();

        // Nếu ảnh thumbnail chưa nằm trên CDN Zalo (ví dụ `lookaside.fbsbx.com` của bài viết
        // ảnh Facebook, `scontent.*.fbcdn.net`, hoặc nguồn ngoài): đưa lên CDN Zalo qua
        // `photo_original/upload` (không gửi tin ảnh riêng) để máy đối phương luôn tải được ảnh.
        let _ = (thumb_w, thumb_h);
        let thumb_is_zalo_cdn = url::Url::parse(clean_thumb)
            .ok()
            .and_then(|u| u.host_str().map(crate::media::is_zalo_cdn_host))
            .unwrap_or(false);
        let mut final_thumb = clean_thumb.to_string();
        if !clean_thumb.is_empty() && !thumb_is_zalo_cdn {
            if let Ok(raw_img) = self.photo_raw(clean_thumb).await {
                if let Ok((cdn_url, _, _)) =
                    self.upload_link_thumb_bytes(thread_id, &raw_img).await
                {
                    final_thumb = cdn_url;
                }
            }
        }

        let media_obj = json!({
            "type": 0,
            "count": 1,
            "mediaTitle": clean_title,
            "artist": "",
            "streamUrl": "",
            "stream_icon": "",
        });
        let media_str = media_obj.to_string();

        let build_link_payload = |msg_val: &str| -> Value {
            if is_group {
                json!({
                    "grid": thread_id,
                    "imei": imei,
                    "msg": msg_val,
                    "href": clean_url,
                    "src": host,
                    "title": clean_title,
                    "desc": clean_desc,
                    "thumb": final_thumb,
                    "type": 2,
                    "media": media_str,
                    "ttl": 0,
                    "clientId": client_id,
                })
            } else {
                json!({
                    "toId": thread_id,
                    "mentionInfo": "",
                    "msg": msg_val,
                    "href": clean_url,
                    "src": host,
                    "title": clean_title,
                    "desc": clean_desc,
                    "thumb": final_thumb,
                    "type": 2,
                    "media": media_str,
                    "ttl": 0,
                    "clientId": client_id,
                })
            }
        };

        let (host_keys, fallback_host, path) = if is_group {
            (
                &["group"][..],
                "https://tt-group-wpa.chat.zalo.me",
                "/api/group/sendlink",
            )
        } else {
            (
                &["chat", "chat4"][..],
                "https://tt-chat2-wpa.chat.zalo.me",
                "/api/message/link",
            )
        };

        let target_host = zalo_core::api::resolve_host(&self.service_map_value(), host_keys)
            .unwrap_or_else(|| fallback_host.to_string());

        let first_payload = build_link_payload(clean_msg);
        let mut link_res = zalo_core::api::post_text(
            &ctx,
            &secret,
            &target_host,
            path,
            &first_payload,
            &cookies,
            || self.check_session_guard(&guard) && !self.is_pending_text_cancelled(client_id),
        )
        .await;

        let mut link_ok = match link_res {
            Ok(ref inner) => check_zalo_ec(inner, "Gửi liên kết").is_ok(),
            Err(_) => false,
        };

        // Nếu người dùng xoá hết text thô (msg == "") mà máy chủ yêu cầu `msg` khác rỗng,
        // thử lại một lần với khoảng trắng `" "` để chỉ gửi thẻ preview mà không chèn URL/tiêu đề
        // thành nội dung tin nhắn.
        if !link_ok && clean_msg.is_empty() {
            eprintln!(
                "[send_link] {} với msg rỗng bị từ chối ({:?}), thử lại với msg=' '",
                path, link_res
            );
            let retry_payload = build_link_payload(" ");
            link_res = zalo_core::api::post_text(
                &ctx,
                &secret,
                &target_host,
                path,
                &retry_payload,
                &cookies,
                || self.check_session_guard(&guard) && !self.is_pending_text_cancelled(client_id),
            )
            .await;
            link_ok = match link_res {
                Ok(ref inner) => check_zalo_ec(inner, "Gửi liên kết").is_ok(),
                Err(_) => false,
            };
        }

        if !link_ok {
            eprintln!("[send_link] {} thất bại ({:?}), fallback text", path, link_res);
        }

        if let (true, Ok(inner)) = (link_ok, link_res) {
            let sent_msg_id = inner
                .get("data")
                .and_then(|d| d.get("msgId"))
                .or_else(|| inner.get("msgId"))
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let cli_str = client_id.to_string();
            let params_json = json!({
                "src": host,
                "href": clean_url,
                "mediaTitle": clean_title,
                "artist": "",
                "streamUrl": "",
                "type": 0,
            })
            .to_string();
            let content_json = json!({
                "action": "recommened.link",
                "href": clean_url,
                "title": clean_msg,
                "description": clean_desc,
                "thumb": final_thumb,
                "params": params_json,
            })
            .to_string();
            let cached_text = clean_msg.to_string();
            let sidebar_preview = "[Liên kết]".to_string();
            if self.check_session_guard(&guard) {
                self.db.cache_message_with_uid(
                    thread_id,
                    true,
                    "",
                    &my_uid,
                    &cached_text,
                    client_id,
                    if sent_msg_id.is_empty() {
                        None
                    } else {
                        Some(&sent_msg_id)
                    },
                    Some(&cli_str),
                    "chat.recommended",
                    &content_json,
                );
                self.db.update_conversation_last(
                    thread_id,
                    if is_group { "group" } else { "user" },
                    &sidebar_preview,
                    "chat.recommended",
                    client_id,
                    &sent_msg_id,
                    &cli_str,
                );
            }
            self.clear_typing(thread_id);
            return Ok(json!({
                "ok": true,
                "msg": inner,
                "clientId": client_id,
                "msgId": sent_msg_id,
            }));
        }

        // Fallback an toàn: nếu endpoint `/link` bị máy chủ từ chối, gửi văn bản kèm URL.
        let fallback_text = if clean_msg.is_empty() {
            clean_url.to_string()
        } else if clean_msg.contains(clean_url) {
            clean_msg.to_string()
        } else {
            format!("{clean_msg}\n{clean_url}")
        };
        self.send_text_with_id(thread_id, &fallback_text, client_id, None, None, None)
            .await
            .map(|(v, _)| v)
    }

    /// Gửi tín hiệu "đang soạn tin" (typing indicator):
    /// - Nhóm: `POST {group}/api/group/typing` (11196) `{grid, imei}`
    /// - 1-1:  `POST {chat}/api/message/typing` (11144) `{toid, destType: 3, imei}`
    pub async fn typing_start(&self, thread_id: &str) -> Result<Value, String> {
        if self.typing_throttled(thread_id) {
            return Ok(json!({"ok": true, "throttled": true}));
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let smap = self.service_map_value();
        let (host, path, payload) = if self.is_group(thread_id) {
            let host = zalo_core::api::resolve_host(&smap, &["group"])
                .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
            (
                host,
                "/api/group/typing",
                json!({"grid": thread_id, "imei": imei}),
            )
        } else {
            let host = zalo_core::api::resolve_host(&smap, &["chat", "chat4"])
                .unwrap_or_else(|| "https://tt-chat4-wpa.chat.zalo.me".to_string());
            (
                host,
                "/api/message/typing",
                json!({"toid": thread_id, "destType": 3, "imei": imei}),
            )
        };
        zalo_core::api::pc_post(&ctx, &parts.secret, &host, path, &payload, Some(&parts.cookies))
            .await
            .map_err(|e| e.to_string())?;
        Ok(json!({"ok": true}))
    }

    /// Dừng trạng thái "đang soạn tin": xoá bộ đếm debounce cục bộ (máy chủ tự hết hạn
    /// trạng thái typing sau vài giây khi không nhận thêm tín hiệu mới).
    /// Trả về `{ok: true}` ngay lập tức.
    pub async fn typing_stop(&self, thread_id: &str) -> Result<Value, String> {
        let _ = self.session_parts()?;
        self.clear_typing(thread_id);
        Ok(json!({"ok": true}))
    }

    /// Báo đã nhận (`deliveredv2` 1-1 + group) theo đúng payload `msgInfos` của Zalo.
    pub async fn mark_delivered(
        &self,
        thread_id: &str,
        msg_ids: &[String],
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let is_group = self.is_group(thread_id);
        let Some(data) = self.build_seen_msg_items(thread_id, is_group, msg_ids) else {
            return Ok(json!({"ok": true, "skipped": true}));
        };
        let mut infos = json!({ "seen": 0, "data": data });
        if is_group {
            infos["grid"] = json!(thread_id);
        }
        let (host, path, payload) = if is_group {
            let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
                .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
            (
                host,
                "/api/group/deliveredv2",
                json!({ "msgInfos": infos.to_string(), "imei": imei }),
            )
        } else {
            let host =
                zalo_core::api::resolve_host(&self.service_map_value(), &["chat", "chat4"])
                    .unwrap_or_else(|| "https://tt-chat4-wpa.chat.zalo.me".to_string());
            (
                host,
                "/api/message/deliveredv2",
                json!({ "msgInfos": infos.to_string() }),
            )
        };
        zalo_core::api::pc_post(&ctx, &parts.secret, &host, path, &payload, Some(&parts.cookies))
            .await
            .map_err(|e| e.to_string())
    }

    /// Báo đã xem (`seenv2` cho hội thoại 1-1 và nhóm) với cấu trúc `msgInfos`,
    /// đồng thời gỡ đánh dấu chưa đọc thủ công (`removeUnreadMark`) nếu có và cập nhật mốc đọc local.
    pub async fn mark_seen(&self, thread_id: &str, msg_ids: &[String]) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let is_group = self.is_group(thread_id);
        let mut last_resp = json!({"ok": true});
        if let Some(data) = self.build_seen_msg_items(thread_id, is_group, msg_ids) {
            let infos = if is_group {
                json!({ "data": data, "grid": thread_id })
            } else {
                json!({ "data": data, "senderId": thread_id })
            };
            let (host, path, payload) = if is_group {
                let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group"])
                    .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
                (
                    host,
                    "/api/group/seenv2",
                    json!({ "msgInfos": infos.to_string(), "imei": imei }),
                )
            } else {
                let host =
                    zalo_core::api::resolve_host(&self.service_map_value(), &["chat", "chat4"])
                        .unwrap_or_else(|| "https://tt-chat4-wpa.chat.zalo.me".to_string());
                (
                    host,
                    "/api/message/seenv2",
                    json!({ "msgInfos": infos.to_string(), "imei": imei }),
                )
            };
            last_resp = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                path,
                &payload,
                Some(&parts.cookies),
            )
            .await
            .map_err(|e| e.to_string())?;
            // Cơ chế dự phòng xác nhận đã xem: nếu `seenv2` trả mã lỗi (`error_code != 0`)
            // hoặc nhóm thiếu `si` (uid người gửi số), gọi thêm endpoint v1 (`/api/group/seen`
            // hoặc `/api/message/seen`) chỉ cần `msg_ids` + `grid`/`senderId` để đồng bộ sang
            // các thiết bị khác trong tài khoản ngay lập tức.
            let v2_ec = last_resp
                .get("error_code")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let missing_group_si = is_group
                && data
                    .first()
                    .and_then(|x| x.get("si"))
                    .and_then(Value::as_str)
                    .map(|s| s.is_empty() || s == "0")
                    .unwrap_or(true);
            if v2_ec != 0 || missing_group_si {
                let numeric_ids: Vec<Value> = data
                    .iter()
                    .filter_map(|item| item.get("gmi").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        s.parse::<i64>()
                            .map(Value::from)
                            .unwrap_or_else(|_| Value::String(s.to_string()))
                    })
                    .collect();
                if !numeric_ids.is_empty() {
                    let (v1_path, v1_payload) = if is_group {
                        (
                            "/api/group/seen",
                            json!({
                                "msg_ids": numeric_ids,
                                "grid": thread_id.parse::<i64>().map(Value::from).unwrap_or_else(|_| json!(thread_id)),
                            }),
                        )
                    } else {
                        (
                            "/api/message/seen",
                            json!({
                                "msg_ids": numeric_ids,
                                "senderId": thread_id.parse::<i64>().map(Value::from).unwrap_or_else(|_| json!(thread_id)),
                            }),
                        )
                    };
                    if let Ok(v1_resp) = zalo_core::api::pc_post(
                        &ctx,
                        &parts.secret,
                        &host,
                        v1_path,
                        &v1_payload,
                        Some(&parts.cookies),
                    )
                    .await
                    {
                        if v2_ec != 0 {
                            last_resp = v1_resp;
                        }
                    }
                }
            }
        }
        // Gỡ nhãn "đánh dấu chưa đọc" thủ công trên server (best-effort) để
        // lần sync kế tiếp không khôi phục badge unread sau khi đã mở hội thoại.
        let _ = self.set_unread_mark(thread_id, false).await;
        self.db.mark_thread_read(thread_id);
        Ok(last_resp)
    }

    /// Xây mảng `msgInfos.data` chuẩn Zalo (`gmi`, `cmi`, `si`, `di`, `mt`, `st`, `at`, `cmd`, `ts`)
    /// từ DB local (hoặc danh sách `msg_ids` truyền vào).
    fn build_seen_msg_items(
        &self,
        thread_id: &str,
        is_group: bool,
        msg_ids: &[String],
    ) -> Option<Vec<Value>> {
        let info = self.db.latest_seen_info(thread_id);
        if !msg_ids.is_empty() {
            let (fallback_cmi, fallback_si, fallback_mt, fallback_ts) = info
                .as_ref()
                .map(|(_, cmi, si, mt, ts)| (cmi.clone(), si.clone(), mt.clone(), *ts))
                .unwrap_or_else(|| (String::new(), String::new(), "webchat".to_string(), 0));
            let si = if is_group {
                if !fallback_si.is_empty() && fallback_si.chars().all(|c| c.is_ascii_digit()) {
                    fallback_si
                } else {
                    "0".to_string()
                }
            } else {
                thread_id.to_string()
            };
            let di = if is_group { thread_id } else { "0" };
            let items: Vec<Value> = msg_ids
                .iter()
                .filter(|id| !id.trim().is_empty())
                .map(|gmi| {
                    json!({
                        "cmi": if fallback_cmi.is_empty() { gmi.as_str() } else { fallback_cmi.as_str() },
                        "gmi": gmi,
                        "si": si,
                        "di": di,
                        "mt": if fallback_mt.is_empty() { "webchat" } else { fallback_mt.as_str() },
                        "st": 0,
                        "at": 0,
                        "cmd": 0,
                        "ts": fallback_ts.max(0),
                    })
                })
                .collect();
            return (!items.is_empty()).then_some(items);
        }
        let (gmi, cmi, sender, mt, ts) = info?;
        if gmi.trim().is_empty() {
            return None;
        }
        let si = if is_group {
            if !sender.is_empty() && sender.chars().all(|c| c.is_ascii_digit()) {
                sender
            } else if let Some(uid) = self.db.find_uid_by_name(&sender) {
                uid
            } else {
                "0".to_string()
            }
        } else {
            thread_id.to_string()
        };
        let di = if is_group { thread_id } else { "0" };
        Some(vec![json!({
            "cmi": if cmi.is_empty() { gmi.as_str() } else { cmi.as_str() },
            "gmi": gmi,
            "si": si,
            "di": di,
            "mt": if mt.is_empty() { "webchat" } else { mt.as_str() },
            "st": 0,
            "at": 0,
            "cmd": 0,
            "ts": ts.max(0),
        })])
    }

    /// msgId mới nhất của thread trong DB local (mốc cho delivered/seen).
    pub fn latest_msg_id(&self, thread_id: &str) -> Option<String> {
        serde_json::from_str::<std::collections::HashMap<String, String>>(
            &self.db.local_msg_map(),
        )
        .ok()
        .and_then(|m| m.get(thread_id).cloned())
    }

    /// Đánh dấu thread đã đọc cục bộ: reset số chưa đọc registry + đẩy mốc
    /// đọc tới tin cuối đã biết. Không cần phiên (thuần DB) — UI gọi khi mở/
    /// focus thread hoặc khi `mark_seen` thành công để số đếm sống qua restart.
    pub fn mark_thread_read(&self, thread_id: &str) {
        self.db.mark_thread_read(thread_id);
    }

    /// Đọc nhanh danh sách watermark Đã xem / Đã nhận đã lưu trong SQLite (0ms, không gọi mạng).
    pub fn get_msg_status_cached(&self, thread_id: &str) -> Value {
        let rows = self.db.list_msg_status(thread_id);
        let entries: Vec<Value> = rows
            .into_iter()
            .map(|(uid, seen_id, deliv_id, updated_ts)| {
                let (name, avatar) = self.db.lookup_user_meta(&uid);
                json!({
                    "uid": uid,
                    "name": name,
                    "avatar": avatar,
                    "seenMsgId": seen_id,
                    "deliverMsgId": deliv_id,
                    "updatedTs": updated_ts,
                })
            })
            .collect();
        json!({ "entries": entries, "source": "cache" })
    }

    /// Truy vấn server trạng thái Đã nhận / Đã xem của từng người nhận trong hội thoại:
    /// - 1-1: `POST {chat}/api/message/getStatusMsg` (opcode 12016)
    /// - Nhóm: `POST {group}/api/group/getStatusMsg` (opcode 12017)
    /// Gộp đơn điệu vào bảng `conv_msg_status` và làm giàu tên + avatar thật.
    pub async fn get_msg_status(
        &self,
        thread_id: &str,
        member_ids: &[String],
    ) -> Result<Value, String> {
        let tid = thread_id.trim();
        if tid.is_empty() {
            return Err("thiếu threadId".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let me_uid = ctx.uid.clone().unwrap_or_default();
        let is_group = self.is_group(tid);
        let smap = self.service_map_value();

        let (host, path, inner_param) = if is_group {
            let mut ids: Vec<String> = member_ids
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && s != "0" && s != &me_uid)
                .collect();
            if ids.is_empty() {
                if let Ok(info) = self.group_info(tid).await {
                    if let Some(mems) = info.get("members").and_then(Value::as_array) {
                        for m in mems {
                            if let Some(u) = m
                                .get("uid")
                                .or_else(|| m.get("id"))
                                .and_then(Value::as_str)
                            {
                                if !u.is_empty() && u != "0" && u != me_uid && !ids.contains(&u.to_string()) {
                                    ids.push(u.to_string());
                                }
                            }
                        }
                    }
                }
            }
            let host = zalo_core::api::resolve_host(&smap, &["group"])
                .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
            (
                host,
                "/api/group/getStatusMsg",
                json!({ "data": [{ "tId": tid, "ids": ids }] }).to_string(),
            )
        } else {
            let host = zalo_core::api::resolve_host(&smap, &["chat"])
                .unwrap_or_else(|| "https://tt-chat2-wpa.chat.zalo.me".to_string());
            (
                host,
                "/api/message/getStatusMsg",
                json!({ "data": [{ "tId": tid }] }).to_string(),
            )
        };

        let mut resp = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            path,
            &json!({ "param": inner_param }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;

        let now = now_millis();
        let mut parsed_entries = parse_status_msg_entries(&resp, tid, &me_uid);
        // Với 1-1: nếu payload chỉ gửi `[{tId}]` trả rỗng, thử thêm dạng `[{tId, ids: [tid]}]`
        // (một số cụm server chat yêu cầu `ids` rõ ràng tương tự group).
        if !is_group && parsed_entries.is_empty() {
            if let Ok(resp2) = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                path,
                &json!({ "param": json!({ "data": [{ "tId": tid, "ids": [tid] }] }).to_string() }),
                Some(&parts.cookies),
            )
            .await
            {
                let entries2 = parse_status_msg_entries(&resp2, tid, &me_uid);
                if !entries2.is_empty() {
                    parsed_entries = entries2;
                    resp = resp2;
                }
            }
        }
        if std::env::var_os("ZANEIK_WS_DEBUG").is_some_and(|v| v == "1") {
            let preview: String = resp.to_string().chars().take(320).collect();
            eprintln!(
                "[chat] getStatusMsg({tid}, group={is_group}) entries={parsed_entries:?} raw={preview}"
            );
        }
        let mut unknown_uids: Vec<String> = Vec::new();
        for (uid, seen_id, deliv_id) in parsed_entries {
            self.db.upsert_msg_status(tid, &uid, seen_id, deliv_id, now);
            let (name, _) = self.db.lookup_user_meta(&uid);
            if name.trim().is_empty() && !unknown_uids.contains(&uid) {
                unknown_uids.push(uid);
            }
        }
        // Làm giàu tên + avatar cho các UID chưa có trong DB local (không thêm vào bảng conversations).
        let mut fetched_avatars: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        if !unknown_uids.is_empty() {
            let phones: Vec<String> = unknown_uids.iter().map(|u| format!("{u}_0")).collect();
            let prof_host = zalo_core::api::resolve_host(&smap, &["profile"])
                .unwrap_or_else(|| "https://tt-profile-wpa.chat.zalo.me".to_string());
            if let Ok(pr) = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &prof_host,
                "/api/social/friend/getprofiles/v2",
                &json!({
                    "phonebook_version": 0,
                    "friend_pversion_map": phones,
                    "avatar_size": 120,
                    "language": "vi",
                    "show_online_status": 0,
                    "imei": parts.imei,
                }),
                Some(&parts.cookies),
            )
            .await
            {
                let mut pairs: Vec<(String, String)> = Vec::new();
                for bucket in ["/data/changed_profiles", "/data/unchanged_profiles", "/changed_profiles", "/unchanged_profiles"] {
                    if let Some(obj) = pr.pointer(bucket).and_then(Value::as_object) {
                        for (k, v) in obj {
                            let uid = k.split('_').next().unwrap_or(k).to_string();
                            let name = v
                                .get("displayName")
                                .or_else(|| v.get("zaloName"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let av = v
                                .get("avatar")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if !uid.is_empty() && !name.is_empty() {
                                pairs.push((uid.clone(), name.clone()));
                            }
                            if !uid.is_empty() && !av.is_empty() {
                                fetched_avatars.insert(uid, av);
                            }
                        }
                    }
                }
                for (uid, name) in &pairs {
                    self.db.remember_user(uid, name);
                }
            }
        }

        let mut out = self.get_msg_status_cached(tid);
        if !fetched_avatars.is_empty() {
            if let Some(arr) = out.get_mut("entries").and_then(Value::as_array_mut) {
                for e in arr.iter_mut() {
                    let av_empty = e.get("avatar").and_then(Value::as_str).unwrap_or("").is_empty();
                    if av_empty {
                        if let Some(uid) = e.get("uid").and_then(Value::as_str) {
                            if let Some(av) = fetched_avatars.get(uid) {
                                e["avatar"] = json!(av);
                            }
                        }
                    }
                }
            }
        }
        out["source"] = json!("server");
        Ok(out)
    }

    /// Đọc trạng thái cài đặt tài khoản Zalo `display_seen_status` từ máy chủ
    /// (`GET https://wpa.chat.zalo.me/api/setting/me`).
    pub async fn get_account_display_seen(&self) -> Result<bool, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            "https://wpa.chat.zalo.me",
            "/api/setting/me",
            &json!({}),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        parse_display_seen_status(&resp)
            .ok_or_else(|| "Không đọc được display_seen_status từ máy chủ Zalo".to_string())
    }

    /// Bật/tắt cài đặt tài khoản Zalo `display_seen_status` trên máy chủ
    /// (`GET https://wpa.chat.zalo.me/api/setting/update`, `1` = hiện, `0` = ẩn).
    pub async fn set_account_display_seen(&self, show: bool) -> Result<(), String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let val = if show { 1 } else { 0 };
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            "https://wpa.chat.zalo.me",
            "/api/setting/update",
            &json!({ "display_seen_status": val }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        let err_code = resp.get("error_code").and_then(Value::as_i64).unwrap_or(0);
        if err_code != 0 {
            let msg = resp
                .get("error_message")
                .and_then(Value::as_str)
                .unwrap_or("Không cập nhật được cài đặt tài khoản Zalo");
            return Err(format!("Zalo error {err_code}: {msg}"));
        }
        Ok(())
    }

    /// Đồng bộ mốc tin cuối chính mình đã đọc từ các thiết bị khác
    /// (`GET {chat}/api/preloadconvers/get-last-seen`, opcode 12009).
    pub async fn get_last_seen_bulk(
        &self,
        oneone: &[String],
        group: &[String],
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["chat"])
            .unwrap_or_else(|| "https://tt-chat2-wpa.chat.zalo.me".to_string());
        let param = json!({ "group": group, "oneone": oneone }).to_string();
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/preloadconvers/get-last-seen",
            &json!({ "param": param }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(v.get("data").cloned().unwrap_or(v))
    }

    // ── Nhóm thao tác tương tác trên tin nhắn & hội thoại ────────────────────
    // Bao gồm: thả cảm xúc `/api/message|group/reaction`, thu hồi `/api/message/undo` +
    // đoán): reaction `/api/message|group/reaction`, undo `/api/message/undo` +
    // `/api/group/undomsg`, delete `/api/message/delete` + `/api/group/deletemsg`,
    // forward `/api/message|group/mforward`, reminder `board/oneone|topic/*`.
    // Các thao tác ghim tin, đánh dấu sao cục bộ và lưu Cloud được cài đặt ở nhóm hàm bên dưới.
    // Mọi phản hồi đều kiểm tra `error_code` chặt chẽ.

    /// Thả cảm xúc (A5 thật). `msg_id` = globalMsgId số, `cli_msg_id` = client id
    /// lúc gửi (tin mình vừa gửi: clientId đã dùng). `emoji` map sang
    /// (rIcon, rType) kiểu Zalo (source=6).
    pub async fn send_reaction(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        emoji: &str,
    ) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if msg_id.is_empty() {
            return Err("thiếu tham số msgId".to_string());
        }
        if cli_msg_id.is_empty() {
            return Err("thiếu tham số cliMsgId (client id lúc gửi tin)".to_string());
        }
        let (r_icon, r_type) = reaction_code(emoji);
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let inner_msg = json!({
            "rMsg": [{ "gMsgID": num_or_str(msg_id), "cMsgID": num_or_str(cli_msg_id), "msgType": 1 }],
            "rIcon": r_icon, "rType": r_type, "source": 6,
        });
        let react_list = vec![json!({
            "message": inner_msg.to_string(),
            "clientId": now_millis(),
        })];
        let (host, path, payload) = if self.is_group(thread_id) {
            let host =
                zalo_core::api::resolve_host(&self.service_map_value(), &["reaction"])
                    .unwrap_or_else(|| "https://reaction.chat.zalo.me".to_string());
            (
                host,
                "/api/group/reaction",
                json!({"react_list": react_list, "grid": thread_id, "imei": imei}),
            )
        } else {
            let host =
                zalo_core::api::resolve_host(&self.service_map_value(), &["reaction"])
                    .unwrap_or_else(|| "https://reaction.chat.zalo.me".to_string());
            (
                host,
                "/api/message/reaction",
                json!({"react_list": react_list, "toid": thread_id}),
            )
        };
        zalo_core::api::pc_post(&ctx, &parts.secret, &host, &path, &payload, Some(&parts.cookies))
            .await
            .map_err(|e| e.to_string())
    }

    /// Thu hồi tin đã gửi (1-1: `/api/message/undo`; nhóm: `/api/group/undomsg`).
    /// Kênh OA trả mã `211` theo đặc tả máy chủ.
    pub async fn recall_message(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
    ) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if msg_id.is_empty() {
            return Err("thiếu tham số msgId".to_string());
        }
        if cli_msg_id.is_empty() {
            return Err("thiếu tham số cliMsgId".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let mut payload = json!({
            "msgId": msg_id, "clientId": now_millis(), "cliMsgIdUndo": cli_msg_id,
        });
        let smap = self.service_map_value();
        let (host, path) = if self.is_group(thread_id) {
            payload["grid"] = json!(thread_id);
            payload["visibility"] = json!(0);
            payload["imei"] = json!(imei);
            let host = zalo_core::api::resolve_host(&smap, &["group"])
                .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
            (host, "/api/group/undomsg")
        } else {
            payload["toid"] = json!(thread_id);
            let host = zalo_core::api::resolve_host(&smap, &["chat", "chat4"])
                .unwrap_or_else(|| "https://tt-chat4-wpa.chat.zalo.me".to_string());
            (host, "/api/message/undo")
        };
        zalo_core::api::pc_post(&ctx, &parts.secret, &host, path, &payload, Some(&parts.cookies))
            .await
            .map_err(|e| e.to_string())
    }

    /// Xoá tin nhắn phía tôi (1-1 luôn dùng `onlyMe=1`; nhóm theo `for_me`).
    /// `uid_from` rỗng thì lấy uid của phiên hiện tại.
    pub async fn delete_message(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        uid_from: &str,
        for_me: bool,
    ) -> Result<Value, String> {
        let eff_tid = normalize_group_id(thread_id);
        if eff_tid.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if msg_id.is_empty() {
            return Err("thiếu tham số msgId".to_string());
        }
        if cli_msg_id.is_empty() {
            return Err("thiếu tham số cliMsgId".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let owner = if uid_from.is_empty() {
            ctx.uid.clone().unwrap_or_default()
        } else {
            uid_from.to_string()
        };
        let is_grp = self.is_group(thread_id) || self.is_group(&eff_tid);
        let only_me = if is_grp { for_me } else { true };
        let mut payload = json!({
            "cliMsgId": now_millis(),
            "msgs": [{ "cliMsgId": num_or_str(cli_msg_id), "globalMsgId": num_or_str(msg_id),
                        "ownerId": owner, "destId": eff_tid }],
            "onlyMe": if only_me { 1 } else { 0 },
        });
        let smap = self.service_map_value();
        let (host, path) = if is_grp {
            payload["grid"] = json!(eff_tid);
            let host = zalo_core::api::resolve_host(&smap, &["group"])
                .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
            (host, "/api/group/deletemsg")
        } else {
            payload["toid"] = json!(eff_tid);
            payload["imei"] = json!(imei);
            let host = zalo_core::api::resolve_host(&smap, &["chat", "chat4"])
                .unwrap_or_else(|| "https://tt-chat4-wpa.chat.zalo.me".to_string());
            (host, "/api/message/delete")
        };
        // Đánh dấu `trashed = 1` TRƯỚC khi gửi request để nếu echo `chat.delete` từ WS về
        // trước/song song phản hồi HTTP, bản ghi trong Thùng rác vẫn được bảo toàn không bị xoá cứng.
        let pre_trashed = self
            .db
            .set_message_trashed(&eff_tid, msg_id, cli_msg_id, 0, true)
            .unwrap_or(0);
        let res = match zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
        .and_then(|v| {
            check_zalo_ec(&v, "Xoá tin nhắn")?;
            Ok(v)
        }) {
            Ok(v) => v,
            Err(e) => {
                if pre_trashed > 0 {
                    let _ = self
                        .db
                        .set_message_trashed(&eff_tid, msg_id, cli_msg_id, 0, false);
                }
                return Err(e);
            }
        };
        Ok(res)
    }

    /// Tìm kiếm tin nhắn cục bộ trong SQLite (1 hội thoại hoặc toàn bộ DB).
    pub fn search_messages(
        &self,
        thread_id: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Value>, String> {
        self.db.search_messages(thread_id, query, limit)
    }

    pub fn filter_messages_global(
        &self,
        mode: &str,
        own_uid: &str,
        own_name: &str,
        limit: usize,
    ) -> Result<Vec<Value>, String> {
        self.db
            .filter_messages_global(mode, own_uid, own_name, limit)
    }

    /// Gửi danh thiếp (`msgType = 6`, `msgInfo = {contactUid, qrCodeUrl}`) của một người bạn vào hội thoại.
    /// Lấy `qrCodeUrl` qua `POST /api/friend/mget-qr`, rồi gửi bằng `/api/message/forward`
    /// (1-1) hoặc `/api/group/forward` (nhóm). Chỉ đính kèm `phone` khi người dùng chủ động bật tuỳ
    /// chọn gửi kèm SĐT (và SĐT đó là thông tin Zalo đã hiển thị cho người gửi).
    pub async fn send_contact_card(
        &self,
        thread_id: &str,
        contact_uid: &str,
        phone: Option<&str>,
    ) -> Result<Value, String> {
        let thread_id = thread_id.trim();
        let contact_uid = contact_uid.trim();
        if thread_id.is_empty() || contact_uid.is_empty() {
            return Err("thiếu hội thoại nhận hoặc người cần gửi danh thiếp".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();

        let friend_host = zalo_core::api::resolve_host(&self.service_map_value(), &["friend"])
            .unwrap_or_else(|| "https://tt-friend-wpa.chat.zalo.me".to_string());
        let qr_resp = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &friend_host,
            "/api/friend/mget-qr",
            &json!({ "fids": [contact_uid] }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&qr_resp, "Lấy mã QR danh thiếp")?;
        let qr_url = extract_card_qr_url(&qr_resp, contact_uid)
            .ok_or_else(|| "Không lấy được mã QR của người này".to_string())?;

        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["file"])
            .unwrap_or_else(|| "https://tt-files-wpa.chat.zalo.me".to_string());
        let msg_info = build_contact_card_msg_info(contact_uid, &qr_url, phone);
        let client_id = now_millis();
        let (path, payload) = if self.is_group(thread_id) {
            (
                "/api/group/forward",
                json!({
                    "grid": thread_id,
                    "clientId": client_id,
                    "ttl": 0,
                    "visibility": 0,
                    "msgType": 6,
                    "msgInfo": msg_info,
                }),
            )
        } else {
            (
                "/api/message/forward",
                json!({
                    "toId": thread_id,
                    "imei": imei,
                    "clientId": client_id,
                    "ttl": 0,
                    "msgType": 6,
                    "msgInfo": msg_info,
                }),
            )
        };
        let resp = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            path,
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Gửi danh thiếp")?;
        Ok(resp)
    }

    /// Chuyển tiếp tin nhắn & Lưu vào Cloud của tôi:
    /// - Text / Sticker / Link đa đích: `POST /api/message/mforward` (12440) / `/api/group/mforward` (12442)
    /// - Ảnh / Video / Tệp / GIF / Voice (hoặc chuyển tiếp đơn): `POST /api/message/forward` (11199) /
    ///   `/api/group/forward` (11818) với `MSGTYPE_FORWARD_*` đúng chuẩn (`1=FILE, 2=PHOTO, 3=VOICE, 4=GIF, 5=VIDEO, 8=TEXT, 9=STICKER, 10=LINK`).
    /// Luôn kiểm tra `error_code != 0` thay vì trả thành công giả!
    pub async fn forward_message(
        &self,
        thread_id: &str,
        message: &Value,
        targets: &[String],
        msg_type: &str,
        reference: Option<&Value>,
    ) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if targets.is_empty() {
            return Err("thiếu tham số targets (chọn hội thoại nhận)".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["file"])
            .unwrap_or_else(|| "https://tt-files-wpa.chat.zalo.me".to_string());

        let (fw_kind, single_type, msg_info_obj) = build_forward_payload(msg_type, message);
        let mut msg_info = msg_info_obj;
        if let Some(r) = reference {
            msg_info["reference"] = json!({ "type": 3, "data": r.to_string() });
        }

        let mut group_targets = Vec::new();
        let mut user_targets = Vec::new();
        for t in targets {
            let clean = t.trim();
            if clean.is_empty() {
                continue;
            }
            if self.is_group(clean) {
                group_targets.push(clean.to_string());
            } else {
                user_targets.push(clean.to_string());
            }
        }

        let use_single_forward = matches!(single_type, 1 | 2 | 3 | 4 | 5 | 6);
        let mut last_resp = json!({"ok": true});

        if use_single_forward {
            for t in &user_targets {
                let cid = now_millis();
                let payload = json!({
                    "toId": t,
                    "imei": imei,
                    "clientId": cid,
                    "ttl": 0,
                    "msgType": single_type,
                    "msgInfo": msg_info.to_string(),
                });
                let resp = zalo_core::api::pc_post(
                    &ctx,
                    &parts.secret,
                    &host,
                    "/api/message/forward",
                    &payload,
                    Some(&parts.cookies),
                )
                .await
                .map_err(|e| e.to_string())?;
                check_zalo_ec(&resp, "Chuyển tiếp tin")?;
                last_resp = resp;
            }
            for g in &group_targets {
                let cid = now_millis();
                let payload = json!({
                    "grid": g,
                    "clientId": cid,
                    "ttl": 0,
                    "visibility": 0,
                    "msgType": single_type,
                    "msgInfo": msg_info.to_string(),
                });
                let resp = zalo_core::api::pc_post(
                    &ctx,
                    &parts.secret,
                    &host,
                    "/api/group/forward",
                    &payload,
                    Some(&parts.cookies),
                )
                .await
                .map_err(|e| e.to_string())?;
                check_zalo_ec(&resp, "Chuyển tiếp tin nhóm")?;
                last_resp = resp;
            }
            return Ok(last_resp);
        }

        let client_id = now_millis().to_string();
        let decor_log = match reference {
            Some(r) => {
                let ts = r.get("ts");
                let id = r.get("id").or_else(|| r.get("msgId"));
                json!({ "fw": {
                    "pmsg": { "st": 1, "ts": ts, "id": id },
                    "rmsg": { "st": 1, "ts": ts, "id": id },
                    "fwLvl": r.get("fwLvl"),
                }})
            }
            None => Value::Null,
        };
        if !user_targets.is_empty() {
            let payload = json!({
                "toIds": user_targets.iter().map(|t| json!({"clientId": client_id, "toUid": t, "ttl": 0})).collect::<Vec<_>>(),
                "imei": imei,
                "ttl": 0,
                "msgType": fw_kind,
                "totalIds": user_targets.len(),
                "msgInfo": msg_info.to_string(),
                "decorLog": decor_log.to_string(),
            });
            last_resp = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/message/mforward",
                &payload,
                Some(&parts.cookies),
            )
            .await
            .map_err(|e| e.to_string())?;
            check_zalo_ec(&last_resp, "Chuyển tiếp tin")?;
        }
        if !group_targets.is_empty() {
            let payload = json!({
                "grids": group_targets.iter().map(|t| json!({"clientId": client_id, "grid": t, "ttl": 0})).collect::<Vec<_>>(),
                "ttl": 0,
                "msgType": fw_kind,
                "totalIds": group_targets.len(),
                "msgInfo": msg_info.to_string(),
                "decorLog": decor_log.to_string(),
            });
            last_resp = zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/group/mforward",
                &payload,
                Some(&parts.cookies),
            )
            .await
            .map_err(|e| e.to_string())?;
            check_zalo_ec(&last_resp, "Chuyển tiếp tin nhóm")?;
        }
        Ok(last_resp)
    }

    /// Chuyển tiếp 1 tin nhắn gốc từ SQLite theo `msg_id`/`cli_msg_id` tới danh sách hội thoại đích.
    pub async fn forward_message_by_id(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        targets: &[String],
    ) -> Result<Value, String> {
        let clean_targets: Vec<String> = targets
            .iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        if clean_targets.is_empty() {
            return Err("chưa chọn hội thoại đích để chuyển tiếp".to_string());
        }
        let Some((msg_type, text, content)) =
            self.db.find_message_raw_by_id(thread_id, msg_id, cli_msg_id)
        else {
            return Err("không tìm thấy tin nhắn gốc trong DB".to_string());
        };
        let payload = if content.trim_start().starts_with('{') {
            serde_json::from_str::<Value>(&content).unwrap_or_else(|_| json!({ "text": text }))
        } else {
            json!({ "text": text })
        };
        let eff_type = if msg_type.trim().is_empty() {
            "webchat"
        } else {
            msg_type.as_str()
        };
        self.forward_message(thread_id, &payload, &clean_targets, eff_type, None)
            .await
    }

    /// Chuyển tiếp trực tiếp 1 tin nhắn gốc từ SQLite sang Cloud (`My Documents`) theo `msg_id`/`cli_msg_id`
    /// bằng đúng API `/api/message/forward` (giữ nguyên preview ảnh/video/file như chuột phải ở chat).
    pub async fn forward_message_by_id_to_cloud(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        cloud_id: &str,
    ) -> Result<Value, String> {
        let target = cloud_id.trim();
        if target.is_empty() {
            return Err("chưa xác định được ID Cloud / My Documents".to_string());
        }
        self.forward_message_by_id(thread_id, msg_id, cli_msg_id, &[target.to_string()])
            .await
    }

    /// Lưu trực tiếp 1 URL ảnh / video / tệp vào Cloud (`My Documents`) bằng cách tải về tệp tạm
    /// rồi gửi lên `cloud_id` qua `send_file` — chuẩn hoá ảnh `.jxl`/không đuôi sang `.jpg`/`.png`
    /// để gửi bằng `photo_original/send` (có preview đầy đủ thay vì rơi thành tệp đính kèm).
    pub async fn save_media_url_to_cloud(
        &self,
        cloud_id: &str,
        url: &str,
        filename: &str,
    ) -> Result<Value, String> {
        let target = cloud_id.trim();
        if target.is_empty() {
            return Err("chưa xác định được ID Cloud / My Documents".to_string());
        }
        let clean_name: String = filename
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            .collect();
        let fname = if clean_name.is_empty() {
            format!("zaneik-cloud-{}.jpg", now_millis())
        } else {
            // Giữ tên gốc — "My Documents" hiển thị đúng tên file người dùng gửi.
            clean_name
        };
        let tmp_dir = crate::media::create_private_temp_dir("zaneik-cloud-upload")?;
        let saved = match self.save_original_to_dir(url, &fname, &tmp_dir).await {
            Ok(p) => p,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                return Err(e);
            }
        };
        let upload_path = crate::media::normalize_image_for_upload(&saved, &tmp_dir);
        let res = self.send_file(target, &upload_path.to_string_lossy()).await;
        if upload_path != saved {
            let _ = std::fs::remove_file(&upload_path);
        }
        let _ = std::fs::remove_file(&saved);
        let _ = std::fs::remove_dir_all(&tmp_dir);
        res
    }

    /// Ghim tin nhắn (A5 thật). Web/PC dùng họ board:
    /// - nhóm: `POST {groupboard}/api/board/topic/createv2`;
    /// - 1-1 (đã verify live trên web): `GET {friendboard}/api/friendboard/create`
    ///   (gỡ ghim: `multi_unpin`) với cấu trúc tham số bảng tin tương ứng.
    /// `topic_type`/`msg_type`/`src` truyền vào để probe không cần rebuild.
    #[allow(clippy::too_many_arguments)]
    pub async fn pin_message(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        sender_uid: &str,
        sender_name: &str,
        title: &str,
        msg_type: &str,
        emoji: &str,
        topic_type: i64,
        src: i64,
    ) -> Result<Value, String> {
        if thread_id.is_empty() {
            return Err("thiếu tham số threadId".to_string());
        }
        if msg_id.is_empty() {
            return Err("thiếu tham số msgId".to_string());
        }
        if cli_msg_id.is_empty() {
            return Err("thiếu tham số cliMsgId".to_string());
        }
        if title.is_empty() {
            return Err("thiếu tham số title (nội dung tin)".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let imei = ctx.imei.clone().unwrap_or_default();
        let own_uid = ctx.uid.clone().unwrap_or_default();
        // Web lưu senderUid thật (uid mình nếu fromUid "0"), không dùng "0".
        let sender = if sender_uid.is_empty() || sender_uid == "0" {
            own_uid
        } else {
            sender_uid.to_string()
        };
        let emo = if emoji.is_empty() { "📌" } else { emoji };
        // `topic.params` là CHUỖI JSON, `msg_type` số (text = 1) — cả 1-1 và nhóm.
        let params = serde_json::to_string(&json!({
            "client_msg_id": cli_msg_id,
            "global_msg_id": num_or_str(msg_id),
            "senderUid": sender,
            "senderName": sender_name,
            "title": title,
            "msg_type": msg_type_num(msg_type),
        }))
        .unwrap_or_default();
        if self.is_group(thread_id) {
            // Nhóm: `createGroupTopicv2` — POST form, cùng shape web
            // (`needPin` bị xoá ở v2, giữ `pinAct`).
            let payload = json!({
                "grid": thread_id,
                "type": topic_type,
                "color": FRIENDBOARD_TOPIC_COLOR,
                "emoji": emo,
                "startTime": -1,
                "duration": -1,
                "params": params,
                "repeat": 0,
                "src": src,
                "imei": imei,
                "pinAct": 1,
            });
            let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_board"])
                .unwrap_or_else(|| "https://groupboard-wpa.chat.zalo.me".to_string());
            return zalo_core::api::pc_post(
                &ctx,
                &parts.secret,
                &host,
                "/api/board/topic/createv2",
                &payload,
                Some(&parts.cookies),
            )
            .await
            .map_err(|e| e.to_string());
        }
        // 1-1: `friendboard/create` GET — verify live 31/10/2026 (topic 1089356897).
        let host = "https://friendboard-wpa.chat.zalo.me";
        let payload = json!({
            "conversationId": thread_id,
            "topic": {
                "color": FRIENDBOARD_TOPIC_COLOR,
                "duration": -1,
                "emoji": emo,
                "params": params,
                "repeat": 0,
                "startTime": -1,
                "type": topic_type,
                "src": src,
                "pinAct": 1,
            },
            "version": self.friendboard_version(thread_id).await.unwrap_or(0),
            "lang": "vi",
        });
        zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            host,
            "/api/friendboard/create",
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Gỡ ghim tin nhắn:
    /// - Nhóm: `GET {groupboard}/api/board/unpinv2`
    /// - 1-1:  `GET {friendboard}/api/friendboard/multi_unpin`
    pub async fn unpin_message(
        &self,
        thread_id: &str,
        topic_id: &str,
        topic_type: i64,
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let ttype = if topic_type > 0 { topic_type } else { 2 };
        if self.is_group(thread_id) {
            let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_board"])
                .unwrap_or_else(|| "https://groupboard-wpa.chat.zalo.me".to_string());
            return zalo_core::api::pc_get_with_cookies(
                &ctx,
                &parts.secret,
                &host,
                "/api/board/unpinv2",
                &json!({
                    "grid": thread_id,
                    "topic": { "topicId": topic_id, "topicType": ttype },
                    "boardVersion": 0,
                    "imei": parts.imei,
                }),
                Some(&parts.cookies),
            )
            .await
            .map_err(|e| e.to_string());
        }
        let version = self.friendboard_version(thread_id).await.unwrap_or(0);
        zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            "https://friendboard-wpa.chat.zalo.me",
            "/api/friendboard/multi_unpin",
            &json!({
                "conversationId": thread_id,
                "topics": [{ "topicId": topic_id, "topicType": ttype }],
                "version": version,
                "lang": "vi",
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Danh sách công việc (Giao việc / To-Do cá nhân): `GET /api/board/personal/list` (12416).
    /// Tự động bỏ qua `board-wpa` sau khi nhận `-69` (tài khoản đã chuyển sang `task.chat.zalo.me`)
    /// và chỉ trả về các công việc cục bộ / To-Do thật (không trộn Nhắc hẹn hội thoại vào Giao việc).
    pub async fn todo_list(&self) -> Result<Value, String> {
        let local = self.db.todo_list_local();
        if self.board_migrated.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(json!({ "items": local, "migrated_to_web": true }));
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(
            &self.service_map_value(),
            &["boards", "board", "group_board"],
        )
        .unwrap_or_else(|| "https://board-wpa.chat.zalo.me".to_string());
        let v = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/board/personal/list",
            &json!({
                "scrollId": "",
                "offset": 0,
                "limit": 50,
                "queries": "{\"role\":\"all\"}",
                "type": 1,
            }),
            Some(&parts.cookies),
        )
        .await;
        match v {
            Ok(resp) if resp.get("error_code").and_then(Value::as_i64).unwrap_or(0) == 0 => {
                let mut items = resp
                    .pointer("/data/items")
                    .or_else(|| resp.get("items"))
                    .or_else(|| resp.get("data"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                items.extend(local);
                Ok(json!({ "items": items }))
            }
            _ => {
                self.board_migrated
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(json!({ "items": local, "migrated_to_web": true }))
            }
        }
    }

    /// Tạo công việc mới (`POST /api/board/personal/todo/create`, 12413),
    /// tự động lưu SQLite cục bộ khi `board-wpa` trả `-69`.
    pub async fn todo_create(
        &self,
        content: &str,
        assignees: &[String],
        due_ms: i64,
        thread_id: Option<&str>,
    ) -> Result<Value, String> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Err("vui lòng nhập nội dung công việc".to_string());
        }
        let tid_str = thread_id.unwrap_or("").trim();
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(
            &self.service_map_value(),
            &["boards", "board", "group_board"],
        )
        .unwrap_or_else(|| "https://board-wpa.chat.zalo.me".to_string());
        let own_uid = ctx.uid.clone().unwrap_or_default();
        let effective_assignees: Vec<String> = if assignees.is_empty() && !own_uid.is_empty() {
            vec![own_uid]
        } else {
            assignees.to_vec()
        };
        let extra = if !tid_str.is_empty() {
            json!({
                "toUid": tid_str,
                "isGroup": self.is_group(tid_str),
            })
            .to_string()
        } else {
            "{}".to_string()
        };
        let payload = json!({
            "content": trimmed,
            "description": "",
            "assignees": serde_json::to_string(&effective_assignees).unwrap_or_else(|_| "[]".into()),
            "watchers": "",
            "dueDate": if due_ms > 0 { due_ms } else { -1 },
            "dateDefaultType": 0,
            "status": 0,
            "src": -1,
            "extra": extra,
            "schedule": Value::Null,
            "imei": parts.imei,
        });
        match zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/board/personal/todo/create",
            &payload,
            Some(&parts.cookies),
        )
        .await
        {
            Ok(resp) if resp.get("error_code").and_then(Value::as_i64).unwrap_or(0) == 0 => Ok(resp),
            _ => self.db.todo_insert_local(trimmed, due_ms, tid_str),
        }
    }

    /// Đổi trạng thái công việc (`GET /api/board/personal/todo/status`: 0 = đang làm, 2 = hoàn thành).
    pub async fn todo_update_status(&self, id: &str, done: bool) -> Result<Value, String> {
        if id.starts_with("local-") {
            self.db.todo_toggle_local(id, done)?;
            return Ok(json!({ "ok": true, "local": true }));
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(
            &self.service_map_value(),
            &["boards", "board", "group_board"],
        )
        .unwrap_or_else(|| "https://board-wpa.chat.zalo.me".to_string());
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/board/personal/todo/status",
            &json!({
                "id": id,
                "status": if done { 2 } else { 0 },
                "imei": parts.imei,
            }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Cập nhật công việc")?;
        Ok(resp)
    }

    /// Xoá công việc cá nhân (`GET /api/board/personal/delete` với `{id}`, không đính kèm `imei`).
    pub async fn todo_delete(&self, id: &str) -> Result<Value, String> {
        if id.starts_with("local-") {
            self.db.todo_delete_local(id)?;
            return Ok(json!({ "ok": true, "local": true }));
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(
            &self.service_map_value(),
            &["boards", "board", "group_board"],
        )
        .unwrap_or_else(|| "https://board-wpa.chat.zalo.me".to_string());
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/board/personal/delete",
            &json!({ "id": id }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Xoá công việc")?;
        Ok(resp)
    }

    // -----------------------------------------------------------------------
    // Bình chọn nhóm (Group Poll — opcode 12080..12089)
    // -----------------------------------------------------------------------

    /// Tạo bình chọn mới trong nhóm (`POST {group_poll}/api/poll/create`, 12080).
    #[allow(clippy::too_many_arguments)]
    pub async fn poll_create(
        &self,
        group_id: &str,
        question: &str,
        options: &[String],
        allow_multi: bool,
        allow_add: bool,
        hide_preview: bool,
        is_anonymous: bool,
        expired_time: i64,
    ) -> Result<Value, String> {
        let gid = normalize_group_id(group_id);
        let q = question.trim();
        let opts: Vec<String> = options
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if gid.is_empty() || q.is_empty() || opts.len() < 2 {
            return Err("Bình chọn cần câu hỏi và ít nhất 2 phương án".to_string());
        }
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_poll", "group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let payload = json!({
            "group_id": gid,
            "question": q,
            "options": opts,
            "allow_multi_choices": allow_multi,
            "allow_add_new_option": allow_add,
            "hide_vote_preview": hide_preview,
            "is_anonymous": is_anonymous,
            "poll_type": 0,
            "expired_time": expired_time.max(0),
            "pinAct": 0,
            "src": 1,
            "imei": parts.imei,
        });
        let resp = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/poll/create",
            &payload,
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Tạo bình chọn")?;
        Ok(resp.get("data").cloned().unwrap_or(resp))
    }

    /// Lấy chi tiết bình chọn (`GET {group_poll}/api/poll/detail`, 12081).
    pub async fn poll_detail(&self, poll_id: i64) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_poll", "group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/poll/detail",
            &json!({ "poll_id": poll_id, "imei": parts.imei }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Chi tiết bình chọn")?;
        Ok(resp.get("data").cloned().unwrap_or(resp))
    }

    /// Bình chọn phương án (`GET {group_poll}/api/poll/vote`, 12084).
    pub async fn poll_vote(&self, poll_id: i64, option_ids: &[i64]) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_poll", "group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/poll/vote",
            &json!({ "poll_id": poll_id, "option_ids": option_ids, "imei": parts.imei }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Bình chọn")?;
        Ok(resp.get("data").cloned().unwrap_or(resp))
    }

    /// Thêm phương án mới vào bình chọn (`GET {group_poll}/api/poll/option/add`, 12083).
    pub async fn poll_add_option(
        &self,
        poll_id: i64,
        new_options: &[String],
        voted_option_ids: &[i64],
    ) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_poll", "group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let resp = zalo_core::api::pc_get_with_cookies(
            &ctx,
            &parts.secret,
            &host,
            "/api/poll/option/add",
            &{
                // Zalo yêu cầu `new_options` là CHUỖI JSON của array object
                // `{ content, voted }` (không phải array string).
                let opts: Vec<Value> = new_options
                    .iter()
                    .map(|content| json!({ "content": content, "voted": false }))
                    .collect();
                json!({
                    "poll_id": poll_id,
                    "new_options": Value::Array(opts).to_string(),
                    "voted_option_ids": voted_option_ids,
                })
            },
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Thêm phương án bình chọn")?;
        Ok(resp.get("data").cloned().unwrap_or(resp))
    }

    /// Khoá bình chọn (`POST {group_poll}/api/poll/end`, 12089).
    pub async fn poll_lock(&self, poll_id: i64) -> Result<Value, String> {
        let parts = self.session_parts()?;
        let mut ctx: Context = parts.ctx;
        ctx.api_type = PC_API_TYPE;
        ctx.api_version = PC_API_VERSION;
        let host = zalo_core::api::resolve_host(&self.service_map_value(), &["group_poll", "group"])
            .unwrap_or_else(|| "https://tt-group-wpa.chat.zalo.me".to_string());
        let resp = zalo_core::api::pc_post(
            &ctx,
            &parts.secret,
            &host,
            "/api/poll/end",
            &json!({ "poll_id": poll_id, "imei": parts.imei }),
            Some(&parts.cookies),
        )
        .await
        .map_err(|e| e.to_string())?;
        check_zalo_ec(&resp, "Khoá bình chọn")?;
        Ok(resp.get("data").cloned().unwrap_or(resp))
    }

    pub fn set_message_hidden(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        ts: i64,
        hidden: bool,
    ) -> Result<usize, String> {
        self.db
            .set_message_hidden(thread_id, msg_id, cli_msg_id, ts, hidden)
    }

    pub fn set_message_trashed(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        ts: i64,
        trashed: bool,
    ) -> Result<usize, String> {
        self.db
            .set_message_trashed(thread_id, msg_id, cli_msg_id, ts, trashed)
    }

    pub fn permanently_delete_trashed_message(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        ts: i64,
    ) -> Result<usize, String> {
        self.db
            .permanently_delete_trashed_message(thread_id, msg_id, cli_msg_id, ts)
    }

    pub fn clear_all_trashed_messages(&self) -> Result<usize, String> {
        self.db.clear_all_trashed_messages()
    }

    pub fn hidden_or_trashed_messages(&self, limit: usize) -> Vec<Value> {
        self.db.list_hidden_or_trashed_messages(limit)
    }

    pub fn recalled_messages_page(
        &self,
        before_ts: Option<i64>,
        limit: usize,
    ) -> (Vec<Value>, usize) {
        self.db.list_recalled_messages_page(before_ts, limit)
    }

    pub fn thread_interaction_stats(&self) -> Vec<crate::db::ThreadInteractionStat> {
        self.db.thread_interaction_stats()
    }

    pub fn recent_activity_events(&self, my_name: &str, limit: usize) -> Vec<Value> {
        self.db.recent_activity_events(my_name, limit)
    }
}
