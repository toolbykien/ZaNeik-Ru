use super::*;

impl Db {
    // -----------------------------------------------------------------------
    // Registry hội thoại (`conversations`) — nguồn vật chất hoá đầy đủ cho
    // `threads()`: bạn 1-1, nhóm, OA, Cloud của tôi, người lạ, thread ẩn,
    // thread chỉ có từ sync-v2 mà server `get-last-msgs` không trả.
    // -----------------------------------------------------------------------

    /// Ghi nhớ danh tính hội thoại (id/tên/avatar/loại). Chỉ cập nhật các
    /// trường không rỗng; `conv_type` chỉ nâng cấp khi đang `unknown` hoặc
    /// khi giá trị mới trùng (không hạ cấp loại đã biết).
    pub fn remember_conversation(&self, id: &str, name: &str, avatar: &str, conv_type: &str) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let conv_type = conv_type.trim();
        let conv_type = if conv_type.is_empty() { "unknown" } else { conv_type };
        let avatar_clean = {
            let a = avatar.trim();
            if a.ends_with("/default") { "" } else { a }
        };
        let Ok(conn) = self.lock() else { return };
        let now = now_seconds();
        let _ = conn.execute(
            "INSERT INTO conversations (id, name, avatar, conv_type, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                name = CASE WHEN trim(excluded.name) = '' THEN conversations.name ELSE excluded.name END,
                avatar = CASE WHEN trim(excluded.avatar) = '' THEN conversations.avatar ELSE excluded.avatar END,
                conv_type = CASE
                    WHEN excluded.conv_type = 'unknown' THEN conversations.conv_type
                    WHEN excluded.conv_type = 'cloud' AND conversations.conv_type IN ('unknown', 'user') THEN 'cloud'
                    WHEN excluded.conv_type = 'oa' AND conversations.conv_type IN ('unknown', 'user') THEN 'oa'
                    WHEN excluded.conv_type = 'group' AND conversations.conv_type IN ('unknown', 'user') THEN 'group'
                    WHEN conversations.conv_type = 'unknown' OR excluded.conv_type = conversations.conv_type THEN excluded.conv_type
                    ELSE conversations.conv_type END,
                updated_at = excluded.updated_at",
            rusqlite::params![id, name.trim(), avatar_clean, conv_type, now],
        );
    }

    /// Chỉ cập nhật tên/avatar/loại `'user'` nếu hội thoại ĐÃ tồn tại trong bảng `conversations`
    /// (không chèn hàng trăm bạn bè chưa từng nhắn tin với `last_ts = 0` vào registry).
    pub fn update_existing_user_conversation(&self, id: &str, name: &str, avatar: &str) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let avatar_clean = {
            let a = avatar.trim();
            if a.ends_with("/default") { "" } else { a }
        };
        let Ok(conn) = self.lock() else { return };
        let now = now_seconds();
        let _ = conn.execute(
            "UPDATE conversations SET
                name = CASE WHEN trim(?2) = '' THEN name ELSE ?2 END,
                avatar = CASE WHEN trim(?3) = '' THEN avatar ELSE ?3 END,
                conv_type = CASE WHEN conv_type IN ('unknown', 'oa') THEN 'user' ELSE conv_type END,
                updated_at = ?4
             WHERE id = ?1 AND conv_type NOT IN ('group', 'cloud')",
            rusqlite::params![id, name.trim(), avatar_clean, now],
        );
    }

    /// Đồng bộ cờ `pinned` trong DB với danh sách ghim chính thức từ server (`pinconvers/list`),
    /// xoá cờ `pinned=1` cũ nếu hội thoại đã bị bỏ ghim trên thiết bị khác.
    pub fn sync_pinned_flags(&self, pinned_ids: &[String]) {
        let Ok(mut conn) = self.lock() else { return };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return;
        };
        let _ = tx.execute("UPDATE conversations SET pinned = 0 WHERE pinned != 0", []);
        if let Ok(mut stmt) =
            tx.prepare_cached("UPDATE conversations SET pinned = 1 WHERE id = ?1 OR id = ?2")
        {
            for raw in pinned_ids {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let stripped = trimmed
                    .strip_prefix('u')
                    .or_else(|| trimmed.strip_prefix('g'))
                    .filter(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
                    .unwrap_or(trimmed);
                let _ = stmt.execute(rusqlite::params![trimmed, stripped]);
            }
        }
        let clean_pins: Vec<String> = pinned_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if let Ok(json_str) = serde_json::to_string(&clean_pins) {
            let _ = tx.execute(
                "INSERT INTO settings (key, value) VALUES ('server_pin_ids', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![json_str],
            );
        }
        let _ = tx.commit();
    }

    /// Thứ tự các hội thoại đã ghim lưu gần nhất từ server (`settings["server_pin_ids"]`).
    pub fn server_pin_order_ids(&self) -> Vec<String> {
        let Some(raw) = self.setting("server_pin_ids") else {
            return Vec::new();
        };
        serde_json::from_str::<Vec<String>>(&raw)
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// Xác nhận hội thoại cá nhân thật từ `/api/social/friend/getfriends` (`type == 0`, không phải OA):
    /// tự sửa lại `conv_type = 'user'` nếu trước đó bị gắn nhầm `'oa'` do bạn bè gửi/chuyển tiếp thẻ webcontent/OA.
    pub fn confirm_user_conversation(&self, id: &str, name: &str, avatar: &str) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let avatar_clean = {
            let a = avatar.trim();
            if a.ends_with("/default") { "" } else { a }
        };
        let Ok(conn) = self.lock() else { return };
        let now = now_seconds();
        let _ = conn.execute(
            "INSERT INTO conversations (id, name, avatar, conv_type, updated_at)
             VALUES (?1, ?2, ?3, 'user', ?4)
             ON CONFLICT(id) DO UPDATE SET
                name = CASE WHEN conversations.conv_type IN ('group', 'cloud') OR trim(excluded.name) = '' THEN conversations.name ELSE excluded.name END,
                avatar = CASE WHEN conversations.conv_type IN ('group', 'cloud') OR trim(excluded.avatar) = '' THEN conversations.avatar ELSE excluded.avatar END,
                conv_type = CASE
                    WHEN conversations.conv_type IN ('unknown', 'oa') THEN 'user'
                    ELSE conversations.conv_type END,
                updated_at = excluded.updated_at",
            rusqlite::params![id, name.trim(), avatar_clean, now],
        );
    }

    /// Chỉ nâng cấp sang `'oa'` khi hội thoại chưa xác định (`unknown`), không bao giờ ghi đè
    /// bạn bè cá nhân (`user`) chỉ vì họ gửi/chuyển tiếp 1 thẻ `chat.webcontent` hay `zinstant`.
    pub fn hint_oa_if_unknown(&self, id: &str) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let Ok(conn) = self.lock() else { return };
        let now = now_seconds();
        let _ = conn.execute(
            "INSERT INTO conversations (id, name, avatar, conv_type, updated_at)
             VALUES (?1, '', '', 'oa', ?2)
             ON CONFLICT(id) DO UPDATE SET
                conv_type = CASE WHEN conversations.conv_type = 'unknown' THEN 'oa' ELSE conversations.conv_type END,
                updated_at = excluded.updated_at",
            rusqlite::params![id, now],
        );
    }

    /// Nâng cấp các hội thoại không nằm trong danh bạ bạn bè (`friend_ids`) có chứa
    /// dấu hiệu đặc trưng OA (`chat.list.action`, `l.a.header.only`, `zinstantdata_id`,
    /// `zinst-stc.zadn.vn`, `oaId`, `oa.zalo.me`) từ `user`/`unknown` sang `oa`
    /// để không bị phân loại nhầm vào mục "Tin nhắn từ người lạ".
    pub fn upgrade_oa_conversations_from_messages(
        &self,
        friend_ids: &std::collections::HashSet<String>,
    ) -> usize {
        let Ok(mut conn) = self.lock() else {
            return 0;
        };
        let mut candidates: Vec<String> = Vec::new();
        if let Ok(mut st) = conn.prepare(
            "SELECT c.id FROM conversations c
             WHERE c.conv_type IN ('unknown', 'user')
               AND (
                   c.last_msg_type = 'chat.list.action'
                   OR EXISTS (
                       SELECT 1 FROM messages m
                       WHERE m.thread_id = c.id
                         AND m.content NOT LIKE '%zinstant.bankcard%'
                         AND (
                             m.msg_type = 'chat.list.action'
                             OR m.content LIKE '%l.a.header.only%'
                             OR m.content LIKE '%zinstantdata_id%'
                             OR m.content LIKE '%zinst-stc.zadn.vn%'
                             OR m.content LIKE '%\"oaId\"%'
                             OR m.content LIKE '%oa.zalo.me%'
                             OR m.content LIKE '%\"bizId\"%'
                             OR m.content LIKE '%broadcastId%'
                         )
                   )
               )",
        ) {
            if let Ok(iter) = st.query_map([], |r| r.get::<_, String>(0)) {
                for id in iter.flatten() {
                    if !id.is_empty() && !friend_ids.contains(&id) {
                        candidates.push(id);
                    }
                }
            }
        }
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return 0;
        };
        // Sửa ngược các tài khoản cá nhân trước đó bị gắn nhầm 'oa' chỉ vì từng gửi thẻ ngân hàng.
        let _ = tx.execute(
            "UPDATE conversations SET conv_type = 'user'
             WHERE conv_type = 'oa'
               AND last_msg_type != 'chat.list.action'
               AND EXISTS (
                   SELECT 1 FROM messages m
                   WHERE m.thread_id = conversations.id AND m.content LIKE '%zinstant.bankcard%'
               )
               AND NOT EXISTS (
                   SELECT 1 FROM messages m
                   WHERE m.thread_id = conversations.id
                     AND m.content NOT LIKE '%zinstant.bankcard%'
                     AND (
                         m.msg_type = 'chat.list.action'
                         OR m.content LIKE '%l.a.header.only%'
                         OR m.content LIKE '%\"oaId\"%'
                         OR m.content LIKE '%oa.zalo.me%'
                         OR m.content LIKE '%zinstantdata_id%'
                     )
               )",
            [],
        );
        let mut updated = 0usize;
        if !candidates.is_empty() {
            if let Ok(mut st_upd) = tx.prepare_cached(
                "UPDATE conversations SET conv_type = 'oa' WHERE id = ?1 AND conv_type IN ('unknown', 'user')",
            ) {
                for id in candidates {
                    if let Ok(n) = st_upd.execute(rusqlite::params![id]) {
                        updated += n;
                    }
                }
            }
        }
        let _ = tx.commit();
        updated
    }

    /// Ghi nhớ danh tính NHÓM: registry hội thoại (loại buộc `group`) + sĩ số.
    /// Tên/avatar rỗng không xoá dữ liệu cũ; `total <= 0` không hạ sĩ số.
    pub fn remember_group(&self, id: &str, name: &str, avatar: &str, total: i64) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        self.remember_conversation(id, name, avatar, "group");
        if total > 0 {
            if let Ok(conn) = self.lock() {
                let _ = conn.execute(
                    "UPDATE conversations SET member_count = MAX(member_count, ?2) WHERE id = ?1",
                    rusqlite::params![id, total],
                );
            }
        }
    }

    /// Cập nhật chính xác sĩ số thành viên nhóm (cho phép giảm khi xoá/rời thành viên).
    pub fn set_group_member_count(&self, id: &str, total: i64) {
        let id = id.trim();
        if id.is_empty() || id == "0" || total <= 0 {
            return;
        }
        if let Ok(conn) = self.lock() {
            let _ = conn.execute(
                "UPDATE conversations SET member_count = ?2 WHERE id = ?1",
                rusqlite::params![id, total],
            );
        }
    }

    /// Lưu tối đa 4 URL avatar thành viên (JSON array) cho nhóm trong `conversations.member_avatars`.
    /// Bỏ qua chuỗi rỗng, `/default` và trùng lặp; danh sách rỗng không ghi đè dữ liệu cũ.
    pub fn set_group_avatars(&self, id: &str, avatars: &[String]) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let mut cleaned: Vec<String> = Vec::new();
        for raw in avatars {
            let u = raw.trim();
            if u.is_empty() || u.ends_with("/default") {
                continue;
            }
            if !cleaned.iter().any(|x| x == u) {
                cleaned.push(u.to_string());
                if cleaned.len() >= 4 {
                    break;
                }
            }
        }
        if cleaned.is_empty() {
            return;
        }
        let Ok(encoded) = serde_json::to_string(&cleaned) else {
            return;
        };
        if let Ok(conn) = self.lock() {
            let _ = conn.execute(
                "UPDATE conversations SET member_avatars = ?2 WHERE id = ?1",
                rusqlite::params![id, encoded],
            );
        }
    }

    /// Dọn các hàng `conversations` rỗng (chưa có preview/tin nhắn, không ghim, không ẩn, không phải Cloud)
    /// phát sinh từ sync cũ. Trả số hàng đã xoá.
    pub fn prune_empty_synced_conversations(&self) -> usize {
        let Ok(conn) = self.lock() else {
            return 0;
        };
        prune_empty_synced_conversations_in_conn(&conn)
    }

    /// Cập nhật tin cuối của hội thoại trong registry. Chỉ nhận tin mới hơn
    /// (`ts >= last_ts`) để batch sync lệch thứ tự không ghi đè preview mới.
    /// `text` rỗng + ts cũ → chỉ nâng `conv_type`/mốc nếu có.
    pub fn update_conversation_last(
        &self,
        id: &str,
        conv_type: &str,
        text: &str,
        msg_type: &str,
        ts: i64,
        msg_id: &str,
        cli_msg_id: &str,
    ) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let ctype = {
            let t = conv_type.trim();
            if t.is_empty() {
                "unknown"
            } else {
                t
            }
        };
        let Ok(conn) = self.lock() else { return };
        if self.is_message_deleted(id, Some(msg_id), Some(cli_msg_id), ts) {
            return;
        }
        let now = now_seconds();
        let _ = conn.execute(
            "INSERT INTO conversations (id, conv_type, last_text, last_msg_type, last_ts, last_msg_id, last_cli_msg_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                last_text = CASE WHEN excluded.last_ts >= conversations.last_ts AND trim(excluded.last_text) != ''
                                 THEN excluded.last_text ELSE conversations.last_text END,
                last_msg_type = CASE WHEN excluded.last_ts >= conversations.last_ts
                                 THEN excluded.last_msg_type ELSE conversations.last_msg_type END,
                last_ts = CASE WHEN excluded.last_ts >= conversations.last_ts THEN excluded.last_ts ELSE conversations.last_ts END,
                last_msg_id = CASE WHEN excluded.last_ts >= conversations.last_ts AND trim(excluded.last_msg_id) != ''
                                 THEN excluded.last_msg_id ELSE conversations.last_msg_id END,
                last_cli_msg_id = CASE WHEN excluded.last_ts >= conversations.last_ts AND trim(excluded.last_cli_msg_id) != ''
                                 THEN excluded.last_cli_msg_id ELSE conversations.last_cli_msg_id END,
                conv_type = CASE
                    WHEN excluded.conv_type = 'unknown' THEN conversations.conv_type
                    WHEN excluded.conv_type = 'oa' AND conversations.conv_type = 'user' THEN 'oa'
                    WHEN conversations.conv_type = 'unknown' OR excluded.conv_type = conversations.conv_type THEN excluded.conv_type
                    ELSE conversations.conv_type END,
                updated_at = excluded.updated_at",
            rusqlite::params![id, ctype, text.trim(), msg_type.trim(), ts, msg_id.trim(), cli_msg_id.trim(), now],
        );
    }

    /// Lấy metadata người gửi của tin mới nhất (chưa bị xoá) trong hội thoại:
    /// `(mine, resolved_sender_name)` để sidebar hiển thị tiền tố `"Bạn: "` / `"{Tên}: "`.
    pub fn latest_sender_meta(&self, thread_id: &str) -> Option<(bool, String)> {
        let ram_deleted = self
            .deleted_ids
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        self.with_read(|conn| {
            let names = user_names_from_conn(conn);
            let db_del = deleted_msg_ids_from_conn(conn, thread_id);
            latest_sender_meta_from_conn_with_deleted(
                conn,
                thread_id,
                &names,
                &ram_deleted,
                Some(&db_del),
            )
        })
        .ok()
        .flatten()
    }

    /// Nạp metadata người gửi tin cuối theo lô cho nhiều hội thoại trong ĐÚNG 1 lần khóa kết nối đọc WAL,
    /// gom toàn bộ `chat.delete` trong 1 truy vấn partial index duy nhất thay vì lặp `N_threads` lần (`[CRIT-04]`).
    pub fn latest_sender_meta_batch(
        &self,
        thread_ids: &[String],
        names: &std::collections::HashMap<String, String>,
    ) -> std::collections::HashMap<String, (bool, String)> {
        if thread_ids.is_empty() {
            return std::collections::HashMap::new();
        }
        let ram_deleted = self
            .deleted_ids
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        self.with_read(|conn| {
            let db_deleted_by_tid = all_deleted_msg_ids_by_thread(conn);
            let mut out = std::collections::HashMap::with_capacity(thread_ids.len());
            for tid in thread_ids {
                if let Some(meta) = latest_sender_meta_from_conn_with_deleted(
                    conn,
                    tid,
                    names,
                    &ram_deleted,
                    db_deleted_by_tid.get(tid),
                ) {
                    out.insert(tid.clone(), meta);
                }
            }
            out
        })
        .unwrap_or_default()
    }

    /// Tập `thread_id` đã từng có ít nhất 1 tin nhắn do chính mình gửi (`direction = 'me'`, chưa vào thùng rác).
    /// Dùng để đưa hội thoại với người lạ ra khỏi mục "Tin nhắn từ người lạ" ngay khi mình đã nhắn tin/trả lời.
    pub fn threads_with_my_messages(&self) -> std::collections::HashSet<String> {
        self.with_read(|conn| {
            let mut out = std::collections::HashSet::new();
            let Ok(mut stmt) = conn.prepare(
                "SELECT DISTINCT thread_id FROM messages WHERE direction = 'me' AND COALESCE(trashed, 0) = 0",
            ) else {
                return out;
            };
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for tid in rows.flatten() {
                    if !tid.is_empty() {
                        out.insert(tid);
                    }
                }
            }
            out
        })
        .unwrap_or_default()
    }

    /// Gộp cả preview lẫn sender_meta tin cuối theo lô trong ĐÚNG 1 lượt truy vấn SQLite
    /// (1 lần `all_deleted_msg_ids_by_thread` + 1 câu `LIMIT 25` mỗi hội thoại thay vì 2 lượt).
    pub fn latest_preview_and_sender_batch(
        &self,
        thread_ids: &[String],
        names: &std::collections::HashMap<String, String>,
    ) -> (
        std::collections::HashMap<String, (String, String, i64, String, String)>,
        std::collections::HashMap<String, (bool, String)>,
    ) {
        if thread_ids.is_empty() {
            return (
                std::collections::HashMap::new(),
                std::collections::HashMap::new(),
            );
        }
        let ram_deleted = self
            .deleted_ids
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        self.with_read(|conn| {
            let db_deleted_by_tid = all_deleted_msg_ids_by_thread(conn);
            let mut previews = std::collections::HashMap::with_capacity(thread_ids.len());
            let mut senders = std::collections::HashMap::with_capacity(thread_ids.len());
            for tid in thread_ids {
                if let Some((preview, meta)) = latest_preview_and_sender_from_conn_with_deleted(
                    conn,
                    tid,
                    names,
                    &ram_deleted,
                    db_deleted_by_tid.get(tid),
                ) {
                    previews.insert(tid.clone(), preview);
                    senders.insert(tid.clone(), meta);
                }
            }
            (previews, senders)
        })
        .unwrap_or_default()
    }

    /// Tìm các `messages.sender` / `messages.sender_uid` chưa có tên thật (globalId 32 ký tự hoặc uid số thuần)
    /// để giải mã tên thành viên nhóm ngoài danh bạ (chạy trên `bg_read_conn` tách biệt với UI).
    pub fn unresolved_sender_ids(&self, thread_id: Option<&str>, limit: usize) -> Vec<String> {
        self.with_bg_read(|conn| {
            let names = user_names_from_conn(conn);
            let mut out = Vec::new();
            let mut push_if_unresolved = |s: String| -> bool {
                let t = s.trim();
                if t.is_empty() || t == "0" || names.contains_key(t) {
                    return false;
                }
                let is_gid = crate::chat::looks_like_global_id(t);
                let is_uid = t.len() >= 6 && t.bytes().all(|b| b.is_ascii_digit());
                if (is_gid || is_uid) && !out.iter().any(|x| x == t) {
                    out.push(t.to_string());
                }
                out.len() >= limit
            };
            if let Some(tid) = thread_id.filter(|s| !s.trim().is_empty()) {
                if let Ok(mut st) = conn.prepare_cached(
                    "SELECT DISTINCT cand FROM (
                         SELECT CASE WHEN sender IS NOT NULL AND sender != '' THEN sender ELSE sender_uid END AS cand
                         FROM messages
                         WHERE thread_id = ?1 AND direction = 'them'
                           AND ((sender IS NOT NULL AND sender != '') OR sender_uid != '')
                         ORDER BY ts DESC, id DESC LIMIT 300
                     )",
                ) {
                    if let Ok(iter) =
                        st.query_map(rusqlite::params![tid.trim()], |r| r.get::<_, String>(0))
                    {
                        for s in iter.flatten() {
                            if push_if_unresolved(s) {
                                break;
                            }
                        }
                    }
                }
            } else if let Ok(mut st) = conn.prepare_cached(
                "SELECT DISTINCT cand FROM (
                     SELECT CASE WHEN sender IS NOT NULL AND sender != '' THEN sender ELSE sender_uid END AS cand
                     FROM messages
                     WHERE direction = 'them'
                       AND ((sender IS NOT NULL AND sender != '') OR sender_uid != '')
                     ORDER BY ts DESC, id DESC LIMIT 4000
                 )",
            ) {
                if let Ok(iter) = st.query_map([], |r| r.get::<_, String>(0)) {
                    for s in iter.flatten() {
                        if push_if_unresolved(s) {
                            break;
                        }
                    }
                }
            }
            out
        })
        .unwrap_or_default()
    }

    /// Cập nhật tên thật cho các `globalId` / `uid` người gửi trong cả `user_names` và `messages.sender`
    /// trong 1 transaction duy nhất, đồng thời BẢO TOÀN `messages.sender_uid` nguyên vẹn (`[HIGH-05]`).
    pub fn resolve_sender_names(&self, mapping: &[(String, String)]) -> usize {
        if mapping.is_empty() {
            return 0;
        }
        let Ok(mut conn) = self.lock() else {
            return 0;
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) else {
            return 0;
        };
        let mut updated = 0usize;
        {
            let Ok(mut ins_u) = tx.prepare_cached(
                "INSERT INTO user_names (uid, name) VALUES (?1, ?2)
                 ON CONFLICT(uid) DO UPDATE SET name = excluded.name",
            ) else {
                return 0;
            };
            let Ok(mut upd_by_sender) = tx.prepare_cached(
                "UPDATE messages
                 SET sender_uid = CASE WHEN sender_uid = '' THEN ?1 ELSE sender_uid END,
                     sender = ?2
                 WHERE sender = ?1",
            ) else {
                return 0;
            };
            let Ok(mut upd_by_uid) = tx.prepare_cached(
                "UPDATE messages
                 SET sender = ?2
                 WHERE sender_uid = ?1 AND (sender IS NULL OR sender = '' OR sender = ?1)",
            ) else {
                return 0;
            };
            for (raw_id, real_name) in mapping {
                let k = raw_id.trim();
                let n = real_name.trim();
                if k.is_empty() || n.is_empty() || k == n {
                    continue;
                }
                let _ = ins_u.execute(rusqlite::params![k, n]);
                let mut touched_this_key = false;
                if let Ok(cnt) = upd_by_sender.execute(rusqlite::params![k, n]) {
                    if cnt > 0 {
                        touched_this_key = true;
                    }
                }
                if let Ok(cnt2) = upd_by_uid.execute(rusqlite::params![k, n]) {
                    if cnt2 > 0 {
                        touched_this_key = true;
                    }
                }
                if touched_this_key {
                    updated += 1;
                }
            }
        }
        let _ = tx.commit();
        updated
    }

    /// Điền ngay tên thật cho mọi `messages.sender` đang là `globalId` 32 ký tự hoặc `uid` số
    /// nếu `user_names` đã có sẵn ánh xạ. Kiểm tra trước trên `read_conn` qua `idx_messages_sender` /
    /// `idx_messages_sender_uid` để KHÔNG BAO GIỜ quét full 740k dòng dưới khóa ghi khi không có gì cần đổi (`[HIGH-01]`).
    pub fn backfill_cached_sender_names(&self) -> usize {
        let pending: Vec<(String, String)> = self
            .with_bg_read(|conn| {
                let Ok(mut st) = conn.prepare_cached(
                    "SELECT u.uid, u.name
                     FROM user_names u
                     WHERE trim(u.name) != '' AND u.name != u.uid
                       AND (length(u.uid) = 32 OR (length(u.uid) >= 6 AND u.uid NOT GLOB '*[^0-9]*'))
                       AND (
                           EXISTS (
                               SELECT 1 FROM messages m
                               WHERE m.sender = u.uid AND m.direction = 'them'
                               LIMIT 1
                           )
                           OR EXISTS (
                               SELECT 1 FROM messages m
                               WHERE m.sender_uid = u.uid
                                 AND (m.sender IS NULL OR m.sender = '')
                                 AND m.direction = 'them'
                               LIMIT 1
                           )
                       )",
                ) else {
                    return Vec::new();
                };
                st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                    .ok()
                    .map(|rows| rows.flatten().collect())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        if pending.is_empty() {
            return 0;
        }
        let Ok(mut conn) = self.lock() else {
            return 0;
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return 0;
        };
        let mut total_rows = 0usize;
        {
            if let Ok(mut st_s) = tx.prepare_cached(
                "UPDATE messages
                 SET sender_uid = CASE WHEN sender_uid = '' THEN ?1 ELSE sender_uid END,
                     sender = ?2
                 WHERE sender = ?1 AND direction = 'them'",
            ) {
                for (uid, name) in &pending {
                    total_rows += st_s.execute(rusqlite::params![uid, name]).unwrap_or(0);
                }
            }
            if let Ok(mut st_u) = tx.prepare_cached(
                "UPDATE messages
                 SET sender = ?2
                 WHERE sender_uid = ?1 AND (sender IS NULL OR sender = '') AND direction = 'them'",
            ) {
                for (uid, name) in &pending {
                    total_rows += st_u.execute(rusqlite::params![uid, name]).unwrap_or(0);
                }
            }
        }
        let _ = tx.commit();
        total_rows
    }

    /// Tự động sửa các nhãn `text` cũ bị gán sai từ bản sync trước:
    /// - `chat.video.msg` / `chat.video` mang `[Tin nhắn]` -> `[Video]`
    /// - `chat.doodle` mang `[Tin nhắn]` -> `[Hình vẽ]`
    /// - `chat.recommended` dạng `recommened.link` mang `[Cuộc gọi]` -> `[Liên kết]`
    /// - `chat.recommended` dạng `recommened.user` mang `[Cuộc gọi]` -> `[Danh thiếp]`
    pub fn repair_synced_message_labels(&self) -> usize {
        let Ok(conn) = self.lock() else {
            return 0;
        };
        repair_synced_message_labels_in_conn(&conn)
    }

    /// Chụp mốc AUTOINCREMENT trước khi gọi API để giữ cả tin đến sau có cùng timestamp.
    pub(crate) fn thread_delete_cutoff(&self, tid: &str) -> Result<ThreadDeleteCutoff, String> {
        self.with_read(|conn| {
            conn.query_row(
                "SELECT COALESCE((SELECT MAX(id) FROM messages), 0),
                        COALESCE((SELECT last_ts FROM conversations WHERE id = ?1), 0),
                        COALESCE((SELECT last_msg_id FROM conversations WHERE id = ?1), ''),
                        COALESCE((SELECT last_cli_msg_id FROM conversations WHERE id = ?1), '')",
                [tid],
                |r| {
                    Ok(ThreadDeleteCutoff {
                        row_id: r.get(0)?,
                        preview_ts: r.get(1)?,
                        preview_mid: r.get(2)?,
                        preview_cid: r.get(3)?,
                    })
                },
            )
            .map_err(|e| e.to_string())
        })?
    }

    /// Chỉ xoá phần lịch sử có trước yêu cầu `deleteconver` đã thành công.
    pub(crate) fn delete_thread_local(
        &self,
        tid: &str,
        cutoff: ThreadDeleteCutoff,
        db_gen: u64,
    ) -> Result<(), String> {
        let mut conn = self.lock()?;
        if self.current_db_gen() != db_gen {
            return Err("phiên đã thay đổi".into());
        }
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        // Retain exact IDs for recent deleted messages and for the old preview, even
        // when the preview has no corresponding history row. Share the existing
        // bounded, per-account tombstone store.
        let mut keys = Vec::new();
        {
            let mut stmt = tx
                .prepare_cached(
                    "SELECT msg_id, cli_msg_id FROM (
                         SELECT id, msg_id, cli_msg_id FROM messages
                         WHERE thread_id = ?1 AND id <= ?2
                           AND (COALESCE(msg_id, '') NOT IN ('', '0') OR
                                COALESCE(cli_msg_id, '') NOT IN ('', '0'))
                         ORDER BY id DESC LIMIT ?3
                     ) ORDER BY id",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(
                    rusqlite::params![tid, cutoff.row_id, (MAX_DELETED_TOMBSTONES / 2) as i64],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (mid, cid) = row.map_err(|e| e.to_string())?;
                keys.extend(thread_tombstone_keys(tid, mid.as_deref(), cid.as_deref()));
            }
        }
        keys.extend(thread_tombstone_keys(
            tid,
            Some(&cutoff.preview_mid),
            Some(&cutoff.preview_cid),
        ));
        if !keys.is_empty() {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO deleted_tombstones (tomb_key, deleted_at) VALUES (?1, ?2)
                 ON CONFLICT(tomb_key) DO UPDATE SET deleted_at = excluded.deleted_at",
            ).map_err(|e| e.to_string())?;
            for key in &keys {
                stmt.execute(rusqlite::params![key, next_tombstone_clock_us()])
                    .map_err(|e| e.to_string())?;
            }
            tx.execute(
                "DELETE FROM deleted_tombstones WHERE tomb_key IN (
                     SELECT tomb_key FROM deleted_tombstones ORDER BY deleted_at DESC
                     LIMIT -1 OFFSET ?1
                 )",
                [MAX_DELETED_TOMBSTONES as i64],
            ).map_err(|e| e.to_string())?;
        }
        tx.execute(
            "DELETE FROM messages WHERE thread_id = ?1 AND id <= ?2",
            rusqlite::params![tid, cutoff.row_id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM conversations WHERE id = ?1 AND last_ts <= ?2
             AND NOT EXISTS (SELECT 1 FROM messages WHERE thread_id = ?1)",
            rusqlite::params![tid, cutoff.preview_ts],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        if !keys.is_empty() {
            if let Ok(mut deleted) = self.deleted_ids.lock() {
                *deleted = load_deleted_ids_from_conn(&conn);
            }
        }
        Ok(())
    }

    /// Cờ trạng thái hội thoại (ẩn/tắt thông báo/ghim/số chưa đọc). `None`
    /// = giữ nguyên giá trị đã lưu.
    pub fn set_conversation_flags(
        &self,
        id: &str,
        hidden: Option<bool>,
        muted: Option<bool>,
        pinned: Option<bool>,
        unread: Option<i64>,
    ) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let Ok(mut conn) = self.lock() else { return };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return;
        };
        let now = now_seconds();
        // Ensure row exists first (flags có thể đến trước khi biết danh tính).
        let _ = tx.execute(
            "INSERT INTO conversations (id, updated_at) VALUES (?1, ?2)
             ON CONFLICT(id) DO NOTHING",
            rusqlite::params![id, now],
        );
        let _ = tx.execute(
            "UPDATE conversations SET
                hidden = COALESCE(?2, hidden),
                muted = COALESCE(?3, muted),
                pinned = COALESCE(?4, pinned),
                unread = COALESCE(?5, unread),
                updated_at = ?6
             WHERE id = ?1",
            rusqlite::params![
                id,
                hidden.map(|v| v as i64),
                muted.map(|v| v as i64),
                pinned.map(|v| v as i64),
                unread,
                now
            ],
        );
        if let Some(m) = muted {
            // Đồng bộ danh sách `server_muted_ids` trong settings khi người dùng tự đổi mute cục bộ.
            let mut set: Vec<String> = tx
                .query_row(
                    "SELECT value FROM settings WHERE key = 'server_muted_ids'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
                .unwrap_or_default();
            if m {
                if !set.iter().any(|x| x == id) {
                    set.push(id.to_string());
                }
            } else {
                set.retain(|x| x != id);
            }
            if let Ok(json_str) = serde_json::to_string(&set) {
                let _ = tx.execute(
                    "INSERT INTO settings (key, value) VALUES ('server_muted_ids', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    rusqlite::params![json_str],
                );
            }
        }
        let _ = tx.commit();
    }

    /// Đồng bộ trạng thái tắt thông báo (`muted`) từ Zalo server (`/api/social/profile/getmute`)
    /// trong 1 transaction duy nhất:
    /// - Đặt `muted = 0` cho các hội thoại không còn trong `muted_ids`.
    /// - Chỉ `UPDATE conversations SET muted = 1` cho dòng ĐÃ TỒN TẠI (tuyệt đối KHÔNG tạo hàng ma rỗng).
    /// - Lưu `muted_ids` vào `settings["server_muted_ids"]` để `threads()` overlay chính xác ngay cả
    ///   với nhóm/bạn bè chưa nằm trong bảng `conversations`.
    pub fn sync_muted_flags(&self, muted_ids: &[String]) {
        let mut clean: Vec<String> = Vec::with_capacity(muted_ids.len());
        let mut seen = std::collections::HashSet::new();
        for raw in muted_ids {
            let id = raw.trim();
            if !id.is_empty() && id != "0" && seen.insert(id.to_string()) {
                clean.push(id.to_string());
            }
        }
        let Ok(mut conn) = self.lock() else { return };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) else {
            return;
        };
        let _ = tx.execute("UPDATE conversations SET muted = 0 WHERE muted != 0", []);
        if !clean.is_empty() {
            if let Ok(mut stmt) =
                tx.prepare("UPDATE conversations SET muted = 1 WHERE id = ?1")
            {
                for id in &clean {
                    let _ = stmt.execute(rusqlite::params![id]);
                }
            }
        }
        if let Ok(json_str) = serde_json::to_string(&clean) {
            let _ = tx.execute(
                "INSERT INTO settings (key, value) VALUES ('server_muted_ids', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![json_str],
            );
        }
        let _ = tx.commit();
    }

    /// Tập các thread ID đang ẩn lưu tại `settings["server_hidden_ids"]`.
    pub fn server_hidden_ids(&self) -> std::collections::HashSet<String> {
        let Some(raw) = self.setting("server_hidden_ids") else {
            return std::collections::HashSet::new();
        };
        serde_json::from_str::<Vec<String>>(&raw)
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "0")
            .collect()
    }

    /// Tập các thread ID đang bị tắt thông báo theo `settings["server_muted_ids"]`.
    pub fn server_muted_ids(&self) -> std::collections::HashSet<String> {
        let Some(raw) = self.setting("server_muted_ids") else {
            return std::collections::HashSet::new();
        };
        serde_json::from_str::<Vec<String>>(&raw)
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "0")
            .collect()
    }

    /// Lưu bền danh sách hội thoại thuộc mục "Khác" (`archivedchat/list`) xuống SQLite
    /// để lần mở app kế tiếp phân tách đúng **Ưu tiên / Khác** ngay lập tức mà không bị chớp nháy.
    pub fn sync_archived_ids(&self, archived_ids: &[String]) {
        let mut clean: Vec<String> = Vec::new();
        for raw in archived_ids {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed == "0" {
                continue;
            }
            if !clean.iter().any(|x| x == trimmed) {
                clean.push(trimmed.to_string());
            }
        }
        if let Ok(json_str) = serde_json::to_string(&clean) {
            self.set_setting("server_archived_ids", &json_str);
        }
    }

    /// Tập các thread ID đang nằm trong mục "Khác" lưu tại `settings["server_archived_ids"]`.
    pub fn server_archived_ids(&self) -> std::collections::HashSet<String> {
        let Some(raw) = self.setting("server_archived_ids") else {
            return std::collections::HashSet::new();
        };
        serde_json::from_str::<Vec<String>>(&raw)
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "0")
            .collect()
    }

    /// Cập nhật tức thì trạng thái mục "Khác" của 1 hội thoại trong `settings["server_archived_ids"]`.
    pub fn set_thread_archived_local(&self, thread_id: &str, archived: bool) {
        let tid = thread_id.trim();
        if tid.is_empty() || tid == "0" {
            return;
        }
        let mut set = self.server_archived_ids();
        if archived {
            set.insert(tid.to_string());
        } else {
            set.remove(tid);
        }
        let mut list: Vec<String> = set.into_iter().collect();
        list.sort();
        if let Ok(json_str) = serde_json::to_string(&list) {
            self.set_setting("server_archived_ids", &json_str);
        }
    }

    /// Lưu danh sách UID bạn bè từ server vào `settings["server_friend_ids"]` để `threads_local_instant`
    /// phân loại đúng "Tin nhắn từ người lạ" ngay khi khởi động mà không bị chớp nhảy ra danh sách ưu tiên.
    pub fn save_server_friend_ids(&self, ids: &[String]) {
        let mut clean: Vec<String> = ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "0")
            .collect();
        clean.sort();
        clean.dedup();
        if let Ok(json_str) = serde_json::to_string(&clean) {
            self.set_setting("server_friend_ids", &json_str);
        }
    }

    /// Tập UID bạn bè đã đồng bộ từ server (`None` nếu chưa từng lưu lần nào).
    pub fn server_friend_ids(&self) -> Option<std::collections::HashSet<String>> {
        let raw = self.setting("server_friend_ids")?;
        let set = serde_json::from_str::<Vec<String>>(&raw)
            .ok()?
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "0")
            .collect();
        Some(set)
    }

    /// Chuẩn hoá hash PIN MD5 cấp tài khoản từ server (`hiddenconvers/get-all`):
    /// trim + lowercase, chỉ nhận đúng 32 ký tự hex (bỏ qua rỗng / `"0"` / sai dạng).
    fn normalize_server_pin_md5(pin: Option<&str>) -> Option<String> {
        let lowered = pin?.trim().to_ascii_lowercase();
        if lowered.len() == 32 && lowered.bytes().all(|b| b.is_ascii_hexdigit()) {
            Some(lowered)
        } else {
            None
        }
    }

    /// Đồng bộ cờ `hidden` trong DB với danh sách chính thức từ server
    /// (`/api/hiddenconvers/get-all`), trong 1 transaction duy nhất:
    /// - Bước A (#191): gỡ `hidden=1` cũ của mọi hội thoại đã được bỏ ẩn trên
    ///   thiết bị khác, đặt `hidden=1` cho danh sách server, và xoá sạch PIN
    ///   cục bộ của các hội thoại không còn ẩn.
    /// - Bước B (#190): lưu hash PIN MD5 cấp tài khoản từ server vào
    ///   `settings["server_hidden_pin_md5"]` và gán (`pin_salt=''`,
    ///   `pin_hash=<md5>`) cho hội thoại ẩn chưa có PIN cục bộ; khi PIN server
    ///   thay đổi thì gán lại cho toàn bộ hội thoại ẩn. Nhờ
    ///   `vault::verify_pin_hash("", md5, pin)` nên lần nhập đúng PIN đầu tiên
    ///   sẽ tự nâng cấp dòng đó lên Argon2id.
    pub fn sync_hidden_flags(&self, hidden_ids: &[String], server_pin_md5: Option<&str>) {
        let mut clean_ids: Vec<String> = Vec::with_capacity(hidden_ids.len());
        let mut seen = std::collections::HashSet::new();
        for raw in hidden_ids {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed == "0" {
                continue;
            }
            let stripped = trimmed
                .strip_prefix('u')
                .or_else(|| trimmed.strip_prefix('g'))
                .filter(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
                .unwrap_or(trimmed);
            if !stripped.is_empty() && stripped != "0" && seen.insert(stripped.to_string()) {
                clean_ids.push(stripped.to_string());
            }
        }
        let Ok(mut conn) = self.lock() else { return };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return;
        };
        let prev_server_pin: Option<String> = tx
            .query_row(
                "SELECT value FROM settings WHERE key = 'server_hidden_pin_md5'",
                [],
                |r| r.get(0),
            )
            .ok();
        let next_server_pin = Self::normalize_server_pin_md5(server_pin_md5);
        // Bước A: server là chân lý cho cờ hidden.
        let _ = tx.execute("UPDATE conversations SET hidden = 0 WHERE hidden != 0", []);
        if !clean_ids.is_empty() {
            let now = now_seconds();
            if let Ok(mut stmt) = tx.prepare_cached(
                "INSERT INTO conversations (id, hidden, updated_at) VALUES (?1, 1, ?2)
                 ON CONFLICT(id) DO UPDATE SET hidden = 1, updated_at = excluded.updated_at",
            ) {
                for id in &clean_ids {
                    let _ = stmt.execute(rusqlite::params![id, now]);
                }
            }
        }
        let _ = tx.execute(
            "UPDATE conversations SET pin_salt = '', pin_hash = ''
             WHERE hidden = 0 AND (COALESCE(pin_hash, '') != '' OR COALESCE(pin_salt, '') != '')",
            [],
        );
        if let Ok(json_str) = serde_json::to_string(&clean_ids) {
            let _ = tx.execute(
                "INSERT INTO settings (key, value) VALUES ('server_hidden_ids', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![json_str],
            );
        }
        // Bước B: PIN server cấp tài khoản cho các hội thoại đang ẩn.
        if let Some(ref new_md5) = next_server_pin {
            let _ = tx.execute(
                "INSERT INTO settings (key, value) VALUES ('server_hidden_pin_md5', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![new_md5],
            );
            let pin_changed = prev_server_pin.as_deref() != Some(new_md5.as_str());
            if pin_changed {
                let _ = tx.execute(
                    "UPDATE conversations SET pin_salt = '', pin_hash = ?1 WHERE hidden = 1",
                    rusqlite::params![new_md5],
                );
            } else {
                let _ = tx.execute(
                    "UPDATE conversations SET pin_salt = '', pin_hash = ?1
                     WHERE hidden = 1 AND COALESCE(pin_hash, '') = ''",
                    rusqlite::params![new_md5],
                );
            }
        }
        let _ = tx.commit();
    }

    /// Tên hiển thị đã lưu trong `conversations.name` cho `thread_id`,
    /// bỏ qua chuỗi rỗng hoặc ID thô (uid số thuần / globalId 32 ký tự).
    pub fn conversation_name(&self, thread_id: &str) -> Option<String> {
        let tid = thread_id.trim();
        if tid.is_empty() || tid == "0" {
            return None;
        }
        self.with_read(|conn| {
            let raw: String = conn
                .prepare_cached("SELECT COALESCE(name, '') FROM conversations WHERE id = ?1 LIMIT 1")
                .and_then(|mut st| st.query_row(rusqlite::params![tid], |r| r.get(0)))
                .ok()?;
            let name = raw.trim();
            if name.is_empty()
                || name == tid
                || (name.len() >= 6 && name.bytes().all(|b| b.is_ascii_digit()))
                || crate::chat::looks_like_global_id(name)
            {
                return None;
            }
            Some(name.to_string())
        })
        .ok()
        .flatten()
    }

    /// Đặt/xoá mật mã ẩn hội thoại (cục bộ). `pin = Some("1234")` → lưu
    /// salt CSPRNG 16B + Argon2id; `None`/rỗng → xoá (hội thoại ẩn mất khỏi search).
    pub fn set_conversation_pin(&self, id: &str, pin: Option<&str>) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let pin = pin.map(str::trim).filter(|p| !p.is_empty());
        let Ok(conn) = self.lock() else { return };
        let now = now_seconds();
        let _ = conn.execute(
            "INSERT INTO conversations (id, updated_at) VALUES (?1, ?2)
             ON CONFLICT(id) DO NOTHING",
            rusqlite::params![id, now],
        );
        let (salt, hash) = match pin {
            Some(p) => match crate::vault::hash_pin_argon2id(p) {
                Ok(pair) => pair,
                Err(_) => return,
            },
            None => (String::new(), String::new()),
        };
        let _ = conn.execute(
            "UPDATE conversations SET pin_salt = ?2, pin_hash = ?3, updated_at = ?4 WHERE id = ?1",
            rusqlite::params![id, salt, hash, now],
        );
    }

    /// `(salt, hash)` của mật mã hội thoại — None khi chưa đặt (đọc qua `read_conn`).
    pub fn conversation_pin(&self, id: &str) -> Option<(String, String)> {
        self.verify_conversation_pin_status(id).ok().flatten()
    }

    /// Tra cứu fail-closed trạng thái mật mã PIN của hội thoại (`[CRIT-05]`):
    /// - `Err(...)` nếu lỗi khoá hoặc lỗi truy vấn SQLite (caller PHẢI từ chối mở khoá!).
    /// - `Ok(Some((salt, hash)))` nếu hội thoại có đặt mã PIN.
    /// - `Ok(None)` nếu dòng không tồn tại hoặc không đặt mã PIN.
    pub fn verify_conversation_pin_status(
        &self,
        id: &str,
    ) -> Result<Option<(String, String)>, String> {
        let id = id.trim();
        if id.is_empty() {
            return Ok(None);
        }
        self.with_read(|conn| {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT COALESCE(pin_salt, ''), COALESCE(pin_hash, '') FROM conversations WHERE id = ?1",
                )
                .map_err(|e| format!("prepare conversation_pin: {e}"))?;
            match stmt.query_row(rusqlite::params![id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            }) {
                Ok((salt, hash)) => {
                    let salt_trimmed = salt.trim();
                    let hash_trimmed = hash.trim();
                    // [CRIT-05] fail-closed: cần hash không rỗng; salt rỗng chỉ
                    // hợp lệ khi hash là MD5 32-hex cấp tài khoản từ server
                    // (`sync_hidden_flags` Bước B, `pin_salt=''` + `pin_hash=<md5>`)
                    // để `vault::verify_pin_hash("", md5, pin)` xác thực được.
                    let has_salted_hash = !salt_trimmed.is_empty() && !hash_trimmed.is_empty();
                    let has_server_md5 = salt_trimmed.is_empty()
                        && hash_trimmed.len() == 32
                        && hash_trimmed.bytes().all(|b| b.is_ascii_hexdigit());
                    if has_salted_hash || has_server_md5 {
                        Ok(Some((salt, hash)))
                    } else {
                        Ok(None)
                    }
                }
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(format!("query conversation_pin: {e}")),
            }
        })?
    }

    /// Kiểm tra fail-closed xem hội thoại có đang bị ẩn (`COALESCE(hidden, 0) != 0`) hay không (`[CRIT-05]`).
    pub fn is_conversation_hidden(&self, id: &str) -> Result<bool, String> {
        let id = id.trim();
        if id.is_empty() {
            return Ok(false);
        }
        self.with_read(|conn| {
            let mut stmt = conn
                .prepare_cached("SELECT COALESCE(hidden, 0) != 0 FROM conversations WHERE id = ?1")
                .map_err(|e| format!("prepare is_conversation_hidden: {e}"))?;
            match stmt.query_row(rusqlite::params![id], |r| r.get::<_, bool>(0)) {
                Ok(hidden) => Ok(hidden),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
                Err(e) => Err(format!("query is_conversation_hidden: {e}")),
            }
        })?
    }

    /// Danh sách id hội thoại đã đặt mật mã (đưa vào `Thread.pin_protected`).
    pub fn conversation_pin_ids(&self) -> Vec<String> {
        self.with_read(|conn| {
            let Ok(mut stmt) =
                conn.prepare_cached("SELECT id FROM conversations WHERE pin_hash != ''")
            else {
                return Vec::new();
            };
            stmt.query_map([], |r| r.get::<_, String>(0))
                .map(|rows| rows.filter_map(Result::ok).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
    }

    /// Mở hội thoại = người dùng đã xem mọi tin hiện có ở máy này: đặt
    /// `unread = 0` và đẩy mốc đọc (`last_seen_ts`/`last_seen_msg_id`) tới tin
    /// cuối đã biết. Gọi khi mở/focus thread hoặc khi `mark_seen` thành công.
    pub fn mark_thread_read(&self, id: &str) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let Ok(conn) = self.lock() else { return };
        let now = now_seconds();
        let now_ms = now * 1000;
        // Dòng có thể chưa tồn tại (mở thread chưa từng sync/preload).
        let _ = conn.execute(
            "INSERT INTO conversations (id, updated_at) VALUES (?1, ?2)
             ON CONFLICT(id) DO NOTHING",
            rusqlite::params![id, now],
        );
        // Nếu thread chưa có `last_ts` (vd. nhóm mới đồng bộ), vẫn gắn `last_seen_ts = now_ms`
        // để `locally_read` không bị kẹt false vĩnh viễn.
        let _ = conn.execute(
            "UPDATE conversations SET
                unread = 0,
                last_seen_ts = MAX(COALESCE(last_seen_ts, 0), CASE WHEN last_ts > 0 THEN last_ts ELSE ?3 END),
                last_seen_msg_id = CASE WHEN trim(last_msg_id) != ''
                                        THEN last_msg_id ELSE last_seen_msg_id END,
                updated_at = ?2
             WHERE id = ?1",
            rusqlite::params![id, now, now_ms],
        );
    }

    /// Đánh dấu hội thoại là chưa đọc thủ công: đặt `unread = MAX(unread, 1)` và xoá mốc đọc
    /// `last_seen_ts = 0` để `resolve_unread` và `threads_local_instant` giữ trạng thái chưa đọc.
    pub fn mark_thread_unread(&self, id: &str) {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return;
        }
        let Ok(conn) = self.lock() else { return };
        let now = now_seconds();
        let _ = conn.execute(
            "INSERT INTO conversations (id, updated_at) VALUES (?1, ?2)
             ON CONFLICT(id) DO NOTHING",
            rusqlite::params![id, now],
        );
        let _ = conn.execute(
            "UPDATE conversations SET
                unread = CASE WHEN COALESCE(unread, 0) > 0 THEN unread ELSE 1 END,
                last_seen_ts = 0,
                updated_at = ?2
             WHERE id = ?1",
            rusqlite::params![id, now],
        );
    }

    /// Đánh dấu hội thoại đã đọc khi tin nhắn của chính mình (`mine == true`) đến qua WS,
    /// NHƯNG chỉ xoá `unread` khi `msg_ts >= last_ts` (tức là tin mới nhất của hội thoại).
    /// Nếu là tin cũ bị replay lại từ hàng đợi WS `cmd 510/511` (`msg_ts < last_ts`), chỉ
    /// tịnh tiến `last_seen_ts` tới `msg_ts` mà không xoá badge chưa đọc của tin mới hơn.
    pub fn mark_thread_read_if_latest(&self, id: &str, msg_ts: i64) -> bool {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return false;
        }
        let Ok(conn) = self.lock() else { return false };
        let now = now_seconds();
        let now_ms = now * 1000;
        let existing_last_ts: Option<i64> = conn
            .prepare_cached("SELECT COALESCE(last_ts, 0) FROM conversations WHERE id = ?1")
            .and_then(|mut st| st.query_row(rusqlite::params![id], |r| r.get::<_, i64>(0)))
            .ok();
        if let Some(last_ts) = existing_last_ts {
            if msg_ts > 0 && last_ts > msg_ts {
                let _ = conn.execute(
                    "UPDATE conversations SET
                        last_seen_ts = MAX(COALESCE(last_seen_ts, 0), ?2),
                        updated_at = ?3
                     WHERE id = ?1",
                    rusqlite::params![id, msg_ts, now],
                );
                return false;
            }
        }
        let _ = conn.execute(
            "INSERT INTO conversations (id, updated_at) VALUES (?1, ?2)
             ON CONFLICT(id) DO NOTHING",
            rusqlite::params![id, now],
        );
        let eff_ts = if msg_ts > 0 { msg_ts } else { now_ms };
        let _ = conn.execute(
            "UPDATE conversations SET
                unread = 0,
                last_seen_ts = MAX(COALESCE(last_seen_ts, 0), CASE WHEN last_ts > 0 THEN last_ts ELSE ?3 END),
                last_seen_msg_id = CASE WHEN trim(last_msg_id) != ''
                                        THEN last_msg_id ELSE last_seen_msg_id END,
                updated_at = ?2
             WHERE id = ?1",
            rusqlite::params![id, now, eff_ts],
        );
        true
    }

    /// Áp dụng mốc đã đọc từ server (`clearUnreads[]` trong WS `cmd 504/524` hoặc `510/511`).
    /// Trả `true` khi mốc đọc bao phủ tới tin mới nhất hiện có (đã xoá `unread = 0` và UI
    /// nên phát `clear_unread`); trả `false` khi mốc `last_msg_id` cũ hơn tin mới nhất trong
    /// hội thoại (không xoá badge chưa đọc của các tin đến sau mốc đó).
    pub fn apply_read_watermark(&self, id: &str, last_msg_id: &str) -> bool {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            return false;
        }
        let wm_id = last_msg_id.trim();
        let wm_num = wm_id.parse::<i64>().ok().filter(|&n| n > 0).unwrap_or(0);
        let Ok(conn) = self.lock() else { return false };
        let now = now_seconds();
        let now_ms = now * 1000;

        let wm_ts: Option<i64> = if !wm_id.is_empty() && wm_id != "0" {
            conn.prepare_cached(
                "SELECT ts FROM messages WHERE msg_id = ?1 AND thread_id = ?2 LIMIT 1",
            )
            .and_then(|mut st| st.query_row(rusqlite::params![wm_id, id], |r| r.get::<_, i64>(0)))
            .ok()
        } else {
            None
        };

        let existing: Option<(i64, String)> = conn
            .prepare_cached(
                "SELECT COALESCE(last_ts, 0), COALESCE(last_msg_id, '')
                 FROM conversations WHERE id = ?1",
            )
            .and_then(|mut st| {
                st.query_row(rusqlite::params![id], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })
            })
            .ok();

        if let Some((last_ts, last_mid_db)) = existing {
            let last_num = last_mid_db
                .trim()
                .parse::<i64>()
                .ok()
                .filter(|&n| n > 0)
                .unwrap_or(0);
            let stale_by_id = wm_num > 0 && last_num > 0 && wm_num < last_num;
            let stale_by_ts = wm_ts.is_some_and(|t| last_ts > 0 && t < last_ts);
            if stale_by_id || stale_by_ts {
                if let Some(t) = wm_ts.filter(|&t| t > 0) {
                    let _ = conn.execute(
                        "UPDATE conversations SET
                            last_seen_ts = MAX(COALESCE(last_seen_ts, 0), ?2),
                            updated_at = ?3
                         WHERE id = ?1",
                        rusqlite::params![id, t, now],
                    );
                }
                return false;
            }
        } else {
            let _ = conn.execute(
                "INSERT INTO conversations (id, updated_at) VALUES (?1, ?2)
                 ON CONFLICT(id) DO NOTHING",
                rusqlite::params![id, now],
            );
        }

        let fallback_ts = wm_ts.filter(|&t| t > 0).unwrap_or(now_ms);
        let _ = conn.execute(
            "UPDATE conversations SET
                unread = 0,
                last_seen_ts = MAX(COALESCE(last_seen_ts, 0), CASE WHEN last_ts > 0 THEN last_ts ELSE ?3 END),
                last_seen_msg_id = CASE
                    WHEN trim(?4) != '' AND trim(?4) != '0' THEN ?4
                    WHEN trim(last_msg_id) != '' THEN last_msg_id
                    ELSE last_seen_msg_id
                END,
                updated_at = ?2
             WHERE id = ?1",
            rusqlite::params![id, now, fallback_ts, wm_id],
        );
        true
    }

    /// Thông tin tin nhắn gần nhất để đóng gói `msgInfos` gửi `/api/message|group/seenv2`
    /// & `deliveredv2` chuẩn Zalo: `(msg_id, cli_msg_id, sender, msg_type, ts)`.
    /// Tra ngược `uid` số từ tên hiển thị trong `user_names` (hỗ trợ `mark_seen` nhóm khi
    /// cột `messages.sender` đã được giải mã sang tên người thay vì uid số).
    pub fn find_uid_by_name(&self, display_name: &str) -> Option<String> {
        let trimmed = display_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.with_read(|conn| {
            conn.prepare_cached(
                "SELECT uid FROM user_names
                 WHERE name = ?1 AND length(uid) >= 5 AND uid NOT GLOB '*[^0-9]*'
                 LIMIT 1",
            )
            .and_then(|mut st| st.query_row(rusqlite::params![trimmed], |r| r.get::<_, String>(0)))
            .ok()
        })
        .ok()
        .flatten()
    }

    /// Ưu tiên tin `them` mới nhất có `msg_id`, fallback tin mới nhất bất kỳ có `msg_id`,
    /// rồi fallback `conversations.last_msg_id` (ưu tiên `sender_uid` nếu đã có).
    pub fn latest_seen_info(&self, thread_id: &str) -> Option<(String, String, String, String, i64)> {
        self.with_read(|conn| {
            let row = conn
                .prepare_cached(
                    "SELECT COALESCE(msg_id,''), COALESCE(cli_msg_id,''),
                            CASE WHEN COALESCE(sender_uid,'') != '' THEN sender_uid ELSE COALESCE(sender,'') END,
                            COALESCE(msg_type,'webchat'), ts
                     FROM messages
                     WHERE thread_id = ?1 AND direction = 'them' AND trim(COALESCE(msg_id,'')) != ''
                     ORDER BY ts DESC, id DESC LIMIT 1",
                )
                .and_then(|mut st| {
                    st.query_row(rusqlite::params![thread_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    })
                })
                .ok();
            if row.is_some() {
                return row;
            }
            let any_row = conn
                .prepare_cached(
                    "SELECT COALESCE(msg_id,''), COALESCE(cli_msg_id,''),
                            CASE WHEN COALESCE(sender_uid,'') != '' THEN sender_uid ELSE COALESCE(sender,'') END,
                            COALESCE(msg_type,'webchat'), ts
                     FROM messages
                     WHERE thread_id = ?1 AND trim(COALESCE(msg_id,'')) != ''
                     ORDER BY ts DESC, id DESC LIMIT 1",
                )
                .and_then(|mut st| {
                    st.query_row(rusqlite::params![thread_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    })
                })
                .ok();
            if any_row.is_some() {
                return any_row;
            }
            conn.prepare_cached(
                "SELECT COALESCE(last_msg_id,''), COALESCE(last_cli_msg_id,''), '', COALESCE(last_msg_type,'webchat'), last_ts
                 FROM conversations
                 WHERE id = ?1 AND trim(COALESCE(last_msg_id,'')) != ''",
            )
            .and_then(|mut st| {
                st.query_row(rusqlite::params![thread_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })
            })
            .ok()
        })
        .ok()
        .flatten()
    }

    /// Tin mới đến khi thread không mở: tăng bộ đếm chưa đọc cục bộ — chỉ khi
    /// tin nằm sau mốc đọc (`ts > last_seen_ts`), nên batch sync lịch sử cũ
    /// không làm phình số đếm. Trả `true` nếu đã tăng.
    pub fn bump_unread(&self, id: &str, ts: i64) -> bool {
        let id = id.trim();
        if id.is_empty() || id == "0" || ts <= 0 {
            return false;
        }
        let Ok(conn) = self.lock() else { return false };
        let now = now_seconds();
        let _ = conn.execute(
            "INSERT INTO conversations (id, updated_at) VALUES (?1, ?2)
             ON CONFLICT(id) DO NOTHING",
            rusqlite::params![id, now],
        );
        conn.execute(
            "UPDATE conversations SET unread = unread + 1, updated_at = ?3
             WHERE id = ?1 AND ?2 > COALESCE(last_seen_ts, 0)",
            rusqlite::params![id, ts, now],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// ts của một tin theo `msg_id` (globalMsgId) trong thread — để quy đổi
    /// mốc đọc server (`clearUnreads[].lastMsgId`) sang mốc thời gian so với
    /// cache local.
    pub fn msg_ts_by_id(&self, thread_id: &str, msg_id: &str) -> Option<i64> {
        if thread_id.is_empty() || msg_id.is_empty() {
            return None;
        }
        self.with_read(|conn| {
            conn.prepare_cached("SELECT ts FROM messages WHERE msg_id=?1 AND thread_id=?2 LIMIT 1")
                .and_then(|mut st| {
                    st.query_row(rusqlite::params![msg_id, thread_id], |r| r.get::<_, i64>(0))
                })
                .ok()
        })
        .ok()
        .flatten()
    }

    /// Số tin chưa đọc của thread tính từ cache local: tin `them` (không phải
    /// notice xoá) có `ts > since_ts`. Giới hạn 500 tin gần nhất để truy vấn
    /// có chặn trên.
    pub fn count_unread_after(&self, thread_id: &str, since_ts: i64) -> i64 {
        if thread_id.is_empty() {
            return 0;
        }
        let ram_deleted = self
            .deleted_ids
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        self.with_read(|conn| {
            let mut deleted = deleted_msg_ids_from_conn(conn, thread_id);
            for k in ram_deleted {
                deleted.insert(k);
            }
            let Ok(mut stmt) = conn.prepare_cached(
                "SELECT msg_type, msg_id, cli_msg_id FROM messages
                 WHERE thread_id=?1 AND direction='them' AND ts > ?2
                 ORDER BY ts DESC LIMIT 500",
            ) else {
                return 0;
            };
            let Ok(rows) = stmt.query_map(rusqlite::params![thread_id, since_ts], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                ))
            }) else {
                return 0;
            };
            rows.flatten()
                .filter(|(mt, mid, cid)| !is_deletion_notice(mt) && !is_deleted(&deleted, mid, cid))
                .count() as i64
        })
        .unwrap_or(0)
    }

    /// Toàn bộ registry hội thoại đã lưu (đọc trên `read_conn`).
    pub fn conversations(&self) -> Vec<ConversationRow> {
        self.with_read(|conn| {
            let Ok(mut stmt) = conn.prepare_cached(
                "SELECT id, name, avatar, conv_type, hidden, muted, pinned, unread,
                        last_ts, last_msg_id, last_cli_msg_id, last_text, last_msg_type, updated_at,
                        COALESCE(last_seen_ts, 0), COALESCE(last_seen_msg_id, ''),
                        COALESCE(member_count, 0), COALESCE(member_avatars, '')
                 FROM conversations ORDER BY last_ts DESC, id ASC",
            ) else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map([], |r| {
                let member_avatars_raw: String = r.get(17)?;
                let member_avatars: Vec<String> =
                    serde_json::from_str::<Vec<String>>(&member_avatars_raw)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty() && !s.ends_with("/default"))
                        .take(4)
                        .collect();
                Ok(ConversationRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    avatar: r.get(2)?,
                    conv_type: r.get(3)?,
                    hidden: r.get::<_, i64>(4)? != 0,
                    muted: r.get::<_, i64>(5)? != 0,
                    pinned: r.get::<_, i64>(6)? != 0,
                    unread: r.get(7)?,
                    last_ts: r.get(8)?,
                    last_msg_id: r.get(9)?,
                    last_cli_msg_id: r.get(10)?,
                    last_text: r.get(11)?,
                    last_msg_type: r.get(12)?,
                    updated_at: r.get(13)?,
                    last_seen_ts: r.get(14)?,
                    last_seen_msg_id: r.get(15)?,
                    member_count: r.get(16)?,
                    member_avatars,
                })
            }) else {
                return Vec::new();
            };
            rows.flatten().collect()
        })
        .unwrap_or_default()
    }

    /// Di trú tin đã lưu dưới `globalId` sang `uid` số (thread UI/DB dùng uid),
    /// đồng thời đổi `sender_uid` + tên người gửi, gán lại tin của chính mình, gộp đủ
    /// `conv_type`/`pinned`/`muted`/`last_msg_id` và cập nhật `local_files` & `conv_msg_status` (`[HIGH-05]`, `[MED-04]`).
    pub fn migrate_global_ids(&self, pairs: &[(String, String, String)], me_global: &str) {
        let Ok(mut conn) = self.lock() else { return };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) else {
            return;
        };
        let mut moved_msgs = 0usize;
        {
            let mut upd_tid = tx
                .prepare_cached("UPDATE messages SET thread_id=?1 WHERE thread_id=?2")
                .ok();
            let mut upd_sender_uid = tx
                .prepare_cached(
                    "UPDATE messages SET sender_uid=?1
                     WHERE sender_uid=?2 OR (sender_uid='' AND sender=?2)",
                )
                .ok();
            let mut upd_sender = tx
                .prepare_cached(
                    "UPDATE messages SET sender=?1 WHERE sender=?2 AND direction='them'",
                )
                .ok();
            let mut upd_lf_tid = tx
                .prepare_cached("UPDATE local_files SET thread_id=?1 WHERE thread_id=?2")
                .ok();
            let mut merge_msg_status = tx
                .prepare_cached(
                    "INSERT INTO conv_msg_status (thread_id, uid, seen_msg_id, deliver_msg_id, updated_ts)
                     SELECT ?1, uid, seen_msg_id, deliver_msg_id, updated_ts
                     FROM conv_msg_status WHERE thread_id = ?2
                     ON CONFLICT(thread_id, uid) DO UPDATE SET
                         seen_msg_id = MAX(conv_msg_status.seen_msg_id, excluded.seen_msg_id),
                         deliver_msg_id = MAX(conv_msg_status.deliver_msg_id, excluded.deliver_msg_id),
                         updated_ts = MAX(conv_msg_status.updated_ts, excluded.updated_ts)",
                )
                .ok();
            let mut del_msg_status = tx
                .prepare_cached("DELETE FROM conv_msg_status WHERE thread_id = ?1")
                .ok();
            let mut chk_conv = tx
                .prepare_cached("SELECT 1 FROM conversations WHERE id=?1 LIMIT 1")
                .ok();
            let mut upd_conv_id = tx
                .prepare_cached("UPDATE conversations SET id=?1 WHERE id=?2")
                .ok();
            let mut merge_conv = tx
                .prepare_cached(
                    "UPDATE conversations SET
                        name = CASE WHEN trim(name)='' THEN
                            COALESCE((SELECT name FROM conversations g WHERE g.id=?2), name)
                            ELSE name END,
                        avatar = CASE WHEN trim(avatar)='' THEN
                            COALESCE((SELECT avatar FROM conversations g WHERE g.id=?2), avatar)
                            ELSE avatar END,
                        conv_type = CASE WHEN conv_type='unknown' OR trim(conv_type)='' THEN
                            COALESCE((SELECT conv_type FROM conversations g WHERE g.id=?2), conv_type)
                            ELSE conv_type END,
                        last_text = CASE WHEN
                            COALESCE((SELECT last_ts FROM conversations g WHERE g.id=?2), 0) >= last_ts
                            AND trim(COALESCE((SELECT last_text FROM conversations g WHERE g.id=?2), '')) != '' THEN
                            COALESCE((SELECT last_text FROM conversations g WHERE g.id=?2), last_text)
                            ELSE last_text END,
                        last_msg_type = CASE WHEN
                            COALESCE((SELECT last_ts FROM conversations g WHERE g.id=?2), 0) >= last_ts
                            AND trim(COALESCE((SELECT last_msg_type FROM conversations g WHERE g.id=?2), '')) != '' THEN
                            COALESCE((SELECT last_msg_type FROM conversations g WHERE g.id=?2), last_msg_type)
                            ELSE last_msg_type END,
                        last_msg_id = CASE WHEN
                            (COALESCE((SELECT last_ts FROM conversations g WHERE g.id=?2), 0) >= last_ts
                             AND trim(COALESCE((SELECT last_msg_id FROM conversations g WHERE g.id=?2), '')) != '')
                            OR trim(last_msg_id) = '' THEN
                            COALESCE(NULLIF(trim((SELECT last_msg_id FROM conversations g WHERE g.id=?2)), ''), last_msg_id)
                            ELSE last_msg_id END,
                        last_cli_msg_id = CASE WHEN
                            (COALESCE((SELECT last_ts FROM conversations g WHERE g.id=?2), 0) >= last_ts
                             AND trim(COALESCE((SELECT last_cli_msg_id FROM conversations g WHERE g.id=?2), '')) != '')
                            OR trim(last_cli_msg_id) = '' THEN
                            COALESCE(NULLIF(trim((SELECT last_cli_msg_id FROM conversations g WHERE g.id=?2)), ''), last_cli_msg_id)
                            ELSE last_cli_msg_id END,
                        last_ts = MAX(last_ts,
                            COALESCE((SELECT last_ts FROM conversations g WHERE g.id=?2), 0)),
                        hidden = MAX(hidden,
                            COALESCE((SELECT hidden FROM conversations g WHERE g.id=?2), 0)),
                        pinned = MAX(pinned,
                            COALESCE((SELECT pinned FROM conversations g WHERE g.id=?2), 0)),
                        muted = MAX(muted,
                            COALESCE((SELECT muted FROM conversations g WHERE g.id=?2), 0))
                     WHERE id = ?1",
                )
                .ok();
            let mut del_conv = tx
                .prepare_cached("DELETE FROM conversations WHERE id=?1")
                .ok();

            for (gid, uid, name) in pairs {
                let gid = gid.trim();
                let uid = uid.trim();
                if gid.is_empty() {
                    continue;
                }
                if !uid.is_empty() {
                    if let Some(ref mut st) = upd_tid {
                        if let Ok(n) = st.execute(rusqlite::params![uid, gid]) {
                            moved_msgs += n;
                        }
                    }
                    if let Some(ref mut st) = upd_sender_uid {
                        let _ = st.execute(rusqlite::params![uid, gid]);
                    }
                }
                if !name.trim().is_empty() {
                    if let Some(ref mut st) = upd_sender {
                        let _ = st.execute(rusqlite::params![name.trim(), gid]);
                    }
                } else if !uid.is_empty() {
                    if let Some(ref mut st) = upd_sender {
                        let _ = st.execute(rusqlite::params![uid, gid]);
                    }
                }
                // Di trú bảng phụ thuộc `thread_id` và registry `conversations`.
                if !uid.is_empty() && uid != gid {
                    if let Some(ref mut st) = upd_lf_tid {
                        let _ = st.execute(rusqlite::params![uid, gid]);
                    }
                    if let Some(ref mut st) = merge_msg_status {
                        let _ = st.execute(rusqlite::params![uid, gid]);
                    }
                    if let Some(ref mut st) = del_msg_status {
                        let _ = st.execute(rusqlite::params![gid]);
                    }
                    let has_gid = chk_conv
                        .as_mut()
                        .and_then(|s| s.query_row(rusqlite::params![gid], |_| Ok(())).ok())
                        .is_some();
                    if has_gid {
                        let has_uid = chk_conv
                            .as_mut()
                            .and_then(|s| s.query_row(rusqlite::params![uid], |_| Ok(())).ok())
                            .is_some();
                        if !has_uid {
                            if let Some(ref mut st) = upd_conv_id {
                                let _ = st.execute(rusqlite::params![uid, gid]);
                            }
                        } else {
                            if let Some(ref mut st) = merge_conv {
                                let _ = st.execute(rusqlite::params![uid, gid]);
                            }
                            if let Some(ref mut st) = del_conv {
                                let _ = st.execute(rusqlite::params![gid]);
                            }
                        }
                    }
                }
            }
        }
        if !me_global.is_empty() {
            let me_uid_mapped = pairs
                .iter()
                .find(|(gid, _, _)| gid.trim() == me_global.trim())
                .map(|(_, uid, _)| uid.trim())
                .filter(|u| !u.is_empty())
                .unwrap_or("");
            let _ = tx.execute(
                "UPDATE messages SET direction='me', sender='', sender_uid=?2
                 WHERE sender=?1 OR sender_uid=?1",
                rusqlite::params![me_global, me_uid_mapped],
            );
            let _ = tx.execute(
                "UPDATE conversations SET conv_type='cloud' WHERE id=?1",
                rusqlite::params![me_global],
            );
            if !me_uid_mapped.is_empty() {
                let _ = tx.execute(
                    "UPDATE conversations SET conv_type='cloud' WHERE id=?1",
                    rusqlite::params![me_uid_mapped],
                );
            }
        }
        let _ = tx.commit();
        if moved_msgs > 0 {
            cleanup_duplicate_messages(&conn);
        }
    }

    /// Xoá toàn bộ tin nhắn, giữ đăng nhập/settings. Registry hội thoại giữ
    /// danh tính + cờ (ẩn/ghim/tắt tiếng) nhưng xoá preview vì tin đã bay.
    pub fn wipe_messages(&self) -> Result<(), String> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM messages", [])
            .map_err(|e| e.to_string())?;
        let _ = conn.execute("INSERT INTO messages_fts(messages_fts) VALUES('delete-all')", []);
        let _ = conn.execute("DELETE FROM sqlite_sequence WHERE name='messages'", []);
        let _ = conn.execute(
            "UPDATE conversations SET last_text='', last_msg_type='', last_msg_id='',
                last_cli_msg_id='', last_ts=0, unread=0",
            [],
        );
        let _ = conn.execute("VACUUM", []);
        if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
            tg.clear();
        }
        Ok(())
    }

    /// Xoá sạch toàn bộ dữ liệu theo tài khoản (logout-wipe `[HIGH-08]`):
    /// bao gồm `messages`, `messages_fts`, `settings`, `conversations`, `conv_msg_status`,
    /// `user_names`, `local_todos`, `sync_watermarks`, `reaction_actions`, `local_files`,
    /// `deleted_tombstones` và hai tập cache RAM `deleted_ids` / `trashed_or_hidden_ids`.
    pub fn wipe_all(&self) -> Result<(), String> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM messages", [])
            .map_err(|e| e.to_string())?;
        let _ = conn.execute("INSERT INTO messages_fts(messages_fts) VALUES('delete-all')", []);
        conn.execute("DELETE FROM settings", [])
            .map_err(|e| e.to_string())?;
        let _ = conn.execute("DELETE FROM conversations", []);
        let _ = conn.execute("DELETE FROM conv_msg_status", []);
        let _ = conn.execute("DELETE FROM user_names", []);
        let _ = conn.execute("DELETE FROM local_todos", []);
        let _ = conn.execute("DELETE FROM sync_watermarks", []);
        let _ = conn.execute("DELETE FROM reaction_actions", []);
        let _ = conn.execute("DELETE FROM local_files", []);
        let _ = conn.execute("DELETE FROM deleted_tombstones", []);
        let _ = conn.execute("DELETE FROM sqlite_sequence WHERE name='messages'", []);
        let _ = conn.execute("VACUUM", []);
        if let Ok(mut dg) = self.deleted_ids.lock() {
            dg.clear();
        }
        if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
            tg.clear();
        }
        Ok(())
    }

    /// Gộp đơn điệu watermark `seen_msg_id` / `deliver_msg_id` của 1 người nhận trong hội thoại.
    pub fn upsert_msg_status(
        &self,
        thread_id: &str,
        uid: &str,
        seen_msg_id: i64,
        deliver_msg_id: i64,
        updated_ts: i64,
    ) {
        let tid = thread_id.trim();
        let uid = uid.trim();
        if tid.is_empty() || uid.is_empty() || uid == "0" || (seen_msg_id <= 0 && deliver_msg_id <= 0) {
            return;
        }
        let deliver_eff = deliver_msg_id.max(seen_msg_id);
        let Ok(conn) = self.lock() else {
            return;
        };
        let _ = conn.execute(
            "INSERT INTO conv_msg_status (thread_id, uid, seen_msg_id, deliver_msg_id, updated_ts)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(thread_id, uid) DO UPDATE SET
               seen_msg_id = MAX(seen_msg_id, excluded.seen_msg_id),
               deliver_msg_id = MAX(deliver_msg_id, excluded.deliver_msg_id),
               updated_ts = CASE
                 WHEN excluded.seen_msg_id > seen_msg_id OR excluded.deliver_msg_id > deliver_msg_id
                 THEN MAX(updated_ts, excluded.updated_ts)
                 ELSE updated_ts
               END",
            rusqlite::params![tid, uid, seen_msg_id.max(0), deliver_eff.max(0), updated_ts.max(0)],
        );
    }

    /// `msg_id` toàn cục lớn nhất của tin nhắn **của mình** trong hội thoại có `ts <= mốc cho trước`.
    /// Receipt delivered/seen dạng chỉ có `ts` (không kèm msgId — #151) được quy đổi qua mốc này
    /// để ghi watermark bền vào `conv_msg_status` thay vì chỉ cập nhật RAM tức thời.
    pub fn max_own_msg_id_at_or_before(&self, thread_id: &str, ts: i64) -> i64 {
        if thread_id.trim().is_empty() || ts <= 0 {
            return 0;
        }
        self.with_read(|conn| {
            conn.query_row(
                "SELECT COALESCE(MAX(CAST(msg_id AS INTEGER)), 0) FROM messages
                 WHERE thread_id = ?1 AND direction = 'me' AND ts <= ?2
                   AND msg_id IS NOT NULL AND msg_id != '' AND msg_id != '0'",
                rusqlite::params![thread_id.trim(), ts],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
        })
        .unwrap_or(0)
    }

    /// Danh sách watermark `(uid, seen_msg_id, deliver_msg_id, updated_ts)` đã lưu của hội thoại.
    pub fn list_msg_status(&self, thread_id: &str) -> Vec<(String, i64, i64, i64)> {
        self.with_read(|conn| {
            let Ok(mut stmt) = conn.prepare_cached(
                "SELECT uid, seen_msg_id, deliver_msg_id, updated_ts
                 FROM conv_msg_status WHERE thread_id = ?1
                 ORDER BY seen_msg_id DESC, deliver_msg_id DESC",
            ) else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map(rusqlite::params![thread_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            }) else {
                return Vec::new();
            };
            rows.flatten().collect()
        })
        .unwrap_or_default()
    }

    /// Tra cứu `(name, avatar)` đã cache cục bộ cho 1 UID từ `conversations` + `user_names`.
    pub fn lookup_user_meta(&self, uid: &str) -> (String, String) {
        self.with_read(|conn| {
            let (mut name, avatar): (String, String) = conn
                .prepare_cached(
                    "SELECT COALESCE(name,''), COALESCE(avatar,'') FROM conversations WHERE id = ?1",
                )
                .and_then(|mut st| st.query_row(rusqlite::params![uid], |r| Ok((r.get(0)?, r.get(1)?))))
                .unwrap_or_default();
            if name.trim().is_empty() {
                if let Ok(n) = conn
                    .prepare_cached("SELECT name FROM user_names WHERE uid = ?1")
                    .and_then(|mut st| st.query_row(rusqlite::params![uid], |r| r.get::<_, String>(0)))
                {
                    if !n.trim().is_empty() {
                        name = n;
                    }
                }
            }
            (name, avatar)
        })
        .unwrap_or_default()
    }

    // -----------------------------------------------------------------------
    // Todo cục bộ (fallback khi board-wpa trả -69 trên tài khoản task.chat.zalo.me)
    // -----------------------------------------------------------------------

    pub fn todo_list_local(&self) -> Vec<Value> {
        self.with_read(|conn| {
            let Ok(mut stmt) = conn.prepare_cached(
                "SELECT id, content, done, thread_id, due_ms, created_at
                 FROM local_todos ORDER BY done ASC, created_at DESC LIMIT 100",
            ) else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map([], |r| {
                let done = r.get::<_, i64>(2)? != 0;
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "content": r.get::<_, String>(1)?,
                    "status": if done { 2 } else { 0 },
                    "done": done,
                    "threadId": r.get::<_, String>(3)?,
                    "dueDate": r.get::<_, i64>(4)?,
                    "createdTime": r.get::<_, i64>(5)?,
                    "local": true,
                }))
            }) else {
                return Vec::new();
            };
            rows.flatten().collect()
        })
        .unwrap_or_default()
    }

    /// Quét các thẻ nhắc hẹn thật trong `messages` (`chat.ecard` có `action.open.reminder`)
    /// Ghi nhận một `reminderId` đã bị xoá để không bao giờ hồi sinh từ tin nhắn cũ trong SQLite.
    pub fn record_deleted_reminder(&self, reminder_id: &str) {
        let rid = reminder_id.trim();
        if rid.is_empty() {
            return;
        }
        let mut set: std::collections::HashSet<String> = self
            .setting("deleted_reminder_ids")
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        set.insert(rid.to_string());
        let mut list: Vec<String> = set.into_iter().collect();
        list.sort();
        if list.len() > 500 {
            list.drain(0..list.len() - 500);
        }
        if let Ok(js) = serde_json::to_string(&list) {
            self.set_setting("deleted_reminder_ids", &js);
        }
    }

    /// Cập nhật danh sách `reminderId` còn sống do server trả về cho 1 hội thoại,
    /// giúp lọc bỏ các nhắc hẹn đã bị xoá từ thiết bị khác khỏi danh sách việc/thông báo cục bộ.
    pub fn reconcile_live_reminders(&self, thread_id: &str, live_ids: &[String]) {
        let tid = thread_id.trim();
        if tid.is_empty() {
            return;
        }
        let mut map: std::collections::HashMap<String, Vec<String>> = self
            .setting("live_reminders_by_thread")
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let clean: Vec<String> = live_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        map.insert(tid.to_string(), clean);
        if let Ok(js) = serde_json::to_string(&map) {
            self.set_setting("live_reminders_by_thread", &js);
        }
    }

    /// trên 3.000 tin mới nhất qua `read_conn` + `idx_messages_ts` (< 8ms, lọc bỏ hội thoại ẩn PIN).
    pub fn todo_list_from_chat_reminders(&self) -> Vec<Value> {
        let deleted_rids: std::collections::HashSet<String> = self
            .setting("deleted_reminder_ids")
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        let live_by_thread: std::collections::HashMap<String, Vec<String>> = self
            .setting("live_reminders_by_thread")
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let raw_rows: Vec<(String, String, String, i64)> = self
            .with_read(|conn| {
                let Ok(mut stmt) = conn.prepare_cached(
                    "SELECT m.thread_id, m.text, m.content, m.ts
                     FROM (
                         SELECT thread_id, text, content, ts, msg_type, hidden, trashed
                         FROM messages
                         ORDER BY ts DESC
                         LIMIT 3000
                     ) m
                     LEFT JOIN conversations c ON c.id = m.thread_id
                     WHERE COALESCE(m.hidden, 0) = 0
                       AND COALESCE(m.trashed, 0) = 0
                       AND COALESCE(c.hidden, 0) = 0
                       AND ((m.msg_type = 'chat.ecard' AND m.content LIKE '%action.open.reminder%')
                         OR (m.msg_type = 'webchat' AND m.content LIKE '%create_reminder%'))
                     LIMIT 50",
                ) else {
                    return Vec::new();
                };
                let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                }) else {
                    return Vec::new();
                };
                rows.flatten().collect()
            })
            .unwrap_or_default();
        let mut seen = std::collections::HashSet::<String>::new();
        let mut out = Vec::new();
        for (tid, text, content, ts) in raw_rows {
            let root = serde_json::from_str::<Value>(&content).unwrap_or(Value::Null);
            let mut title = root
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let mut due_ms = 0i64;
            let mut rem_id = String::new();
            if let Some(params_raw) = root.get("params") {
                let p_val = match params_raw {
                    Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                    other => other.clone(),
                };
                if let Some(acts) = p_val.get("actions").and_then(Value::as_array) {
                    for a in acts {
                        if let Some(d_str) = a.get("data").and_then(Value::as_str) {
                            if let Ok(d_obj) = serde_json::from_str::<Value>(d_str) {
                                let inner = match d_obj.get("data") {
                                    Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                                    Some(v) => v.clone(),
                                    None => d_obj,
                                };
                                if let Some(rid) = inner.get("reminderId").and_then(|x| {
                                    x.as_str().map(str::to_string).or_else(|| x.as_i64().map(|n| n.to_string()))
                                }) {
                                    if !rid.is_empty() {
                                        rem_id = rid;
                                    }
                                }
                                if let Some(st) = inner.get("startTime").and_then(Value::as_i64) {
                                    due_ms = st;
                                }
                                if title.is_empty() {
                                    if let Some(t) = inner.pointer("/params/title").and_then(Value::as_str) {
                                        title = t.trim().to_string();
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if title.is_empty() {
                title = text.trim().to_string();
            }
            if title.is_empty() {
                continue;
            }
            if !rem_id.is_empty() {
                if deleted_rids.contains(&rem_id) {
                    continue;
                }
                if let Some(live) = live_by_thread.get(&tid) {
                    if !live.iter().any(|x| x == &rem_id) {
                        continue;
                    }
                }
            }
            let id = if !rem_id.is_empty() {
                format!("rem-{rem_id}")
            } else {
                format!("rem-{ts}")
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            out.push(serde_json::json!({
                "id": id,
                "content": title,
                "status": 0,
                "done": false,
                "threadId": tid,
                "dueDate": due_ms,
                "createdTime": ts,
                "kind": "reminder",
                "local": true,
            }));
        }
        out
    }

    pub fn todo_insert_local(&self, content: &str, due_ms: i64, thread_id: &str) -> Result<Value, String> {
        let conn = self.lock()?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let id = format!("local-{now}");
        conn.execute(
            "INSERT INTO local_todos (id, content, done, thread_id, due_ms, created_at)
             VALUES (?1, ?2, 0, ?3, ?4, ?5)",
            rusqlite::params![id, content.trim(), thread_id, due_ms, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(serde_json::json!({
            "id": id,
            "content": content.trim(),
            "status": 0,
            "done": false,
            "threadId": thread_id,
            "dueDate": due_ms,
            "createdTime": now,
            "local": true,
        }))
    }

    pub fn todo_toggle_local(&self, id: &str, done: bool) -> Result<(), String> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE local_todos SET done = ?1 WHERE id = ?2",
            rusqlite::params![if done { 1 } else { 0 }, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn todo_delete_local(&self, id: &str) -> Result<(), String> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM local_todos WHERE id = ?1", rusqlite::params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Tổng hợp các sự kiện thực tế từ lịch sử tin nhắn cục bộ để nạp vào màn Thông báo:
    /// - Nhắc hẹn (`chat.ecard` reminder / `create_reminder` / `local_todos`)
    /// - Cuộc gọi nhỡ & cuộc gọi gần đây (`chat.recommended` `recommened.calltime`)
    /// - Bình chọn nhóm (`group.poll`)
    /// - Kết bạn mới (`templateId=16321` / `new_friend`)
    /// - Tin nhắc tên (`@All` hoặc `@<my_name>`)
    pub fn recent_activity_events(&self, my_name: &str, limit: usize) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        let mut seen = std::collections::HashSet::<String>::new();
        let owner_uid_opt = self.current_owner_uid();
        let hidden_tids: std::collections::HashSet<String> = self
            .with_read(|conn| {
                conn.prepare_cached("SELECT id FROM conversations WHERE COALESCE(hidden, 0) != 0")
                    .ok()
                    .and_then(|mut st| {
                        st.query_map([], |r| r.get::<_, String>(0))
                            .ok()
                            .map(|rows| rows.flatten().collect())
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();

        // 1) Nhắc hẹn cục bộ & nhắc hẹn từ chat (ẩn tuyệt đối hội thoại khoá PIN `[CRIT-05]`).
        for rem in self
            .todo_list_local()
            .into_iter()
            .chain(self.todo_list_from_chat_reminders())
        {
            let tid = rem
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !tid.is_empty() && hidden_tids.contains(&tid) {
                continue;
            }
            let id = rem.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let title = rem
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if id.is_empty() || title.is_empty() || !seen.insert(format!("rem:{id}")) {
                continue;
            }
            let due = rem.get("dueDate").and_then(Value::as_i64).unwrap_or(0);
            let ts = rem
                .get("createdTime")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(due);
            let done = rem.get("done").and_then(Value::as_bool).unwrap_or(false);
            out.push(serde_json::json!({
                "id": id,
                "kind": "reminder",
                "thread_id": tid,
                "msg_id": "",
                "cli_id": "",
                "sender": "",
                "title": title,
                "body": if due > 0 { "Nhắc hẹn" } else { "Ghi chú nhắc việc" },
                "ts": ts,
                "due_ts": due,
                "missed": false,
                "done": done,
            }));
        }

        // 2) Quét nhanh trên `read_conn` (lọc `COALESCE(c.hidden, 0) = 0` và khớp cả `mentions[].uid` `[MED-05]`):
        let _ = self.with_read(|conn| {
            let my_uid = owner_uid_opt.clone().unwrap_or_else(|| {
                conn.prepare_cached("SELECT value FROM settings WHERE key = 'account_uid'")
                    .and_then(|mut st| st.query_row([], |r| r.get::<_, String>(0)))
                    .unwrap_or_default()
            });
            let me_low = my_name.trim().to_lowercase();
            let me_folded = fold_vi_diacritics(&me_low);
            if let Ok(mut stmt) = conn.prepare_cached(
                "SELECT m.thread_id, COALESCE(m.msg_id, ''), COALESCE(m.cli_msg_id, ''),
                        COALESCE(m.sender, ''), COALESCE(m.text, ''), m.ts, m.direction,
                        COALESCE(m.content, '')
                 FROM messages m
                 LEFT JOIN conversations c ON c.id = m.thread_id
                 WHERE instr(m.text, '@') > 0
                   AND COALESCE(m.trashed, 0) = 0
                   AND COALESCE(m.hidden, 0) = 0
                   AND COALESCE(c.hidden, 0) = 0
                 ORDER BY m.ts DESC
                 LIMIT 300",
            ) {
                if let Ok(rows) = stmt.query_map([], |r| {
                    let dir: String = r.get::<_, String>(6).unwrap_or_default();
                    let is_self = matches!(dir.as_str(), "me" | "out" | "self");
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                        is_self,
                        r.get::<_, String>(7)?,
                    ))
                }) {
                    for (tid, mid, cid, sender, text, ts, is_self, content) in rows.flatten() {
                        if is_self {
                            continue;
                        }
                        let low = text.to_lowercase();
                        let folded = fold_vi_diacritics(&low);
                        let mentioned = low.contains("@all")
                            || folded.contains("@tat ca")
                            || content_mentions_uid(&content, &my_uid)
                            || (!me_low.is_empty()
                                && (low.contains(&format!("@{me_low}"))
                                    || folded.contains(&format!("@{me_folded}"))));
                        if mentioned {
                            let key = format!("mention:{tid}:{ts}");
                            if !seen.insert(key.clone()) {
                                continue;
                            }
                            out.push(serde_json::json!({
                                "id": key,
                                "kind": "activity",
                                "thread_id": tid,
                                "msg_id": mid,
                                "cli_id": cid,
                                "sender": sender,
                                "title": "Đã nhắc đến bạn",
                                "body": text.trim().chars().take(120).collect::<String>(),
                                "ts": ts,
                                "due_ts": 0,
                                "missed": false,
                                "done": false,
                            }));
                        }
                    }
                }
            }

            if let Ok(mut stmt) = conn.prepare_cached(
                "SELECT m.thread_id, COALESCE(m.msg_id, ''), COALESCE(m.cli_msg_id, ''),
                        COALESCE(m.sender, ''), COALESCE(m.text, ''), COALESCE(m.msg_type, ''),
                        COALESCE(m.content, ''), m.ts, m.direction
                 FROM (
                     SELECT thread_id, msg_id, cli_msg_id, sender, text, msg_type, content, ts, direction, trashed, hidden
                     FROM messages
                     ORDER BY ts DESC
                     LIMIT 2500
                 ) m
                 LEFT JOIN conversations c ON c.id = m.thread_id
                 WHERE COALESCE(m.trashed, 0) = 0
                   AND COALESCE(m.hidden, 0) = 0
                   AND COALESCE(c.hidden, 0) = 0
                   AND m.msg_type IN ('chat.recommended', 'group.poll', 'chat.webcontent')",
            ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                let dir: String = r.get::<_, String>(8).unwrap_or_default();
                let is_self = matches!(dir.as_str(), "me" | "out" | "self");
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                    is_self,
                ))
            }) {
                for (tid, mid, cid, sender, text, mtype, content, ts, is_self) in rows.flatten() {
                    let low_c = content.to_ascii_lowercase();
                    let is_call_rec = mtype == "chat.recommended"
                        && (low_c.contains("recommened.calltime")
                            || low_c.contains("recommened.groupcall")
                            || low_c.contains("recommened.misscall")
                            || low_c.contains("recommened.calling")
                            || low_c.contains("recommened.receivecall"));
                    if is_call_rec {
                        let root = serde_json::from_str::<Value>(&content).unwrap_or(Value::Null);
                        let p = match root.get("params") {
                            Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                            Some(v) => v.clone(),
                            None => Value::Null,
                        };
                        let dur = p
                            .get("duration")
                            .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                            .unwrap_or(0);
                        let ctype = p
                            .get("callType")
                            .or_else(|| p.get("calltype"))
                            .or_else(|| p.get("type"))
                            .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                            .unwrap_or(0);
                        let is_group_call = low_c.contains("recommened.groupcall") || low_c.contains("group");
                        let is_video = matches!(ctype, 1 | 2 | 3 | 4 | 6) || low_c.contains("video");
                        let missed = low_c.contains("recommened.misscall")
                            || (dur <= 0 && !is_self && !is_group_call);
                        // Chỉ đẩy cuộc gọi NHỠ vào trung tâm Thông báo — các cuộc gọi đã nghe/tự gọi
                        // đã có lịch sử trong khung chat, tránh làm phình số lượng thông báo sau mỗi lần gọi.
                        if !missed {
                            continue;
                        }
                        let key = format!("call:{tid}:{ts}");
                        if !seen.insert(key.clone()) {
                            continue;
                        }
                        let title = if missed {
                            if is_video { "Cuộc gọi video nhỡ" } else { "Cuộc gọi thoại nhỡ" }
                        } else if is_group_call {
                            if is_video { "Cuộc gọi video nhóm" } else { "Cuộc gọi nhóm" }
                        } else if is_video {
                            "Cuộc gọi video"
                        } else {
                            "Cuộc gọi thoại"
                        };
                        let body = if dur > 0 {
                            let m = dur / 60;
                            let s = dur % 60;
                            if m > 0 { format!("Thời lượng {m}p {s:02}s") } else { format!("Thời lượng {s}s") }
                        } else if is_self {
                            "Đã huỷ / Không trả lời".to_string()
                        } else {
                            "Nhấn để mở hội thoại".to_string()
                        };
                        out.push(serde_json::json!({
                            "id": key,
                            "kind": "call",
                            "thread_id": tid,
                            "msg_id": mid,
                            "cli_id": cid,
                            "sender": sender,
                            "title": title,
                            "body": body,
                            "ts": ts,
                            "due_ts": 0,
                            "missed": missed,
                            "done": false,
                        }));
                    } else if mtype == "group.poll" {
                        let root = serde_json::from_str::<Value>(&content).unwrap_or(Value::Null);
                        let q = root
                            .get("question")
                            .or_else(|| root.pointer("/data/question"))
                            .and_then(Value::as_str)
                            .unwrap_or(text.trim())
                            .trim()
                            .to_string();
                        let pid = root
                            .get("poll_id")
                            .or_else(|| root.get("pollId"))
                            .and_then(|x| x.as_i64().map(|n| n.to_string()).or_else(|| x.as_str().map(str::to_string)))
                            .unwrap_or_else(|| ts.to_string());
                        let key = format!("poll:{tid}:{pid}");
                        if q.is_empty() || !seen.insert(key.clone()) {
                            continue;
                        }
                        out.push(serde_json::json!({
                            "id": key,
                            "kind": "activity",
                            "thread_id": tid,
                            "msg_id": mid,
                            "cli_id": cid,
                            "sender": sender,
                            "title": "Bình chọn nhóm",
                            "body": q,
                            "ts": ts,
                            "due_ts": 0,
                            "missed": false,
                            "done": false,
                        }));
                    } else if mtype == "chat.webcontent"
                        && (content.contains("templateId=16321")
                            || (content.contains("friend_uid")
                                && !crate::rich::text_looks_birthday(&text)
                                && !crate::rich::text_looks_birthday(&content)))
                    {
                        let key = format!("nf:{tid}:{ts}");
                        if !seen.insert(key.clone()) {
                            continue;
                        }
                        let body = if text.trim().is_empty() {
                            "Hai bạn đã trở thành bạn bè".to_string()
                        } else {
                            text.trim().to_string()
                        };
                        out.push(serde_json::json!({
                            "id": key,
                            "kind": "friend",
                            "thread_id": tid,
                            "msg_id": mid,
                            "cli_id": cid,
                            "sender": sender,
                            "title": "Kết bạn mới",
                            "body": body,
                            "ts": ts,
                            "due_ts": 0,
                            "missed": false,
                            "done": false,
                        }));
                    }
                }
            }
        }
        });

        out.sort_by(|a, b| {
            let ta = a.get("ts").and_then(Value::as_i64).unwrap_or(0);
            let tb = b.get("ts").and_then(Value::as_i64).unwrap_or(0);
            tb.cmp(&ta)
        });
        out.truncate(limit);
        out
    }
}
