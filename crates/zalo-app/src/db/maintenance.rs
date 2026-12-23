use super::*;

impl Db {
    // -----------------------------------------------------------------------
    // Ẩn tin nhắn & Thùng rác cục bộ (hỗ trợ "Mở mắt xem tin đã ẩn")
    // -----------------------------------------------------------------------

    pub fn set_message_hidden(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        ts: i64,
        hidden: bool,
    ) -> Result<usize, String> {
        let conn = self.lock()?;
        let flag = if hidden { 1 } else { 0 };
        let mut updated = 0usize;
        if valid_msg_id(Some(msg_id)).is_some() || valid_msg_id(Some(cli_msg_id)).is_some() {
            let row_ids = find_message_rowids_by_ids(&conn, msg_id, cli_msg_id);
            for rid in row_ids {
                updated += conn
                    .execute(
                        "UPDATE messages SET hidden = ?1 WHERE id = ?2 AND thread_id = ?3",
                        rusqlite::params![flag, rid, thread_id],
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        if updated == 0 && ts > 0 {
            updated = conn
                .execute(
                    "UPDATE messages SET hidden = ?1 WHERE thread_id = ?2 AND ts = ?3",
                    rusqlite::params![flag, thread_id, ts],
                )
                .map_err(|e| e.to_string())?;
        }
        if updated > 0 {
            refresh_conversation_last_in_conn(&conn, thread_id);
            if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
                *tg = load_trashed_or_hidden_from_conn(&conn);
            }
        }
        Ok(updated)
    }

    pub fn set_message_trashed(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        ts: i64,
        trashed: bool,
    ) -> Result<usize, String> {
        let conn = self.lock()?;
        let flag = if trashed { 1 } else { 0 };
        let mut updated = 0usize;
        if valid_msg_id(Some(msg_id)).is_some() || valid_msg_id(Some(cli_msg_id)).is_some() {
            let row_ids = find_message_rowids_by_ids(&conn, msg_id, cli_msg_id);
            for rid in row_ids {
                updated += conn
                    .execute(
                        "UPDATE messages SET trashed = ?1 WHERE id = ?2 AND thread_id = ?3",
                        rusqlite::params![flag, rid, thread_id],
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        if updated == 0 && ts > 0 {
            updated = conn
                .execute(
                    "UPDATE messages SET trashed = ?1 WHERE thread_id = ?2 AND ts = ?3",
                    rusqlite::params![flag, thread_id, ts],
                )
                .map_err(|e| e.to_string())?;
        }
        if updated > 0 {
            refresh_conversation_last_in_conn(&conn, thread_id);
            if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
                *tg = load_trashed_or_hidden_from_conn(&conn);
            }
        }
        Ok(updated)
    }

    /// Xoá vĩnh viễn một tin nhắn đang nằm trong Thùng rác (`trashed = 1`), ghi tombstone để đồng bộ
    /// server không khôi phục ngược lại bản ghi đã xoá hẳn.
    pub fn permanently_delete_trashed_message(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
        ts: i64,
    ) -> Result<usize, String> {
        let has_valid_id = |s: &str| {
            let t = s.trim();
            !t.is_empty() && t != "0"
        };
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let mut target_rows: Vec<(i64, String, String, String, i64)> = Vec::new();
        {
            if has_valid_id(msg_id) || has_valid_id(cli_msg_id) {
                let row_ids = find_message_rowids_by_ids(&tx, msg_id, cli_msg_id);
                let mut st = tx
                    .prepare_cached(
                        "SELECT id, thread_id, COALESCE(msg_id,''), COALESCE(cli_msg_id,''), COALESCE(ts,0)
                         FROM messages WHERE id = ?1 AND thread_id = ?2 AND COALESCE(trashed, 0) = 1",
                    )
                    .map_err(|e| e.to_string())?;
                for rid in row_ids {
                    if let Ok(row) = st.query_row(rusqlite::params![rid, thread_id], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    }) {
                        target_rows.push(row);
                    }
                }
            }
            if target_rows.is_empty() && ts > 0 {
                let mut st = tx
                    .prepare_cached(
                        "SELECT id, thread_id, COALESCE(msg_id,''), COALESCE(cli_msg_id,''), COALESCE(ts,0)
                         FROM messages WHERE thread_id = ?1 AND ts = ?2 AND COALESCE(trashed, 0) = 1",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = st
                    .query_map(rusqlite::params![thread_id, ts], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    })
                    .map_err(|e| e.to_string())?;
                for r in rows.flatten() {
                    target_rows.push(r);
                }
            }
        }
        if target_rows.is_empty() {
            return Ok(0);
        }
        let mut tombstones: Vec<String> = Vec::new();
        let mut removed = 0usize;
        {
            let mut st_del = tx
                .prepare_cached("DELETE FROM messages WHERE id = ?1")
                .map_err(|e| e.to_string())?;
            for (rid, tid, mid, cid, rts) in &target_rows {
                let deleted = st_del
                    .execute(rusqlite::params![rid])
                    .map_err(|e| e.to_string())?;
                if deleted > 0 {
                    removed += deleted;
                    let tid_t = tid.trim();
                    let mid_t = mid.trim();
                    let cid_t = cid.trim();
                    if !tid_t.is_empty() && *rts > 0 {
                        tombstones.push(format!("ts:{tid_t}:{rts}"));
                    }
                    if !mid_t.is_empty() && mid_t != "0" {
                        tombstones.push(mid_t.to_string());
                    }
                    if !cid_t.is_empty() && cid_t != "0" {
                        tombstones.push(cid_t.to_string());
                    }
                }
            }
        }
        let pruned = if tombstones.is_empty() {
            false
        } else {
            record_deleted_tombstones_in_conn(&tx, &tombstones)
        };
        refresh_conversation_last_in_conn(&tx, thread_id);
        tx.commit().map_err(|e| e.to_string())?;

        if !tombstones.is_empty() {
            if let Ok(mut dg) = self.deleted_ids.lock() {
                if pruned || dg.len() + tombstones.len() > MAX_DELETED_TOMBSTONES {
                    *dg = load_deleted_ids_from_conn(&conn);
                } else {
                    for id in tombstones {
                        dg.insert(id);
                    }
                }
            }
        }
        if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
            *tg = load_trashed_or_hidden_from_conn(&conn);
        }
        Ok(removed)
    }

    /// Dọn sạch toàn bộ tin nhắn đang nằm trong Thùng rác (`trashed = 1`) thuộc các hội thoại không khoá PIN
    /// (tuyệt đối giữ nguyên tin nhắn ẩn `hidden = 1` và hội thoại ẩn).
    pub fn clear_all_trashed_messages(&self) -> Result<usize, String> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let target_rows: Vec<(i64, String, String, String, i64)> = {
            let mut st = tx
                .prepare_cached(
                    "SELECT m.id, m.thread_id, COALESCE(m.msg_id,''), COALESCE(m.cli_msg_id,''), COALESCE(m.ts,0)
                     FROM messages m
                     LEFT JOIN conversations c ON c.id = m.thread_id
                     WHERE COALESCE(m.trashed, 0) = 1
                       AND COALESCE(m.hidden, 0) = 0
                       AND COALESCE(c.hidden, 0) = 0",
                )
                .map_err(|e| e.to_string())?;
            let mapped = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            mapped.flatten().collect()
        };
        if target_rows.is_empty() {
            return Ok(0);
        }
        let mut tombstones: Vec<String> = Vec::new();
        let mut touched_threads: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut removed = 0usize;
        {
            let mut st_del = tx
                .prepare_cached("DELETE FROM messages WHERE id = ?1")
                .map_err(|e| e.to_string())?;
            for (rid, tid, mid, cid, rts) in &target_rows {
                let deleted = st_del
                    .execute(rusqlite::params![rid])
                    .map_err(|e| e.to_string())?;
                if deleted > 0 {
                    removed += deleted;
                    touched_threads.insert(tid.clone());
                    let tid_t = tid.trim();
                    let mid_t = mid.trim();
                    let cid_t = cid.trim();
                    if !tid_t.is_empty() && *rts > 0 {
                        tombstones.push(format!("ts:{tid_t}:{rts}"));
                    }
                    if !mid_t.is_empty() && mid_t != "0" {
                        tombstones.push(mid_t.to_string());
                    }
                    if !cid_t.is_empty() && cid_t != "0" {
                        tombstones.push(cid_t.to_string());
                    }
                }
            }
        }
        let pruned = if tombstones.is_empty() {
            false
        } else {
            record_deleted_tombstones_in_conn(&tx, &tombstones)
        };
        for tid in &touched_threads {
            refresh_conversation_last_in_conn(&tx, tid);
        }
        tx.commit().map_err(|e| e.to_string())?;

        if !tombstones.is_empty() {
            if let Ok(mut dg) = self.deleted_ids.lock() {
                if pruned || dg.len() + tombstones.len() > MAX_DELETED_TOMBSTONES {
                    *dg = load_deleted_ids_from_conn(&conn);
                } else {
                    for id in tombstones {
                        dg.insert(id);
                    }
                }
            }
        }
        if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
            *tg = load_trashed_or_hidden_from_conn(&conn);
        }
        Ok(removed)
    }

    /// Liệt kê các tin nhắn đã ẩn hoặc nằm trong thùng rác trên toàn app
    /// (ẩn tuyệt đối các hội thoại đang khoá PIN `COALESCE(c.hidden, 0) = 0` `[CRIT-05]`).
    pub fn list_hidden_or_trashed_messages(&self, limit: usize) -> Vec<Value> {
        let lim = (limit.max(1)) as i64;
        self.with_read(|conn| -> Vec<Value> {
            let Ok(mut stmt) = conn.prepare_cached(
                "SELECT m.thread_id, COALESCE(c.name, m.thread_id), m.direction, COALESCE(m.sender,''),
                        m.text, m.ts, COALESCE(m.msg_id,''), COALESCE(m.cli_msg_id,''),
                        COALESCE(m.hidden,0), COALESCE(m.trashed,0),
                        COALESCE(m.msg_type,'webchat'), COALESCE(m.content,'')
                 FROM (
                     SELECT id FROM (
                         SELECT m1.id AS id FROM messages m1
                         LEFT JOIN conversations c1 ON c1.id = m1.thread_id
                         WHERE m1.hidden = 1 AND COALESCE(c1.hidden, 0) = 0
                         ORDER BY m1.ts DESC LIMIT ?1
                     )
                     UNION
                     SELECT id FROM (
                         SELECT m2.id AS id FROM messages m2
                         LEFT JOIN conversations c2 ON c2.id = m2.thread_id
                         WHERE m2.trashed = 1 AND COALESCE(c2.hidden, 0) = 0
                         ORDER BY m2.ts DESC LIMIT ?1
                     )
                 ) pick
                 JOIN messages m ON m.id = pick.id
                 LEFT JOIN conversations c ON c.id = m.thread_id
                 WHERE COALESCE(c.hidden, 0) = 0
                 ORDER BY m.ts DESC LIMIT ?1",
            ) else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map(rusqlite::params![lim], |r| {
                let msg_type: String = r.get(10)?;
                let recalled = msg_type == "chat.undo" || msg_type == "recall";
                Ok(serde_json::json!({
                    "thread_id": r.get::<_, String>(0)?,
                    "thread_name": r.get::<_, String>(1)?,
                    "mine": r.get::<_, String>(2)? == "me",
                    "sender": r.get::<_, String>(3)?,
                    "text": r.get::<_, String>(4)?,
                    "ts": r.get::<_, i64>(5)?,
                    "msg_id": r.get::<_, String>(6)?,
                    "cli_msg_id": r.get::<_, String>(7)?,
                    "hidden": r.get::<_, i64>(8)? != 0,
                    "trashed": r.get::<_, i64>(9)? != 0,
                    "recalled": recalled,
                    "msg_type": msg_type,
                    "content": r.get::<_, String>(11)?,
                }))
            }) else {
                return Vec::new();
            };
            rows.flatten().collect()
        })
        .unwrap_or_default()
    }

    /// Phân trang lazy-load danh sách tin nhắn thu hồi đã lưu được nội dung trước khi bị gỡ
    /// (ẩn tuyệt đối các hội thoại đang khoá PIN `COALESCE(c.hidden, 0) = 0` `[CRIT-05]`).
    pub fn list_recalled_messages_page(
        &self,
        before_ts: Option<i64>,
        limit: usize,
    ) -> (Vec<Value>, usize) {
        let lim = (limit.max(1)) as i64;
        self.with_read(|conn| -> (Vec<Value>, usize) {
        const CAPTURED_RECALL_WHERE: &str = "m.msg_type IN ('chat.undo', 'recall')
                   AND COALESCE(m.trashed,0) = 0
                   AND COALESCE(m.hidden,0) = 0
                   AND COALESCE(c.hidden,0) = 0
                   AND (
                       COALESCE(m.content,'') LIKE '%\"orig_text\"%'
                       OR COALESCE(m.content,'') LIKE '%\"orig_content\"%'
                       OR COALESCE(m.content,'') LIKE '%\"orig_type\"%'
                       OR (TRIM(COALESCE(m.text,'')) != '' AND TRIM(m.text) != 'Tin nhắn đã được thu hồi')
                   )";
        let count_sql = format!(
            "SELECT COUNT(*) FROM messages m
             LEFT JOIN conversations c ON c.id = m.thread_id
             WHERE {CAPTURED_RECALL_WHERE}"
        );
        let total: usize = conn
            .query_row(&count_sql, [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;

        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Value> {
            let msg_type: String = r.get(10)?;
            Ok(serde_json::json!({
                "thread_id": r.get::<_, String>(0)?,
                "thread_name": r.get::<_, String>(1)?,
                "mine": r.get::<_, String>(2)? == "me",
                "sender": r.get::<_, String>(3)?,
                "text": r.get::<_, String>(4)?,
                "ts": r.get::<_, i64>(5)?,
                "msg_id": r.get::<_, String>(6)?,
                "cli_msg_id": r.get::<_, String>(7)?,
                "hidden": r.get::<_, i64>(8)? != 0,
                "trashed": r.get::<_, i64>(9)? != 0,
                "recalled": true,
                "msg_type": msg_type,
                "content": r.get::<_, String>(11)?,
            }))
        };

        let items = if let Some(bts) = before_ts {
            let sql = format!(
                "SELECT m.thread_id, COALESCE(c.name, m.thread_id), m.direction, COALESCE(m.sender,''),
                        m.text, m.ts, COALESCE(m.msg_id,''), COALESCE(m.cli_msg_id,''),
                        COALESCE(m.hidden,0), COALESCE(m.trashed,0),
                        COALESCE(m.msg_type,'chat.undo'), COALESCE(m.content,'')
                 FROM messages m
                 LEFT JOIN conversations c ON c.id = m.thread_id
                 WHERE {CAPTURED_RECALL_WHERE}
                   AND m.ts < ?1
                 ORDER BY m.ts DESC LIMIT ?2"
            );
            let Ok(mut stmt) = conn.prepare_cached(&sql) else {
                return (Vec::new(), total);
            };
            let Ok(rows) = stmt.query_map(rusqlite::params![bts, lim], map_row) else {
                return (Vec::new(), total);
            };
            rows.flatten().collect()
        } else {
            let sql = format!(
                "SELECT m.thread_id, COALESCE(c.name, m.thread_id), m.direction, COALESCE(m.sender,''),
                        m.text, m.ts, COALESCE(m.msg_id,''), COALESCE(m.cli_msg_id,''),
                        COALESCE(m.hidden,0), COALESCE(m.trashed,0),
                        COALESCE(m.msg_type,'chat.undo'), COALESCE(m.content,'')
                 FROM messages m
                 LEFT JOIN conversations c ON c.id = m.thread_id
                 WHERE {CAPTURED_RECALL_WHERE}
                 ORDER BY m.ts DESC LIMIT ?1"
            );
            let Ok(mut stmt) = conn.prepare_cached(&sql) else {
                return (Vec::new(), total);
            };
            let Ok(rows) = stmt.query_map(rusqlite::params![lim], map_row) else {
                return (Vec::new(), total);
            };
            rows.flatten().collect()
        };
        (items, total)
        })
        .unwrap_or_else(|_| (Vec::new(), 0))
    }

    /// Thống kê lịch sử tương tác theo từng hội thoại (chạy trên `read_conn`).
    pub fn thread_interaction_stats(&self) -> Vec<ThreadInteractionStat> {
        self.with_read(|conn| {
            let Ok(mut stmt) = conn.prepare_cached(
                "SELECT thread_id,
                        COUNT(*) AS total_msgs,
                        SUM(CASE WHEN direction = 'me' THEN 1 ELSE 0 END) AS my_msgs,
                        MAX(ts) AS last_ts,
                        MIN(ts) AS first_ts,
                        COALESCE(MAX(CASE WHEN direction = 'me' THEN ts END), 0) AS last_my_ts
                 FROM messages
                 WHERE COALESCE(trashed, 0) = 0
                 GROUP BY thread_id",
            ) else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map([], |r| {
                let total: i64 = r.get(1)?;
                let my: i64 = r.get(2)?;
                Ok(ThreadInteractionStat {
                    thread_id: r.get(0)?,
                    total_msgs: total,
                    my_msgs: my,
                    other_msgs: (total - my).max(0),
                    last_ts: r.get(3)?,
                    first_ts: r.get(4)?,
                    last_my_ts: r.get(5)?,
                })
            }) else {
                return Vec::new();
            };
            rows.flatten().collect()
        })
        .unwrap_or_default()
    }

    /// Ghi hoặc cập nhật chỉ mục 1 tệp/media đã lưu trong kho nội bộ của tài khoản (`local_files`).
    pub fn upsert_local_file(&self, row: &LocalFileRow) {
        let Ok(conn) = self.lock() else {
            return;
        };
        let _ = conn.execute(
            "INSERT INTO local_files (file_key, thread_id, msg_id, kind, file_name, local_path, size_bytes, downloaded_at, last_accessed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(file_key) DO UPDATE SET
                 thread_id = CASE WHEN excluded.thread_id != '' THEN excluded.thread_id ELSE local_files.thread_id END,
                 msg_id = CASE WHEN excluded.msg_id != '' THEN excluded.msg_id ELSE local_files.msg_id END,
                 kind = excluded.kind,
                 file_name = excluded.file_name,
                 local_path = excluded.local_path,
                 size_bytes = excluded.size_bytes,
                 last_accessed_at = excluded.last_accessed_at",
            rusqlite::params![
                row.file_key,
                row.thread_id,
                row.msg_id,
                row.kind,
                row.file_name,
                row.local_path,
                row.size_bytes as i64,
                row.downloaded_at,
                row.last_accessed_at,
            ],
        );
    }

    /// Tra cứu chỉ đọc (`with_read`, 0% ghi trên mỗi lượt đọc `[MED-07]`) bản ghi tệp cục bộ theo `file_key`.
    pub fn lookup_local_file(&self, file_key: &str) -> Option<LocalFileRow> {
        if file_key.trim().is_empty() {
            return None;
        }
        let row = self
            .with_read(|conn| {
                conn.prepare_cached(
                    "SELECT file_key, thread_id, msg_id, kind, file_name, local_path, size_bytes, downloaded_at, last_accessed_at
                     FROM local_files WHERE file_key = ?1",
                )
                .and_then(|mut st| {
                    st.query_row(rusqlite::params![file_key], |r| {
                        Ok(LocalFileRow {
                            file_key: r.get(0)?,
                            thread_id: r.get(1)?,
                            msg_id: r.get(2)?,
                            kind: r.get(3)?,
                            file_name: r.get(4)?,
                            local_path: r.get(5)?,
                            size_bytes: r.get::<_, i64>(6)?.max(0) as u64,
                            downloaded_at: r.get(7)?,
                            last_accessed_at: r.get(8)?,
                        })
                    })
                })
                .ok()
            })
            .ok()
            .flatten()?;
        let p = Path::new(&row.local_path);
        let exists = if row.kind == "folder" {
            p.is_dir()
        } else {
            p.is_file()
        };
        if !row.local_path.is_empty() && exists {
            Some(row)
        } else {
            None
        }
    }

    /// Xoá entry cache hỏng trong `local_files` (#84): file rác/0-byte đã được ghi
    /// chỉ mục trước đây sẽ được bỏ khỏi chỉ mục để `save_for_thread` tải lại.
    pub fn delete_local_file_entry(&self, file_key: &str) {
        if file_key.trim().is_empty() {
            return;
        }
        let Ok(conn) = self.lock() else {
            return;
        };
        let _ = conn.execute("DELETE FROM local_files WHERE file_key = ?1", [file_key]);
    }

    /// Liệt kê toàn bộ tệp cục bộ của tài khoản hiện tại (phục vụ thống kê dung lượng).
    /// Ưu tiên `try_lock` trên `bg_read_conn` để không bao giờ bị kẹt chờ tác vụ nền nặng
    /// (vd `backfill_cached_sender_names`), fallback sang `read_conn` (bảng `local_files` nhỏ, < 1ms).
    pub fn list_local_files(&self) -> Vec<LocalFileRow> {
        let query = |conn: &rusqlite::Connection| -> Vec<LocalFileRow> {
            let Ok(mut stmt) = conn.prepare_cached(
                "SELECT file_key, thread_id, msg_id, kind, file_name, local_path, size_bytes, downloaded_at, last_accessed_at
                 FROM local_files ORDER BY downloaded_at DESC",
            ) else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map([], |r| {
                Ok(LocalFileRow {
                    file_key: r.get(0)?,
                    thread_id: r.get(1)?,
                    msg_id: r.get(2)?,
                    kind: r.get(3)?,
                    file_name: r.get(4)?,
                    local_path: r.get(5)?,
                    size_bytes: r.get::<_, i64>(6)?.max(0) as u64,
                    downloaded_at: r.get(7)?,
                    last_accessed_at: r.get(8)?,
                })
            }) else {
                return Vec::new();
            };
            rows.flatten().collect()
        };
        if let Ok(bg) = self.bg_read_conn.try_lock() {
            if let Some(bc) = bg.as_ref() {
                return query(bc);
            }
        }
        self.with_read(query).unwrap_or_default()
    }

    /// Xoá chỉ mục tệp cục bộ theo danh sách hội thoại + phạm vi (`None` = tất cả,
    /// `Some("images")` = ảnh/video, `Some("files")` = tệp), bọc trong 1 transaction `Immediate`.
    pub fn delete_local_files_for_threads(
        &self,
        thread_ids: &[String],
        kind_filter: Option<&str>,
        only_under_dir: Option<&Path>,
    ) -> Vec<(String, u64)> {
        if thread_ids.is_empty() {
            return Vec::new();
        }
        let Ok(mut conn) = self.lock() else {
            return Vec::new();
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let query = match kind_filter {
            Some("images") => {
                "SELECT file_key, local_path, size_bytes FROM local_files WHERE thread_id = ?1 AND kind IN ('image','video')"
            }
            Some("files") => {
                "SELECT file_key, local_path, size_bytes FROM local_files WHERE thread_id = ?1 AND kind NOT IN ('image','video')"
            }
            _ => "SELECT file_key, local_path, size_bytes FROM local_files WHERE thread_id = ?1",
        };
        {
            let mut st_sel = tx.prepare_cached(query).ok();
            let mut st_del = tx
                .prepare_cached("DELETE FROM local_files WHERE file_key = ?1")
                .ok();
            for tid in thread_ids {
                let mut matched: Vec<(String, String, u64)> = Vec::new();
                if let Some(ref mut stmt) = st_sel {
                    if let Ok(rows) = stmt.query_map(rusqlite::params![tid], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?.max(0) as u64,
                        ))
                    }) {
                        matched.extend(rows.flatten());
                    }
                }
                for (fk, lp, sz) in matched {
                    if let Some(root) = only_under_dir {
                        if !Path::new(&lp).starts_with(root) {
                            continue;
                        }
                    }
                    if let Some(ref mut del) = st_del {
                        let _ = del.execute(rusqlite::params![fk]);
                    }
                    out.push((lp, sz));
                }
            }
        }
        let _ = tx.commit();
        out
    }

    /// Tự động tối ưu dung lượng DB chạy âm thầm 1 lần duy nhất cho DB cũ nâng cấp lên `db_opt_v2`:
    /// 1. Dọn các index legacy chồng chéo (không xoá/tạo lại index đã ở `partial_idx_v2`).
    /// 2. Lược bỏ telemetry `propertyExt` vô nghĩa theo lô nhỏ `5.000` dòng, nhả khoá ghi giữa từng lô
    ///    và kiểm tra `db_gen` để không bao giờ chặn UI hoặc đăng xuất.
    /// 3. Chạy `PRAGMA wal_checkpoint(PASSIVE); PRAGMA analysis_limit = 1000; PRAGMA optimize;`
    ///    (TUYỆT ĐỐI không chạy `VACUUM` độc quyền tự động lúc khởi động trên Windows NTFS).
    pub fn optimize_storage_if_needed(&self) -> Option<(u64, u64)> {
        let start_gen = self.current_db_gen();
        let (already_done, has_partial_v2, db_path_opt) = self
            .with_bg_read(|conn| {
                let done = conn
                    .query_row(
                        "SELECT value FROM settings WHERE key = 'db_opt_v2'",
                        [],
                        |r| r.get::<_, String>(0),
                    )
                    .map(|v| v == "1")
                    .unwrap_or(false);
                let pv2 = conn
                    .query_row(
                        "SELECT value FROM settings WHERE key = 'partial_idx_v2'",
                        [],
                        |r| r.get::<_, String>(0),
                    )
                    .map(|v| v == "1")
                    .unwrap_or(false);
                let p = conn
                    .query_row("PRAGMA database_list", [], |r| r.get::<_, String>(2))
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from);
                (done, pv2, p)
            })
            .unwrap_or((true, true, None));
        if already_done {
            // Nếu WAL còn phình (> 16MB) → checkpoint PASSIVE không chặn luồng đọc.
            if let Some(ref bp) = db_path_opt {
                let wal_sz = std::fs::metadata(format!("{}-wal", bp.display()))
                    .map(|m| m.len())
                    .unwrap_or(0);
                if wal_sz > 16 * 1024 * 1024 {
                    if let Ok(conn) = self.conn.try_lock() {
                        let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
                    }
                }
            }
            return None;
        }

        let measure = |p: &Option<PathBuf>| -> u64 {
            let Some(bp) = p else {
                return 0;
            };
            let main_b = std::fs::metadata(bp).map(|m| m.len()).unwrap_or(0);
            let wal_b = std::fs::metadata(format!("{}-wal", bp.display()))
                .map(|m| m.len())
                .unwrap_or(0);
            main_b.saturating_add(wal_b)
        };
        let before_bytes = measure(&db_path_opt);

        // 1. Dọn index legacy thừa (chỉ nâng cấp partial index khi chưa có `partial_idx_v2`).
        {
            let Ok(conn) = self.lock() else {
                return None;
            };
            if self.current_db_gen() != start_gen {
                return None;
            }
            let _ = conn.execute_batch(
                "DROP INDEX IF EXISTS idx_messages_thread;
                 DROP INDEX IF EXISTS idx_messages_thread_msgid;
                 DROP INDEX IF EXISTS idx_messages_thread_climid;",
            );
            if !has_partial_v2 {
                let _ = conn.execute_batch(
                    "DROP INDEX IF EXISTS idx_messages_msgid_only;
                     DROP INDEX IF EXISTS idx_messages_climid_only;
                     DROP INDEX IF EXISTS idx_messages_thread_type_ts;
                     CREATE INDEX IF NOT EXISTS idx_messages_msgid_only ON messages(msg_id) WHERE msg_id IS NOT NULL;
                     CREATE INDEX IF NOT EXISTS idx_messages_climid_only ON messages(cli_msg_id) WHERE cli_msg_id IS NOT NULL;
                     CREATE INDEX IF NOT EXISTS idx_messages_thread_type_ts ON messages(thread_id, msg_type, ts DESC) WHERE msg_type IS NOT NULL;",
                );
            }
        }

        // 2. Dọn telemetry `propertyExt` vô nghĩa theo lô 5.000 dòng, nhả khoá ghi giữa từng lô.
        let mut last_id: i64 = 0;
        loop {
            if self.current_db_gen() != start_gen {
                return None;
            }
            let batch: Vec<(i64, String)> = self
                .with_bg_read(|conn| {
                    conn.prepare(
                        "SELECT id, content FROM messages
                         WHERE id > ?1
                           AND content LIKE '%propertyExt%'
                           AND content NOT LIKE '%mentions%'
                           AND content NOT LIKE '%decorInfo%'
                         ORDER BY id ASC LIMIT 5000",
                    )
                    .and_then(|mut s| {
                        let it = s.query_map(rusqlite::params![last_id], |r| {
                            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                        })?;
                        Ok(it.flatten().collect())
                    })
                    .unwrap_or_default()
                })
                .unwrap_or_default();
            if batch.is_empty() {
                break;
            }
            if let Some((lid, _)) = batch.last() {
                last_id = *lid;
            }
            let updates: Vec<(i64, String)> = batch
                .into_iter()
                .filter_map(|(id, raw)| {
                    let compact = compact_message_content(&raw);
                    (compact != raw).then_some((id, compact))
                })
                .collect();
            if !updates.is_empty() {
                let Ok(mut conn) = self.lock() else {
                    return None;
                };
                if self.current_db_gen() != start_gen {
                    return None;
                }
                if let Ok(tx) =
                    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                {
                    if let Ok(mut upd) =
                        tx.prepare_cached("UPDATE messages SET content = ?1 WHERE id = ?2")
                    {
                        for (id, compact) in updates {
                            let _ = upd.execute(rusqlite::params![compact, id]);
                        }
                    }
                    let _ = tx.commit();
                };
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }

        // 3. Đánh dấu đã tối ưu xong, checkpoint PASSIVE nhẹ và cập nhật thống kê lấy mẫu (< 30ms).
        if self.current_db_gen() != start_gen {
            return None;
        }
        if let Ok(conn) = self.lock() {
            let _ = conn.execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES ('db_opt_v2', '1')",
                [],
            );
            let _ = conn.execute_batch(
                "PRAGMA wal_checkpoint(PASSIVE); PRAGMA analysis_limit = 1000; PRAGMA optimize;",
            );
        }

        let after_bytes = measure(&db_path_opt);
        Some((before_bytes, after_bytes))
    }

#[cfg(test)]
    pub(super) fn count_messages(&self, thread_id: &str) -> i64 {
        let conn = self.lock().expect("db lock");
        conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE thread_id=?1",
            rusqlite::params![thread_id],
            |r| r.get(0),
        )
        .unwrap_or(0)
    }
}

/// Một dòng registry hội thoại (`conversations`). Không chứa secret;
/// `last_text` là preview đã cắt ngắn để hiển thị sidebar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConversationRow {
    pub id: String,
    pub name: String,
    pub avatar: String,
    /// user | group | oa | cloud | unknown
    pub conv_type: String,
    pub hidden: bool,
    pub muted: bool,
    pub pinned: bool,
    pub unread: i64,
    pub last_ts: i64,
    pub last_msg_id: String,
    pub last_cli_msg_id: String,
    pub last_text: String,
    pub last_msg_type: String,
    pub updated_at: i64,
    /// Mốc "đã đọc" cục bộ: tin `them` có ts > mốc (cục bộ hoặc server) là
    /// chưa đọc. 0 = chưa từng mở thread ở máy này.
    pub last_seen_ts: i64,
    pub last_seen_msg_id: String,
    /// Sĩ số nhóm biết từ `getlg/v3`/`getmg-v2` (0 = chưa biết).
    pub member_count: i64,
    /// Tối đa 4 URL avatar thành viên nhóm để dựng avatar ghép (khi nhóm chưa đặt avatar riêng).
    pub member_avatars: Vec<String>,
}

pub(super) fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(super) fn all_deleted_msg_ids_by_thread(
    conn: &rusqlite::Connection,
) -> std::collections::HashMap<String, std::collections::HashSet<String>> {
    let mut map: std::collections::HashMap<String, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    let Ok(mut stmt) = conn.prepare_cached(
        "SELECT thread_id, content FROM messages WHERE msg_type = 'chat.delete'",
    ) else {
        return map;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    }) else {
        return map;
    };
    for (tid, content_opt) in rows.flatten() {
        if let Some(content) = content_opt {
            let ids = deleted_ids_from_content(&content);
            if !ids.is_empty() {
                let entry = map.entry(tid).or_default();
                for id in ids {
                    entry.insert(id);
                }
            }
        }
    }
    map
}

pub(super) fn latest_preview_from_conn_with_deleted(
    conn: &rusqlite::Connection,
    thread_id: &str,
    ram_deleted: &std::collections::HashSet<String>,
    db_deleted: Option<&std::collections::HashSet<String>>,
) -> Option<(String, String, i64, String, String)> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT msg_type, text, ts, content, msg_id, cli_msg_id, direction, sender FROM messages
             WHERE thread_id=?1 AND COALESCE(hidden,0)=0 AND COALESCE(trashed,0)=0
             ORDER BY ts DESC, id DESC LIMIT 25",
        )
        .ok()?;
    let rows = stmt
        .query_map(rusqlite::params![thread_id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                r.get::<_, Option<String>>(7)?.unwrap_or_default(),
            ))
        })
        .ok()?;
    for row in rows.flatten() {
        let (msg_type, mut text, ts, content, msg_id, cli_msg_id, direction, sender) = row;
        if msg_type == "chat.delete" {
            continue;
        }
        if is_deleted(ram_deleted, &msg_id, &cli_msg_id)
            || db_deleted.is_some_and(|d| is_deleted(d, &msg_id, &cli_msg_id))
        {
            continue;
        }
        if ts > 0 && !ram_deleted.is_empty() {
            let ts_key = format!("ts:{}:{ts}", thread_id.trim());
            if ram_deleted.contains(&ts_key) {
                continue;
            }
        }
        if should_decode_text(&msg_type, &content, &text) {
            if let Some(decoded) = decode_action_text(&msg_type, &content, &text) {
                if !decoded.trim().is_empty() {
                    text = decoded;
                }
            }
        }
        return Some((msg_type, text, ts, direction, sender));
    }
    None
}

pub(super) fn latest_sender_meta_from_conn_with_deleted(
    conn: &rusqlite::Connection,
    thread_id: &str,
    names: &std::collections::HashMap<String, String>,
    ram_deleted: &std::collections::HashSet<String>,
    db_deleted: Option<&std::collections::HashSet<String>>,
) -> Option<(bool, String)> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT direction, sender, COALESCE(sender_uid,''), msg_type, msg_id, cli_msg_id, COALESCE(ts,0)
             FROM messages
             WHERE thread_id=?1 AND COALESCE(hidden,0)=0 AND COALESCE(trashed,0)=0
             ORDER BY ts DESC, id DESC LIMIT 30",
        )
        .ok()?;
    let rows = stmt
        .query_map(rusqlite::params![thread_id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                r.get::<_, i64>(6)?,
            ))
        })
        .ok()?;
    for row in rows.flatten() {
        let (dir, sender, sender_uid, msg_type, msg_id, cli_msg_id, ts) = row;
        if msg_type == "chat.delete" {
            continue;
        }
        if is_deleted(ram_deleted, &msg_id, &cli_msg_id)
            || db_deleted.is_some_and(|d| is_deleted(d, &msg_id, &cli_msg_id))
        {
            continue;
        }
        if ts > 0 && !ram_deleted.is_empty() {
            let ts_key = format!("ts:{}:{ts}", thread_id.trim());
            if ram_deleted.contains(&ts_key) {
                continue;
            }
        }
        let mine = dir == "me";
        let resolved = if mine {
            String::new()
        } else {
            let s = sender.trim();
            let suid = sender_uid.trim();
            let mapped = names
                .get(s)
                .or_else(|| if !suid.is_empty() { names.get(suid) } else { None })
                .cloned()
                .unwrap_or_else(|| s.to_string());
            if crate::chat::looks_like_global_id(&mapped) {
                String::new()
            } else {
                mapped
            }
        };
        return Some((mine, resolved));
    }
    None
}

pub(super) fn collect_interrupt_handles(
    conn: &rusqlite::Connection,
    rc: Option<&rusqlite::Connection>,
    bg: Option<&rusqlite::Connection>,
    sc: Option<&rusqlite::Connection>,
) -> Vec<rusqlite::InterruptHandle> {
    let mut out = Vec::with_capacity(4);
    out.push(conn.get_interrupt_handle());
    if let Some(c) = rc {
        out.push(c.get_interrupt_handle());
    }
    if let Some(c) = bg {
        out.push(c.get_interrupt_handle());
    }
    if let Some(c) = sc {
        out.push(c.get_interrupt_handle());
    }
    out
}

pub(super) fn latest_preview_and_sender_from_conn_with_deleted(
    conn: &rusqlite::Connection,
    thread_id: &str,
    names: &std::collections::HashMap<String, String>,
    ram_deleted: &std::collections::HashSet<String>,
    db_deleted: Option<&std::collections::HashSet<String>>,
) -> Option<((String, String, i64, String, String), (bool, String))> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT msg_type, text, ts, content, msg_id, cli_msg_id, direction, sender, COALESCE(sender_uid,'')
             FROM messages
             WHERE thread_id=?1 AND COALESCE(hidden,0)=0 AND COALESCE(trashed,0)=0
             ORDER BY ts DESC, id DESC LIMIT 25",
        )
        .ok()?;
    let rows = stmt
        .query_map(rusqlite::params![thread_id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                r.get::<_, Option<String>>(8)?.unwrap_or_default(),
            ))
        })
        .ok()?;
    for row in rows.flatten() {
        let (msg_type, mut text, ts, content, msg_id, cli_msg_id, direction, sender, sender_uid) =
            row;
        if msg_type == "chat.delete" {
            continue;
        }
        if is_deleted(ram_deleted, &msg_id, &cli_msg_id)
            || db_deleted.is_some_and(|d| is_deleted(d, &msg_id, &cli_msg_id))
        {
            continue;
        }
        if ts > 0 && !ram_deleted.is_empty() {
            let ts_key = format!("ts:{}:{ts}", thread_id.trim());
            if ram_deleted.contains(&ts_key) {
                continue;
            }
        }
        if should_decode_text(&msg_type, &content, &text) {
            if let Some(decoded) = decode_action_text(&msg_type, &content, &text) {
                if !decoded.trim().is_empty() {
                    text = decoded;
                }
            }
        }
        let mine = direction == "me";
        let resolved = if mine {
            String::new()
        } else {
            let s = sender.trim();
            let suid = sender_uid.trim();
            let mapped = names
                .get(s)
                .or_else(|| if !suid.is_empty() { names.get(suid) } else { None })
                .cloned()
                .unwrap_or_else(|| s.to_string());
            if crate::chat::looks_like_global_id(&mapped) {
                String::new()
            } else {
                mapped
            }
        };
        return Some(((msg_type, text, ts, direction, sender), (mine, resolved)));
    }
    None
}

pub(super) fn deleted_msg_ids_from_conn(
    conn: &rusqlite::Connection,
    thread_id: &str,
) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let Ok(mut stmt) = conn.prepare_cached(
        "SELECT content FROM messages WHERE thread_id=?1 AND msg_type='chat.delete'",
    ) else {
        return out;
    };
    let Ok(rows) = stmt.query_map(rusqlite::params![thread_id], |r| {
        r.get::<_, Option<String>>(0)
    }) else {
        return out;
    };
    for content in rows.flatten().flatten() {
        for id in deleted_ids_from_content(&content) {
            out.insert(id);
        }
    }
    out
}

pub(super) fn user_names_from_conn(conn: &rusqlite::Connection) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let Ok(mut stmt) = conn.prepare("SELECT uid, name FROM user_names") else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    }) else {
        return out;
    };
    for row in rows.flatten() {
        out.insert(row.0, row.1);
    }
    out
}

pub(super) fn is_deleted(deleted: &std::collections::HashSet<String>, msg_id: &str, cli_msg_id: &str) -> bool {
    (!msg_id.is_empty() && deleted.contains(msg_id))
        || (!cli_msg_id.is_empty() && deleted.contains(cli_msg_id))
}

/// Notice hệ thống không được tính là tin chưa đọc (xoá/thu hồi).
pub(super) fn is_deletion_notice(msg_type: &str) -> bool {
    matches!(msg_type, "chat.delete" | "chat.text.delete" | "chat.undo")
}

/// Dọn bản trùng theo `(thread_id, msg_id)` VÀ `(thread_id, cli_msg_id)`:
/// giữ dòng giàu thông tin nhất, gộp `reactions` / `msg_id` / `cli_msg_id` / `content` / `text`
/// rồi xoá các dòng dư. Bỏ qua ID rỗng hoặc `"0"`.
pub(super) fn cleanup_duplicate_messages(conn: &rusqlite::Connection) {
    // 1) Gộp trùng theo `(thread_id, msg_id)` — loại trừ `''` và `'0'`.
    let _ = conn.execute_batch(
        "UPDATE messages SET
            reactions = COALESCE(reactions, (
                SELECT m2.reactions FROM messages m2
                WHERE m2.thread_id = messages.thread_id AND m2.msg_id = messages.msg_id
                  AND m2.reactions IS NOT NULL AND m2.reactions != '{}'
                LIMIT 1)),
            cli_msg_id = COALESCE(NULLIF(cli_msg_id, ''), (
                SELECT m2.cli_msg_id FROM messages m2
                WHERE m2.thread_id = messages.thread_id AND m2.msg_id = messages.msg_id
                  AND m2.cli_msg_id IS NOT NULL AND m2.cli_msg_id != '' AND m2.cli_msg_id != '0'
                LIMIT 1)),
            content = COALESCE((
                SELECT m2.content FROM messages m2
                WHERE m2.thread_id = messages.thread_id AND m2.msg_id = messages.msg_id
                  AND m2.content IS NOT NULL AND m2.content != ''
                ORDER BY length(m2.content) DESC
                LIMIT 1), content)
         WHERE msg_id IS NOT NULL AND msg_id != '' AND msg_id != '0'
           AND (thread_id, msg_id) IN (
               SELECT thread_id, msg_id FROM messages
               WHERE msg_id IS NOT NULL AND msg_id != '' AND msg_id != '0'
               GROUP BY thread_id, msg_id HAVING COUNT(*) > 1
           );
         DELETE FROM messages WHERE msg_id IS NOT NULL AND msg_id != '' AND msg_id != '0'
           AND id NOT IN (
               SELECT MAX(id) FROM messages
               WHERE msg_id IS NOT NULL AND msg_id != '' AND msg_id != '0'
               GROUP BY thread_id, msg_id
           );",
    );

    // 2) Gộp trùng theo `(thread_id, cli_msg_id)` — giữ dòng giàu thông tin nhất,
    // gộp `msg_id`, `reactions`, `content`, `text`, `msg_type`.
    let dup_groups: Vec<(String, String)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT thread_id, cli_msg_id FROM messages
             WHERE cli_msg_id IS NOT NULL AND cli_msg_id != '' AND cli_msg_id != '0'
             GROUP BY thread_id, cli_msg_id
             HAVING COUNT(*) > 1",
        ) else {
            return;
        };
        let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else {
            return;
        };
        rows.flatten().collect()
    };
    if dup_groups.is_empty() {
        return;
    }
    for (tid, cid) in dup_groups {
        let rows: Vec<(i64, String, String, String, String, Option<String>)> = {
            let Ok(mut stmt) = conn.prepare(
                "SELECT id, COALESCE(msg_id,''), COALESCE(text,''), COALESCE(msg_type,''),
                        COALESCE(content,''), reactions
                 FROM messages
                 WHERE thread_id = ?1 AND cli_msg_id = ?2
                 ORDER BY id ASC",
            ) else {
                continue;
            };
            let Ok(iter) = stmt.query_map(rusqlite::params![tid, cid], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            }) else {
                continue;
            };
            iter.flatten().collect()
        };
        if rows.len() <= 1 {
            continue;
        }
        // Chọn dòng giàu thông tin nhất làm keeper: ưu tiên có msg_id hợp lệ, text thật, content dài, id lớn.
        let keeper_idx = rows
            .iter()
            .enumerate()
            .max_by_key(|(_, (id, mid, text, _, content, _))| {
                let has_mid = if valid_msg_id(Some(mid)).is_some() { 1u8 } else { 0u8 };
                let real_text = if !is_generic_media_label(text) { 1u8 } else { 0u8 };
                (has_mid, real_text, content.len(), *id)
            })
            .map(|(i, _)| i)
            .unwrap_or(rows.len() - 1);
        let keeper_id = rows[keeper_idx].0;
        let mut best_mid = valid_msg_id(Some(&rows[keeper_idx].1)).map(str::to_string);
        let mut best_text = rows[keeper_idx].2.clone();
        let mut best_mtype = rows[keeper_idx].3.clone();
        let mut best_content = rows[keeper_idx].4.clone();
        let mut best_reactions = rows[keeper_idx]
            .5
            .clone()
            .filter(|r| !r.trim().is_empty() && r.trim() != "{}");

        for (i, (_, mid, text, mtype, content, reactions)) in rows.iter().enumerate() {
            if i == keeper_idx {
                continue;
            }
            if best_mid.is_none() {
                best_mid = valid_msg_id(Some(mid)).map(str::to_string);
            }
            if (is_generic_media_label(&best_text) && !is_generic_media_label(text))
                || (!is_generic_media_label(text) && text.len() > best_text.len())
            {
                best_text = text.clone();
            }
            if best_mtype.trim().is_empty() && !mtype.trim().is_empty() {
                best_mtype = mtype.clone();
            }
            best_content = Db::merge_message_content(&best_content, content);
            if best_reactions.is_none() {
                best_reactions = reactions
                    .clone()
                    .filter(|r| !r.trim().is_empty() && r.trim() != "{}");
            }
        }
        let _ = conn.execute(
            "UPDATE messages
             SET msg_id = COALESCE(?1, msg_id),
                 text = ?2,
                 msg_type = ?3,
                 content = ?4,
                 reactions = COALESCE(?5, reactions)
             WHERE id = ?6",
            rusqlite::params![
                best_mid,
                best_text,
                best_mtype,
                best_content,
                best_reactions,
                keeper_id
            ],
        );
        let _ = conn.execute(
            "DELETE FROM messages WHERE thread_id = ?1 AND cli_msg_id = ?2 AND id != ?3",
            rusqlite::params![tid, cid, keeper_id],
        );
    }
}

pub(super) fn recall_messages_in_conn(conn: &rusqlite::Connection, ids: &[String]) -> usize {
    let mut touched_threads = std::collections::HashSet::new();
    let mut updated = 0usize;
    for id in ids {
        let id = id.trim();
        if id.is_empty() || id == "0" {
            continue;
        }
        let row_ids = find_message_rowids_by_ids(conn, id, id);
        for row_id in row_ids {
            let Ok((tid, orig_type, orig_text, orig_content)) = conn
                .prepare_cached(
                    "SELECT thread_id, COALESCE(msg_type, ''), COALESCE(text, ''), COALESCE(content, '')
                     FROM messages
                     WHERE id = ?1 AND COALESCE(msg_type, '') != 'chat.delete'",
                )
                .and_then(|mut st| {
                    st.query_row(rusqlite::params![row_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    })
                })
            else {
                continue;
            };
            touched_threads.insert(tid);
            let preserved = build_recalled_content(&orig_type, &orig_text, &orig_content);
            if let Ok(mut st_upd) = conn.prepare_cached(
                "UPDATE messages
                 SET msg_type = 'chat.undo',
                     text = 'Tin nhắn đã được thu hồi',
                     content = ?1,
                     reactions = NULL
                 WHERE id = ?2",
            ) {
                if let Ok(n) = st_upd.execute(rusqlite::params![preserved, row_id]) {
                    updated += n;
                }
            }
        }
    }
    for tid in touched_threads {
        refresh_conversation_last_in_conn(conn, &tid);
    }
    updated
}

/// Cập nhật lại `conversations.last_text / last_msg_type / last_ts / last_msg_id / last_cli_msg_id`
/// dựa trên tin hợp lệ mới nhất còn lại trong `messages` (bỏ qua `chat.delete`, `trashed=1` VÀ `hidden=1` `[MED-01]`).
pub(super) fn refresh_conversation_last_in_conn(conn: &rusqlite::Connection, tid: &str) {
    let latest: Option<(String, String, String, i64, String, String)> = conn
        .query_row(
            "SELECT COALESCE(text, ''), COALESCE(msg_type, ''), COALESCE(content, ''), ts,
                    COALESCE(msg_id, ''), COALESCE(cli_msg_id, '')
             FROM messages
             WHERE thread_id = ?1
               AND COALESCE(msg_type, '') != 'chat.delete'
               AND COALESCE(trashed, 0) = 0
               AND COALESCE(hidden, 0) = 0
             ORDER BY ts DESC, id DESC LIMIT 1",
            rusqlite::params![tid],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            },
        )
        .ok();
    if let Some((text, msg_type, content, ts, msg_id, cli_msg_id)) = latest {
        let is_link = msg_type == "chat.link"
            || (msg_type == "chat.recommended"
                && content.to_ascii_lowercase().contains("recommened.link"));
        let label: String = if is_link {
            "[Liên kết]".to_string()
        } else {
            text.chars().take(120).collect()
        };
        let _ = conn.execute(
            "UPDATE conversations
             SET last_text = ?1,
                 last_msg_type = ?2,
                 last_ts = ?3,
                 last_msg_id = ?4,
                 last_cli_msg_id = ?5
             WHERE id = ?6",
            rusqlite::params![label, msg_type, ts, msg_id, cli_msg_id, tid],
        );
    } else {
        let _ = conn.execute(
            "UPDATE conversations
             SET last_text = '',
                 last_msg_type = '',
                 last_ts = 0,
                 last_msg_id = '',
                 last_cli_msg_id = ''
             WHERE id = ?1",
            rusqlite::params![tid],
        );
    }
}

/// Dọn các bản ghi notice `chat.delete` từng bị lưu vào `messages` (vd. từ `preloadconvers` cũ):
/// xoá tin đích theo `globalDelMsgId`/`clientDelMsgId`, lưu tombstone, xoá dòng notice và cập nhật lại preview.
pub(super) fn cleanup_delete_notices(conn: &rusqlite::Connection) {
    let notices: Vec<(i64, String, String)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, thread_id, COALESCE(content, '') FROM messages WHERE msg_type = 'chat.delete'",
        ) else {
            return;
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        }) else {
            return;
        };
        rows.flatten().collect()
    };
    if notices.is_empty() {
        return;
    }
    let mut touched = std::collections::HashSet::new();
    let mut tombstones = Vec::new();
    for (row_id, tid, content) in notices {
        touched.insert(tid);
        for id in deleted_ids_from_content(&content) {
            for target_rowid in find_message_rowids_by_ids(conn, &id, &id) {
                if target_rowid != row_id {
                    let _ = conn.execute(
                        "DELETE FROM messages WHERE id = ?1",
                        rusqlite::params![target_rowid],
                    );
                }
            }
            tombstones.push(id);
        }
        let _ = conn.execute("DELETE FROM messages WHERE id = ?1", rusqlite::params![row_id]);
    }
    let _ = record_deleted_tombstones_in_conn(conn, &tombstones);
    for tid in touched {
        refresh_conversation_last_in_conn(conn, &tid);
    }
}

/// Dọn các hàng `conversations` rỗng (không có preview, không ghim, không ẩn, không phải Cloud
/// và chưa có tin nhắn nào trong bảng `messages`) phát sinh từ đợt sync cũ.
pub(super) fn prune_empty_synced_conversations_in_conn(conn: &rusqlite::Connection) -> usize {
    conn.execute(
        "DELETE FROM conversations
         WHERE trim(last_text) = ''
           AND pinned = 0
           AND hidden = 0
           AND muted = 0
           AND conv_type != 'cloud'
           AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.thread_id = conversations.id)",
        [],
    )
    .unwrap_or(0)
}

pub(super) fn repair_synced_message_labels_in_conn(conn: &rusqlite::Connection) -> usize {
    let mut n = 0usize;
    n += conn
        .execute(
            "UPDATE messages SET text = '[Video]'
             WHERE msg_type IN ('chat.video.msg', 'chat.video')
               AND (text IS NULL OR trim(text) = '' OR text = '[Tin nhắn]')",
            [],
        )
        .unwrap_or(0);
    n += conn
        .execute(
            "UPDATE messages SET text = '[Hình vẽ]'
             WHERE msg_type = 'chat.doodle'
               AND (text IS NULL OR trim(text) = '' OR text = '[Tin nhắn]')",
            [],
        )
        .unwrap_or(0);
    n += conn
        .execute(
            "UPDATE messages SET text = '[Liên kết]'
             WHERE msg_type = 'chat.recommended'
               AND text = '[Cuộc gọi]'
               AND content LIKE '%recommened.link%'",
            [],
        )
        .unwrap_or(0);
    n += conn
        .execute(
            "UPDATE messages SET text = '[Danh thiếp]'
             WHERE msg_type IN ('chat.recommended', 'chat.contact', 'chat.vcard')
               AND (text = '[Cuộc gọi]' OR (text LIKE '{%' AND (text LIKE '%qrCodeUrl%' OR text LIKE '%\"phone\"%')))
               AND (content LIKE '%recommened.user%' OR content LIKE '%recommend.user%' OR msg_type IN ('chat.contact', 'chat.vcard'))",
            [],
        )
        .unwrap_or(0);
    n += conn
        .execute(
            "UPDATE conversations SET last_text = '[Danh thiếp]'
             WHERE last_text LIKE '{%' AND last_text LIKE '%qrCodeUrl%'",
            [],
        )
        .unwrap_or(0);
    // Cập nhật lại preview `conversations.last_text` nếu tin cuối bị gán nhãn sai trước đó.
    let _ = conn.execute(
        "UPDATE conversations SET last_text = '[Video]'
         WHERE last_msg_type IN ('chat.video.msg', 'chat.video')
           AND (trim(last_text) = '' OR last_text = '[Tin nhắn]')",
        [],
    );
    let _ = conn.execute(
        "UPDATE conversations SET last_text = '[Hình vẽ]'
         WHERE last_msg_type = 'chat.doodle'
           AND (trim(last_text) = '' OR last_text = '[Tin nhắn]')",
        [],
    );
    let _ = conn.execute(
        "UPDATE conversations SET last_text = '[Sticker]'
         WHERE last_msg_type = 'chat.sticker' AND trim(last_text) = ''",
        [],
    );
    let _ = conn.execute(
        "UPDATE conversations
         SET last_text = (
             SELECT m.text FROM messages m
             WHERE m.thread_id = conversations.id
               AND m.msg_type = 'chat.recommended'
             ORDER BY m.ts DESC, m.id DESC LIMIT 1
         )
         WHERE last_msg_type = 'chat.recommended'
           AND last_text = '[Cuộc gọi]'
           AND EXISTS (
               SELECT 1 FROM messages m
               WHERE m.thread_id = conversations.id
                 AND m.msg_type = 'chat.recommended'
                 AND m.text IN ('[Liên kết]', '[Danh thiếp]')
                 AND m.ts = conversations.last_ts
           )",
        [],
    );
    let _ = conn.execute(
        "UPDATE conversations
         SET last_text = '[Liên kết]'
         WHERE last_msg_type IN ('chat.recommended', 'chat.link')
           AND last_text != '[Liên kết]'
           AND EXISTS (
               SELECT 1 FROM messages m
               WHERE m.thread_id = conversations.id
                 AND (m.msg_type = 'chat.link' OR (m.msg_type = 'chat.recommended' AND m.content LIKE '%recommened.link%'))
                 AND m.ts = conversations.last_ts
           )",
        [],
    );
    n
}

/// Dọn các bản ghi notice `chat.undo` cũ từng lưu thành `[Tin nhắn]` trong SQLite:
/// áp dụng thu hồi lên tin gốc (`globalMsgId`/`cliMsgId`) rồi xoá notice thừa,
/// hoặc chuyển chính bản ghi đó thành `"Tin nhắn đã được thu hồi"` nếu tin gốc chưa có cục bộ.
pub(super) fn cleanup_recalled_notices(conn: &rusqlite::Connection) {
    let notices: Vec<(i64, String, String)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, thread_id, COALESCE(content, '') FROM messages
             WHERE msg_type = 'chat.undo' AND text != 'Tin nhắn đã được thu hồi'",
        ) else {
            return;
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        }) else {
            return;
        };
        rows.flatten().collect()
    };
    let mut touched = std::collections::HashSet::new();
    for (row_id, tid, content) in notices {
        touched.insert(tid);
        let ids = recalled_ids_from_content(&content);
        if !ids.is_empty() {
            let mut matched_other = false;
            for id in &ids {
                for cand_rowid in find_message_rowids_by_ids(conn, id, id) {
                    if cand_rowid == row_id {
                        continue;
                    }
                    let Ok((orig_type, orig_text, orig_content)) = conn.query_row(
                        "SELECT COALESCE(msg_type, ''), COALESCE(text, ''), COALESCE(content, '')
                         FROM messages WHERE id = ?1",
                        rusqlite::params![cand_rowid],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
                    ) else {
                        continue;
                    };
                    if orig_type == "chat.delete" {
                        continue;
                    }
                    if orig_type == "chat.undo" || orig_type == "recall" {
                        matched_other = true;
                        continue;
                    }
                    let backup = build_recalled_content(&orig_type, &orig_text, &orig_content);
                    if let Ok(n) = conn.execute(
                        "UPDATE messages
                         SET msg_type = 'chat.undo',
                             text = 'Tin nhắn đã được thu hồi',
                             content = ?1,
                             reactions = NULL
                         WHERE id = ?2",
                        rusqlite::params![backup, cand_rowid],
                    ) {
                        if n > 0 {
                            matched_other = true;
                        }
                    }
                }
            }
            if matched_other {
                let _ = conn.execute("DELETE FROM messages WHERE id = ?1", rusqlite::params![row_id]);
                continue;
            }
        }
        let _ = conn.execute(
            "UPDATE messages
             SET text = 'Tin nhắn đã được thu hồi',
                 content = '{\"recalled\":true}',
                 reactions = NULL
             WHERE id = ?1",
            rusqlite::params![row_id],
        );
    }
    // Dọn các dòng notice `chat.undo` rỗng (`{"recalled":true}`) từng bị đồng bộ đè ngay sau
    // tin gốc đã thu hồi có lưu `orig_text` trong cùng hội thoại & cùng người gửi (trong 60s).
    let _ = conn.execute(
        "DELETE FROM messages
         WHERE msg_type = 'chat.undo'
           AND COALESCE(content, '') = '{\"recalled\":true}'
           AND EXISTS (
               SELECT 1 FROM messages orig
               WHERE orig.id != messages.id
                 AND orig.thread_id = messages.thread_id
                 AND orig.direction = messages.direction
                 AND orig.msg_type = 'chat.undo'
                 AND orig.content LIKE '%\"orig_text\"%'
                 AND messages.ts >= orig.ts
                 AND (messages.ts - orig.ts) <= 60000
           )",
        [],
    );
    for tid in touched {
        if let Ok((last_text, last_ts)) = conn.query_row(
            "SELECT text, ts FROM messages
             WHERE thread_id = ?1 AND msg_type != 'chat.delete' AND COALESCE(trashed, 0) = 0
             ORDER BY ts DESC, id DESC LIMIT 1",
            rusqlite::params![tid],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        ) {
            let _ = conn.execute(
                "UPDATE conversations SET last_text = ?1, last_ts = MAX(last_ts, ?2) WHERE id = ?3",
                rusqlite::params![last_text, last_ts, tid],
            );
        }
    }
}
