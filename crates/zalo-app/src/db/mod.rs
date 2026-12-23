//! Kho lưu trữ SQLCipher cục bộ: lược đồ bảng, chỉ mục FTS5 tiếng Việt và truy vấn tin nhắn.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::chat::{
    decode_action_text, deleted_ids_from_content, recalled_ids_from_content, should_decode_text,
};

mod maintenance;
mod queries;
#[cfg(test)]
mod tests;

pub use maintenance::ConversationRow;
use maintenance::*;

/// Bản ghi 1 tệp/media đã lưu trong kho nội bộ của tài khoản (`accounts/<uid>/files/...`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFileRow {
    pub file_key: String,
    pub thread_id: String,
    pub msg_id: String,
    pub kind: String,
    pub file_name: String,
    pub local_path: String,
    pub size_bytes: u64,
    pub downloaded_at: i64,
    pub last_accessed_at: i64,
}

/// Thống kê lịch sử tương tác theo từng hội thoại (phục vụ Quản lý bạn bè & Quản lý nhóm).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadInteractionStat {
    pub thread_id: String,
    pub total_msgs: i64,
    pub my_msgs: i64,
    pub other_msgs: i64,
    pub last_ts: i64,
    pub first_ts: i64,
    pub last_my_ts: i64,
}

pub(crate) struct ThreadDeleteCutoff {
    row_id: i64,
    preview_ts: i64,
    preview_mid: String,
    preview_cid: String,
}

#[derive(Clone)]
pub struct Db {
    pub conn: Arc<Mutex<rusqlite::Connection>>,
    /// Kết nối chỉ đọc (WAL MVCC) dành riêng cho đường đọc UI trực tiếp (history/conversations).
    read_conn: Arc<Mutex<Option<rusqlite::Connection>>>,
    /// Kết nối chỉ đọc WAL tách biệt (4 MiB cache) cho tác vụ nền (storage_summary,
    /// unresolved_sender_ids, backfill_cached_sender_names) để không bao giờ chặn UI đọc hội thoại.
    bg_read_conn: Arc<Mutex<Option<rusqlite::Connection>>>,
    /// Kết nối WAL chỉ đọc dành riêng cho tìm kiếm (cô lập hoàn toàn khỏi `read_conn`
    /// để tìm kiếm không bao giờ chặn lịch sử chat, thông báo hay tin ẩn).
    search_conn: Arc<Mutex<Option<rusqlite::Connection>>>,
    /// Tập tay cầm `sqlite3_interrupt` (lock-free, Send+Sync) của mọi kết nối đang mở
    /// để ngắt tức thì các truy vấn dài khi đăng xuất, đổi tài khoản hoặc xoá DB.
    interrupt_handles: Arc<Mutex<Vec<rusqlite::InterruptHandle>>>,
    /// Bộ đếm thế hệ tìm kiếm: truy vấn cũ đang chờ lock sẽ tự huỷ tức thì khi có từ khoá mới.
    search_gen: Arc<std::sync::atomic::AtomicU64>,
    /// Đường dẫn DB hiện đang mở (`None` khi đang dùng DB trống trong RAM).
    current_path: Arc<Mutex<Option<PathBuf>>>,
    /// UID tài khoản sở hữu phiên DB đang mở (`None` khi `Db::open` chung hoặc `switch_to_empty`).
    owner_uid: Arc<Mutex<Option<String>>>,
    /// Thế hệ kết nối DB (tăng đơn điệu mỗi lần `switch_account` / `switch_to_empty`).
    db_gen: Arc<std::sync::atomic::AtomicU64>,
    /// Tombstone các `msg_id`/`cli_msg_id` đã bị xoá (lưu bền trong bảng `deleted_tombstones`)
    /// để `get-last-msgs` và `transfer-sync-v2` không bao giờ hồi sinh tin đã xoá.
    deleted_ids: Arc<Mutex<std::collections::HashSet<String>>>,
    /// Cache RAM các tin đang ở Thùng rác (`trashed=1`) hoặc Ẩn (`hidden=1`) để
    /// `is_message_trashed_or_hidden` tra cứu O(1) không chạm SQLite trong vòng lặp `get-last-msgs`.
    trashed_or_hidden_ids: Arc<Mutex<std::collections::HashSet<String>>>,
    /// Cờ FTS5 v2 `messages_fts(text, thread_id)` đã nạp đủ lịch sử (`fts5_ready_v2 == '1'`).
    fts_ready: Arc<std::sync::atomic::AtomicBool>,
    /// Cờ các partial index (hidden/trashed/recalled/reactions/mentions) đã sẵn sàng (`partial_idx_v1 == '1'`).
    partial_idx_ready: Arc<std::sync::atomic::AtomicBool>,
    /// Chống chạy chồng 2 luồng backfill FTS5 + partial index song song.
    fts_backfilling: Arc<std::sync::atomic::AtomicBool>,
    /// Tạm dừng vòng lặp `db-fts5-backfill` ngay lập tức khi bắt đầu bulk sync mới.
    fts_backfill_paused: Arc<std::sync::atomic::AtomicBool>,
}

fn load_trashed_or_hidden_from_conn(
    conn: &rusqlite::Connection,
) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT thread_id, COALESCE(msg_id, ''), COALESCE(cli_msg_id, ''), COALESCE(ts, 0)
         FROM messages WHERE hidden = 1
         UNION ALL
         SELECT thread_id, COALESCE(msg_id, ''), COALESCE(cli_msg_id, ''), COALESCE(ts, 0)
         FROM messages WHERE trashed = 1",
    ) else {
        return set;
    };
    if let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
        ))
    }) {
        for (tid, mid, cid, ts) in rows.flatten() {
            if !mid.trim().is_empty() && mid != "0" {
                set.insert(mid);
            }
            if !cid.trim().is_empty() && cid != "0" {
                set.insert(cid);
            }
            if !tid.trim().is_empty() && ts > 0 {
                set.insert(format!("ts:{}:{ts}", tid.trim()));
            }
        }
    }
    set
}

fn load_fts_ready_from_conn(conn: &rusqlite::Connection) -> bool {
    conn.query_row(
        "SELECT value FROM settings WHERE key = 'fts5_ready_v2'",
        [],
        |r| r.get::<_, String>(0),
    )
    .map(|v| v == "1")
    .unwrap_or(false)
}

fn load_partial_idx_ready_from_conn(conn: &rusqlite::Connection) -> bool {
    conn.query_row(
        "SELECT value FROM settings WHERE key = 'partial_idx_v1'",
        [],
        |r| r.get::<_, String>(0),
    )
    .map(|v| v == "1")
    .unwrap_or(false)
}

const PARTIAL_INDEX_DDLS: &[&str] = &[
    "CREATE INDEX IF NOT EXISTS idx_messages_hidden_ts ON messages(ts DESC) WHERE hidden = 1",
    "CREATE INDEX IF NOT EXISTS idx_messages_trashed_ts ON messages(ts DESC) WHERE trashed = 1",
    "CREATE INDEX IF NOT EXISTS idx_messages_recalled_ts ON messages(ts DESC) WHERE msg_type IN ('chat.undo', 'recall')",
    "CREATE INDEX IF NOT EXISTS idx_messages_reactions_ts ON messages(ts DESC) WHERE reactions IS NOT NULL AND length(reactions) > 2",
    "CREATE INDEX IF NOT EXISTS idx_messages_at_mention_ts ON messages(ts DESC) WHERE instr(text, '@') > 0",
    "CREATE INDEX IF NOT EXISTS idx_messages_delete_notices ON messages(thread_id) WHERE msg_type = 'chat.delete'",
];

const FTS5_DROP_MAIN_TRIGGERS_DDL: &str = "
    DROP TRIGGER IF EXISTS messages_ai;
    DROP TRIGGER IF EXISTS messages_ad;
    DROP TRIGGER IF EXISTS messages_au;
";

const FTS5_DROP_BG_TRIGGERS_DDL: &str = "
    DROP TRIGGER IF EXISTS messages_fts_bg_ad;
    DROP TRIGGER IF EXISTS messages_fts_bg_au;
";

const FTS5_CREATE_MAIN_TRIGGERS_DDL: &str = "
    CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
        INSERT INTO messages_fts(rowid, text, thread_id) VALUES (new.id, new.text, new.thread_id);
    END;
    CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
        INSERT INTO messages_fts(messages_fts, rowid, text, thread_id) VALUES('delete', old.id, old.text, old.thread_id);
    END;
    CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF text, thread_id ON messages BEGIN
        INSERT INTO messages_fts(messages_fts, rowid, text, thread_id) VALUES('delete', old.id, old.text, old.thread_id);
        INSERT INTO messages_fts(rowid, text, thread_id) VALUES (new.id, new.text, new.thread_id);
    END;
";

const FTS5_CREATE_BG_TRIGGERS_DDL: &str = "
    CREATE TRIGGER IF NOT EXISTS messages_fts_bg_ad AFTER DELETE ON messages
    WHEN old.id <= COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'fts5_cursor_id'), 0)
    BEGIN
        INSERT INTO messages_fts(messages_fts, rowid, text, thread_id)
        VALUES('delete', old.id, old.text, old.thread_id);
    END;
    CREATE TRIGGER IF NOT EXISTS messages_fts_bg_au AFTER UPDATE OF text, thread_id ON messages
    WHEN old.id <= COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'fts5_cursor_id'), 0)
    BEGIN
        INSERT INTO messages_fts(messages_fts, rowid, text, thread_id)
        VALUES('delete', old.id, old.text, old.thread_id);
        INSERT INTO messages_fts(rowid, text, thread_id)
        VALUES(new.id, new.text, new.thread_id);
    END;
";

#[inline]
fn is_combining_diacritic(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
    )
}

/// Gấp dấu tiếng Việt (cả NFC dựng sẵn lẫn dấu tổ hợp NFD) + hạ chữ thường dùng để so khớp
/// cụm từ không dấu chính xác (vd: `"chi 2"` khớp `"chị 2"`, `"Chị 2 ơi"` nhưng không khớp `"chính ... 2026"`).
fn fold_vi_diacritics(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars().flat_map(|c| c.to_lowercase()) {
        if is_combining_diacritic(ch) {
            continue;
        }
        let mapped = match ch {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ'
            | 'ặ' | 'ẳ' | 'ẵ' => 'a',
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => 'e',
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ'
            | 'ợ' | 'ở' | 'ỡ' => 'o',
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => 'u',
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
            'đ' => 'd',
            other => other,
        };
        out.push(mapped);
    }
    out
}

/// Xây dựng biểu thức FTS5 an toàn từ từ khoá người dùng:
/// - 1 từ (vd `"báo"`): `"báo"*` (tìm tiền tố).
/// - Nhiều từ (vd `"chị 2"`, `"báo cáo"`): truy vấn **cụm từ liền kề** `"chị 2"*` trong FTS5
///   để không trả về các tin rời rạc kiểu `"chính ... 2026"`, sau đó hậu kiểm chính xác
///   dấu tiếng Việt (nếu người dùng có gõ dấu) hoặc không dấu (nếu gõ không dấu).
fn build_fts5_query(query: &str) -> Option<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in query.chars() {
        if ch.is_alphanumeric() || (!cur.is_empty() && is_combining_diacritic(ch)) {
            cur.push(ch);
        } else if !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    if tokens.is_empty() {
        return None;
    }
    let phrase: String = tokens
        .into_iter()
        .take(8)
        .map(|t| t.replace('"', "\"\""))
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!("\"{phrase}\"*"))
}

const MAX_DELETED_TOMBSTONES: usize = 10_000;

// Conversation deletion must match a known message, not a timestamp: two
// distinct messages can arrive at exactly the same time.
fn thread_tombstone_keys<'a>(
    tid: &'a str,
    mid: Option<&'a str>,
    cid: Option<&'a str>,
) -> impl Iterator<Item = String> + 'a {
    let tid = tid.trim();
    [
        ("mid", valid_msg_id(mid)),
        ("cid", valid_msg_id(cid)),
    ]
    .into_iter()
    .filter_map(move |(kind, id)| {
        id.map(|id| format!("thread-delete:{}:{tid}:{kind}:{id}", tid.len()))
    })
}

fn next_tombstone_clock_us() -> i64 {
    static LAST_US: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let now_us = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0);
    let mut prev = LAST_US.load(std::sync::atomic::Ordering::Relaxed);
    loop {
        let next = now_us.max(prev + 1);
        match LAST_US.compare_exchange_weak(
            prev,
            next,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Relaxed,
        ) {
            Ok(_) => return next,
            Err(cur) => prev = cur,
        }
    }
}

fn load_deleted_ids_from_conn(conn: &rusqlite::Connection) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT tomb_key FROM deleted_tombstones ORDER BY deleted_at DESC LIMIT ?1",
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![MAX_DELETED_TOMBSTONES as i64], |r| {
            r.get::<_, String>(0)
        }) {
            for k in rows.flatten() {
                if !k.trim().is_empty() && k != "0" {
                    set.insert(k);
                }
            }
        }
    }
    if let Ok(raw) = conn.query_row(
        "SELECT value FROM settings WHERE key = 'deleted_msg_ids'",
        [],
        |r| r.get::<_, String>(0),
    ) {
        if let Ok(legacy) = serde_json::from_str::<Vec<String>>(&raw) {
            for s in legacy {
                if !s.trim().is_empty() && s != "0" && set.len() < MAX_DELETED_TOMBSTONES {
                    set.insert(s);
                }
            }
        }
    }
    set
}

fn record_deleted_tombstones_in_conn(conn: &rusqlite::Connection, keys: &[String]) -> bool {
    if keys.is_empty() {
        return false;
    }
    let mut wrote = false;
    if let Ok(mut ins) = conn.prepare_cached(
        "INSERT INTO deleted_tombstones (tomb_key, deleted_at)
         VALUES (?1, ?2)
         ON CONFLICT(tomb_key) DO UPDATE SET deleted_at = excluded.deleted_at",
    ) {
        for k in keys {
            let trimmed = k.trim();
            if trimmed.is_empty() || trimmed == "0" {
                continue;
            }
            let stamp = next_tombstone_clock_us();
            if ins.execute(rusqlite::params![trimmed, stamp]).is_ok() {
                wrote = true;
            }
        }
    }
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM deleted_tombstones", [], |r| r.get(0))
        .unwrap_or(0);
    if total > MAX_DELETED_TOMBSTONES as i64 {
        let _ = conn.execute(
            "DELETE FROM deleted_tombstones
             WHERE tomb_key NOT IN (
                 SELECT tomb_key FROM deleted_tombstones
                 ORDER BY deleted_at DESC
                 LIMIT ?1
             )",
            rusqlite::params![MAX_DELETED_TOMBSTONES as i64],
        );
        return true;
    }
    let _ = wrote;
    false
}

/// Thư mục dữ liệu riêng cho từng tài khoản: `<data_dir>/accounts/<uid>`.
/// Trả `None` nếu `uid` rỗng hoặc chứa ký tự không an toàn cho đường dẫn.
pub fn account_dir(data_dir: &Path, uid: &str) -> Option<PathBuf> {
    let uid = uid.trim();
    if uid.is_empty()
        || uid.len() > 64
        || !uid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    Some(data_dir.join("accounts").join(uid))
}

fn read_account_uid_from_db(path: &Path, uid_hint: Option<&str>) -> Option<String> {
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    if !is_plaintext_sqlite_file(path) {
        let key_hex = uid_hint.and_then(crate::vault::current_db_key_hex)?;
        apply_sqlcipher_key(&conn, &key_hex).ok()?;
    }
    let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
    conn.query_row(
        "SELECT value FROM settings WHERE key='account_uid'",
        [],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

fn move_sqlite_bundle(src: &Path, dst: &Path) {
    let _ = std::fs::rename(src, dst);
    for suffix in ["-wal", "-shm", "-journal"] {
        let s = PathBuf::from(format!("{}{suffix}", src.display()));
        if s.exists() {
            let d = PathBuf::from(format!("{}{suffix}", dst.display()));
            let _ = std::fs::rename(&s, &d);
        }
    }
}

/// Chuẩn bị đường dẫn DB riêng `<data_dir>/accounts/<uid>/zalo-lite.db`.
/// Nếu có `zalo-lite.db` legacy ở root:
/// - Cùng `account_uid == uid` → di dời nguyên vẹn vào thư mục tài khoản.
/// - Không có `account_uid` hoặc khác `uid` (có nguy cơ trộn lẫn lịch sử tài khoản cũ)
///   → backup sang `zalo-lite.legacy.db.bak` để tài khoản mới bắt đầu sạch 100%.
fn prepare_account_db_path(data_dir: &Path, uid: &str) -> Result<PathBuf, String> {
    let acct_dir = account_dir(data_dir, uid)
        .ok_or_else(|| format!("uid tài khoản không hợp lệ: {uid}"))?;
    std::fs::create_dir_all(&acct_dir)
        .map_err(|e| format!("tạo thư mục tài khoản {}: {e}", acct_dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(md) = std::fs::metadata(&acct_dir) {
            let mut p = md.permissions();
            p.set_mode(0o700);
            let _ = std::fs::set_permissions(&acct_dir, p);
        }
    }
    let target = acct_dir.join("zalo-lite.db");
    let legacy = data_dir.join("zalo-lite.db");
    if !target.exists() && legacy.exists() {
        let legacy_uid = read_account_uid_from_db(&legacy, Some(uid));
        if legacy_uid.as_deref() == Some(uid) {
            move_sqlite_bundle(&legacy, &target);
            eprintln!("[db] di dời DB tài khoản sang {}", target.display());
        } else {
            let mut bak = data_dir.join("zalo-lite.legacy.db.bak");
            if bak.exists() {
                bak = data_dir.join(format!("zalo-lite.legacy-{}.db.bak", now_seconds()));
            }
            move_sqlite_bundle(&legacy, &bak);
            eprintln!(
                "[db] backup DB legacy (chưa tách/khác tài khoản) sang {} -> tạo DB sạch cho uid hiện tại",
                bak.display()
            );
        }
    }
    Ok(target)
}

fn is_plaintext_sqlite_file(path: &Path) -> bool {
    use std::io::Read as _;
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut hdr = [0u8; 16];
    f.read_exact(&mut hdr).is_ok() && &hdr == b"SQLite format 3\0"
}

fn remove_sqlite_sidecars(path: &Path) {
    for suffix in ["-wal", "-shm", "-journal"] {
        let s = PathBuf::from(format!("{}{suffix}", path.display()));
        if s.exists() {
            let _ = std::fs::remove_file(&s);
        }
    }
}

fn apply_sqlcipher_key(conn: &rusqlite::Connection, key_hex: &str) -> Result<(), String> {
    let k = key_hex.trim();
    if k.len() != 64 || !k.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("khoá SQLCipher không hợp lệ (cần đúng 64 ký tự hex)".to_string());
    }
    conn.execute_batch(&format!("PRAGMA key = \"x'{k}'\";"))
        .map_err(|e| format!("áp khoá SQLCipher: {e}"))
}

/// Di trú an toàn, nguyên tử từ SQLite thường -> SQLCipher AES-256 (`sqlcipher_export`).
/// Chỉ thay file gốc sau khi kiểm tra `PRAGMA quick_check = ok` trên bản mã hoá tạm.
fn migrate_plaintext_to_sqlcipher(path: &Path, key_hex: &str) -> Result<(), String> {
    let k = key_hex.trim();
    if k.len() != 64 || !k.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("khoá SQLCipher không hợp lệ".to_string());
    }
    let tmp_path = PathBuf::from(format!("{}.enc.tmp", path.display()));
    let _ = std::fs::remove_file(&tmp_path);
    remove_sqlite_sidecars(&tmp_path);
    if let Some(parent) = tmp_path.parent() {
        crate::vault::set_dir_mode_0700(parent);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp_path)
            .map_err(|e| format!("tạo tệp DB mã hoá tạm 0600 {}: {e}", tmp_path.display()))?;
    }

    let escaped_tmp = tmp_path.to_string_lossy().replace('\'', "''");
    {
        let plain = rusqlite::Connection::open(path)
            .map_err(|e| format!("mở DB thường để mã hoá {}: {e}", path.display()))?;
        let _ = plain.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA wal_checkpoint(TRUNCATE);");
        let attach_sql = format!(
            "ATTACH DATABASE '{escaped_tmp}' AS encrypted KEY \"x'{k}'\";"
        );
        plain
            .execute_batch(&attach_sql)
            .map_err(|e| format!("attach DB mã hoá tạm: {e}"))?;
        let export_res = plain.query_row("SELECT sqlcipher_export('encrypted');", [], |_| Ok(()));
        let _ = plain.execute_batch("DETACH DATABASE encrypted;");
        if let Err(e) = export_res {
            let _ = std::fs::remove_file(&tmp_path);
            remove_sqlite_sidecars(&tmp_path);
            return Err(format!("sqlcipher_export thất bại: {e}"));
        }
    }

    // Xác minh toàn vẹn bản mã hoá tạm trước khi thay thế file gốc.
    {
        let check_conn = rusqlite::Connection::open(&tmp_path)
            .map_err(|e| format!("mở lại DB mã hoá tạm: {e}"))?;
        apply_sqlcipher_key(&check_conn, k)?;
        let qc: String = check_conn
            .query_row("PRAGMA quick_check;", [], |r| r.get(0))
            .map_err(|e| format!("quick_check DB mã hoá: {e}"))?;
        if !qc.eq_ignore_ascii_case("ok") {
            let _ = std::fs::remove_file(&tmp_path);
            remove_sqlite_sidecars(&tmp_path);
            return Err(format!("quick_check DB mã hoá không đạt: {qc}"));
        }
    }
    crate::vault::set_file_mode_0600(&tmp_path);
    remove_sqlite_sidecars(&tmp_path);

    let bak_path = PathBuf::from(format!("{}.plain.bak", path.display()));
    let _ = std::fs::remove_file(&bak_path);
    remove_sqlite_sidecars(path);
    std::fs::rename(path, &bak_path)
        .map_err(|e| format!("tạo backup trước khi đổi sang DB mã hoá: {e}"))?;
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::rename(&bak_path, path);
        return Err(format!("đổi tên DB mã hoá sang vị trí chính: {e}"));
    }
    let _ = std::fs::remove_file(&bak_path);
    crate::vault::set_file_mode_0600(path);
    eprintln!(
        "[db] đã di trú & mã hoá SQLCipher AES-256 thành công: {}",
        path.display()
    );
    Ok(())
}

fn open_connection_at(
    path: &Path,
    db_key_hex: Option<&str>,
) -> Result<rusqlite::Connection, String> {
    open_connection_at_with_timeout(path, db_key_hex, 5000)
}

fn open_connection_at_with_timeout(
    path: &Path,
    db_key_hex: Option<&str>,
    busy_ms: u64,
) -> Result<rusqlite::Connection, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("tạo thư mục dữ liệu {}: {e}", parent.display()))?;
    }

    let existed_nonempty = std::fs::metadata(path).map(|m| m.len() >= 16).unwrap_or(false);
    let was_plaintext = existed_nonempty && is_plaintext_sqlite_file(path);

    if let Some(key_hex) = db_key_hex {
        if was_plaintext {
            migrate_plaintext_to_sqlcipher(path, key_hex).map_err(|e| {
                format!(
                    "di trú sang SQLCipher thất bại cho {} (từ chối hạ cấp về plaintext): {e}",
                    path.display()
                )
            })?;
        }
    } else if existed_nonempty && !was_plaintext {
        return Err(
            "CSDL đã được mã hoá SQLCipher nhưng OS Keyring chưa sẵn sàng — hãy bật gnome-keyring/KWallet rồi thử lại."
                .to_string(),
        );
    }

    let mut conn = rusqlite::Connection::open(path)
        .map_err(|e| format!("mở {}: {e}", path.display()))?;
    if let Some(key_hex) = db_key_hex {
        apply_sqlcipher_key(&conn, key_hex)?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(busy_ms));
        // Kiểm tra mở khoá được DB SAU KHI đã đặt `busy_timeout`; CHỈ dời DB cũ sang `.locked-*.bak`
        // khi mã lỗi thực sự là `ErrorCode::NotADatabase` (`SQLITE_NOTADB` — sai khoá giải mã).
        // Với `SQLITE_BUSY` / `SQLITE_LOCKED` / lỗi IO, trả `Err` ngay, tuyệt đối không rename/xoá DB!
        if existed_nonempty {
            match conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)) {
                Ok(_) => {}
                Err(rusqlite::Error::SqliteFailure(err, _))
                    if err.code == rusqlite::ErrorCode::NotADatabase =>
                {
                    drop(conn);
                    let locked_bak = PathBuf::from(format!(
                        "{}.locked-{}.bak",
                        path.display(),
                        now_seconds()
                    ));
                    move_sqlite_bundle(path, &locked_bak);
                    eprintln!(
                        "[db] không mở khoá được DB mã hoá cũ (SQLITE_NOTADB — có thể Keyring đã bị đặt lại); \
                         đã cất bản cũ sang {} và khởi tạo DB mới",
                        locked_bak.display()
                    );
                    conn = rusqlite::Connection::open(path)
                        .map_err(|e| format!("tạo lại DB mã hoá {}: {e}", path.display()))?;
                    apply_sqlcipher_key(&conn, key_hex)?;
                    let _ = conn.busy_timeout(std::time::Duration::from_millis(busy_ms));
                }
                Err(e) => {
                    return Err(format!("không thể truy cập DB mã hoá {}: {e}", path.display()));
                }
            }
        }
    } else {
        let _ = conn.busy_timeout(std::time::Duration::from_millis(busy_ms));
        if existed_nonempty {
            if let Err(e) =
                conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
            {
                return Err(format!("không thể truy cập DB {}: {e}", path.display()));
            }
        }
    }

    // Tối ưu tốc độ đọc/ghi đồng thời + giữ page B-tree đã giải mã SQLCipher nóng trong RAM (24 MiB):
    let _ = conn.execute_batch(&format!(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -24000;
         PRAGMA mmap_size = 0;
         PRAGMA busy_timeout = {busy_ms};"
    ));
    conn.set_prepared_statement_cache_capacity(64);
    crate::vault::set_file_mode_0600(path);
    init_schema(&conn)?;
    Ok(conn)
}

fn open_read_connection_at(
    path: &Path,
    db_key_hex: Option<&str>,
    cache_kib: i32,
) -> Option<rusqlite::Connection> {
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    if let Some(key_hex) = db_key_hex {
        if apply_sqlcipher_key(&conn, key_hex).is_err() {
            return None;
        }
    }
    let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
    let _ = conn.execute_batch(&format!(
        "PRAGMA query_only = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -{cache_kib};
         PRAGMA mmap_size = 0;
         PRAGMA busy_timeout = 5000;"
    ));
    conn.set_prepared_statement_cache_capacity(64);
    // Đảm bảo kết nối đọc giải mã được bảng trước khi trả về.
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
        .ok()?;
    Some(conn)
}

fn init_schema(conn: &rusqlite::Connection) -> Result<(), String> {
    conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                thread_id TEXT NOT NULL,
                direction TEXT NOT NULL,
                sender TEXT,
                text TEXT NOT NULL,
                ts INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS user_names (
                uid TEXT PRIMARY KEY,
                name TEXT NOT NULL
            );
            -- Registry hội thoại đã đồng bộ (sync-v2 / preload / cache). Không
            -- chứa secret; `last_text` chỉ là preview ngắn hiển thị sidebar.
            CREATE TABLE IF NOT EXISTS conversations (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL DEFAULT '',
                avatar TEXT NOT NULL DEFAULT '',
                conv_type TEXT NOT NULL DEFAULT 'unknown',
                hidden INTEGER NOT NULL DEFAULT 0,
                muted INTEGER NOT NULL DEFAULT 0,
                pinned INTEGER NOT NULL DEFAULT 0,
                unread INTEGER NOT NULL DEFAULT 0,
                last_ts INTEGER NOT NULL DEFAULT 0,
                last_msg_id TEXT NOT NULL DEFAULT '',
                last_cli_msg_id TEXT NOT NULL DEFAULT '',
                last_text TEXT NOT NULL DEFAULT '',
                last_msg_type TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            -- Watermark trạng thái Đã nhận / Đã xem của từng người nhận theo hội thoại
            -- (đối chiếu theo mốc globalMsgId cao nhất của từng thành viên).
            CREATE TABLE IF NOT EXISTS conv_msg_status (
                thread_id TEXT NOT NULL,
                uid TEXT NOT NULL,
                seen_msg_id INTEGER NOT NULL DEFAULT 0,
                deliver_msg_id INTEGER NOT NULL DEFAULT 0,
                updated_ts INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (thread_id, uid)
            );
            -- Bảng Todo cục bộ (fallback minh bạch khi tài khoản đã chuyển sang task.chat.zalo.me và board-wpa trả -69).
            CREATE TABLE IF NOT EXISTS local_todos (
                id TEXT PRIMARY KEY,
                content TEXT NOT NULL,
                done INTEGER NOT NULL DEFAULT 0,
                thread_id TEXT NOT NULL DEFAULT '',
                due_ms INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT 0
            );
            -- Watermark đồng bộ tăng dần (diff sync) theo partition_key của từng hội thoại.
            CREATE TABLE IF NOT EXISTS sync_watermarks (
                partition_key TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL DEFAULT '',
                synced_min_ts INTEGER NOT NULL DEFAULT 0,
                synced_max_ts INTEGER NOT NULL DEFAULT 0,
                full_synced INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            -- Sổ cái các sự kiện reaction (chống đếm trùng action_id qua restart & giữ lại
            -- cả các reaction đến trước khi tin nhắn tương ứng được đồng bộ vào `messages`).
            CREATE TABLE IF NOT EXISTS reaction_actions (
                action_id TEXT PRIMARY KEY,
                msg_id TEXT NOT NULL DEFAULT '',
                cli_msg_id TEXT NOT NULL DEFAULT '',
                icon TEXT NOT NULL DEFAULT '',
                uid TEXT NOT NULL DEFAULT '',
                removed INTEGER NOT NULL DEFAULT 0,
                ts INTEGER NOT NULL DEFAULT 0
            );
            -- Chỉ mục tệp/media đã lưu cục bộ theo từng tài khoản (`accounts/<uid>/files/...`)
            -- để chống đụng tên, tái sử dụng khi đổi token CDN và quản lý dung lượng từng hội thoại.
            CREATE TABLE IF NOT EXISTS local_files (
                file_key TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL DEFAULT '',
                msg_id TEXT NOT NULL DEFAULT '',
                kind TEXT NOT NULL DEFAULT 'file',
                file_name TEXT NOT NULL DEFAULT '',
                local_path TEXT NOT NULL DEFAULT '',
                size_bytes INTEGER NOT NULL DEFAULT 0,
                downloaded_at INTEGER NOT NULL DEFAULT 0,
                last_accessed_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_lf_thread ON local_files(thread_id);
            CREATE INDEX IF NOT EXISTS idx_lf_kind ON local_files(kind);
            -- Bảng tombstone tin nhắn đã xoá cắt tỉa theo thời gian xoá `deleted_at DESC`
            -- (thay thế mảng JSON `settings['deleted_msg_ids']` từng sắp xếp sai theo `.len()`).
            CREATE TABLE IF NOT EXISTS deleted_tombstones (
                tomb_key TEXT PRIMARY KEY,
                deleted_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_deleted_tombstones_at ON deleted_tombstones(deleted_at DESC);",
        )
        .map_err(|e| e.to_string())?;
        // Di trú 1 lần mảng `settings['deleted_msg_ids']` cũ sang bảng `deleted_tombstones`.
        if let Ok(raw_legacy_del) = conn.query_row(
            "SELECT value FROM settings WHERE key = 'deleted_msg_ids'",
            [],
            |r| r.get::<_, String>(0),
        ) {
            if let Ok(legacy_list) = serde_json::from_str::<Vec<String>>(&raw_legacy_del) {
                let _ = record_deleted_tombstones_in_conn(conn, &legacy_list);
            }
            let _ = conn.execute("DELETE FROM settings WHERE key = 'deleted_msg_ids'", []);
        }
        // Nâng cấp tự động bảng `reaction_actions` cũ (chỉ có 1 cột `action_id`):
        // tạo lại đủ 7 cột + làm sạch `messages.reactions` cũ bị đếm kép để tổng hợp lại chính xác từ luồng sự kiện 610/611.
        let ra_has_msg_id: bool = conn
            .prepare("PRAGMA table_info(reaction_actions)")
            .and_then(|mut s| {
                let cols: Vec<String> = s
                    .query_map([], |r| r.get::<_, String>(1))?
                    .filter_map(Result::ok)
                    .collect();
                Ok(cols.iter().any(|c| c == "msg_id"))
            })
            .unwrap_or(true);
        if !ra_has_msg_id {
            let _ = conn.execute_batch(
                "DROP TABLE IF EXISTS reaction_actions;
                 CREATE TABLE reaction_actions (
                     action_id TEXT PRIMARY KEY,
                     msg_id TEXT NOT NULL DEFAULT '',
                     cli_msg_id TEXT NOT NULL DEFAULT '',
                     icon TEXT NOT NULL DEFAULT '',
                     uid TEXT NOT NULL DEFAULT '',
                     removed INTEGER NOT NULL DEFAULT 0,
                     ts INTEGER NOT NULL DEFAULT 0
                 );
                 UPDATE messages SET reactions = NULL;",
            );
        }
        let _ = conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_ra_msg ON reaction_actions(msg_id);
             CREATE INDEX IF NOT EXISTS idx_ra_cli ON reaction_actions(cli_msg_id);",
        );
        // Dọn dẹp bản ghi trùng lịch sử do bản cũ lưu cả `actionId` (`18...` từ WS 612)
        // lẫn `msgId` (`85...` từ queue 610/611) cho cùng 1 lượt thả cảm xúc, rồi tính lại `messages.reactions`.
        {
            let affected: Vec<(String, String)> = conn
                .prepare(
                    "SELECT DISTINCT a.msg_id, a.cli_msg_id FROM reaction_actions a
                     WHERE a.action_id LIKE '18%'
                       AND EXISTS (
                           SELECT 1 FROM reaction_actions b
                           WHERE b.msg_id = a.msg_id
                             AND b.uid = a.uid
                             AND b.icon = a.icon
                             AND b.removed = a.removed
                             AND b.action_id NOT LIKE '18%'
                       )",
                )
                .and_then(|mut s| {
                    Ok(s.query_map([], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })?
                    .filter_map(Result::ok)
                    .collect())
                })
                .unwrap_or_default();
            if !affected.is_empty() {
                let _ = conn.execute(
                    "DELETE FROM reaction_actions
                     WHERE action_id LIKE '18%'
                       AND EXISTS (
                           SELECT 1 FROM reaction_actions b
                           WHERE b.msg_id = reaction_actions.msg_id
                             AND b.uid = reaction_actions.uid
                             AND b.icon = reaction_actions.icon
                             AND b.removed = reaction_actions.removed
                             AND b.action_id NOT LIKE '18%'
                       )",
                    [],
                );
                for (mid, cid) in affected {
                    if let Some(map) = Db::recompute_reactions_from_ledger(conn, &mid, &cid) {
                        let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
                        let _ = update_message_reactions_by_ids(conn, &mid, &cid, &json);
                    }
                }
            }
        }
        // Cột thêm sau (bản cũ chưa có): lỗi "duplicate column" thì bỏ qua.
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN msg_id TEXT", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN cli_msg_id TEXT", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN starred INTEGER NOT NULL DEFAULT 0", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN msg_type TEXT", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN content TEXT", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN reactions TEXT", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN trashed INTEGER NOT NULL DEFAULT 0", []);
        let _ = conn.execute(
            "ALTER TABLE messages ADD COLUMN sender_uid TEXT NOT NULL DEFAULT ''",
            [],
        );
        // Mốc "đã đọc" của hội thoại (read watermark) — nguồn tính số chưa đọc.
        // last_seen_ts = ts tin cuối người dùng đã xem; tin `them` có ts lớn hơn
        // mốc này (hoặc lớn hơn mốc server từ `clearUnreads`) là tin chưa đọc.
        let _ = conn.execute(
            "ALTER TABLE conversations ADD COLUMN last_seen_ts INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE conversations ADD COLUMN last_seen_msg_id TEXT NOT NULL DEFAULT ''",
            [],
        );
        // Sĩ số nhóm biết từ `getlg/v3`/`getmg-v2` — hiển thị "N thành viên"
        // ngay cả khi chưa mở panel thông tin (0 = chưa biết).
        let _ = conn.execute(
            "ALTER TABLE conversations ADD COLUMN member_count INTEGER NOT NULL DEFAULT 0",
            [],
        );
        // Mật mã ẩn hội thoại (cục bộ, 4 chữ số): salt + hash MD5 tách riêng để
        // không lưu plaintext; rỗng = chưa đặt (hội thoại ẩn không hiện ở search).
        let _ = conn.execute(
            "ALTER TABLE conversations ADD COLUMN pin_salt TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE conversations ADD COLUMN pin_hash TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE conversations ADD COLUMN member_avatars TEXT NOT NULL DEFAULT ''",
            [],
        );
        // Dọn các index thừa/chồng chéo:
        // - `idx_messages_thread`: trùng 100% tiền tố với `idx_messages_thread_ts_id`.
        // - `idx_messages_thread_msgid` (~50MB) & `idx_messages_thread_climid` (~57MB): trùng vai trò với
        //   `idx_messages_msgid_only` / `idx_messages_climid_only` (msg_id & cli_msg_id duy nhất toàn cục).
        let _ = conn.execute("DROP INDEX IF EXISTS idx_messages_thread", []);
        let _ = conn.execute("DROP INDEX IF EXISTS idx_messages_thread_msgid", []);
        let _ = conn.execute("DROP INDEX IF EXISTS idx_messages_thread_climid", []);
        // Index gọn, kiểm chứng `EXPLAIN QUERY PLAN`: dùng `WHERE col IS NOT NULL` (không thêm `!= ''`
        // hay `!= 'webchat'` để bộ chứng minh partial index của SQLite luôn chọn cho mọi `msg_type = '...'`!).
        let partial_idx_v2 = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'partial_idx_v2'",
                [],
                |r| r.get::<_, String>(0),
            )
            .map(|v| v == "1")
            .unwrap_or(false);
        if !partial_idx_v2 {
            let _ = conn.execute("DROP INDEX IF EXISTS idx_messages_thread_type_ts", []);
        }
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_msgid_only ON messages(msg_id) WHERE msg_id IS NOT NULL",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_climid_only ON messages(cli_msg_id) WHERE cli_msg_id IS NOT NULL",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_thread_type_ts ON messages(thread_id, msg_type, ts DESC) WHERE msg_type IS NOT NULL",
            [],
        );
        if !partial_idx_v2 {
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES ('partial_idx_v2', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                [],
            );
        }
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_thread_ts_id ON messages(thread_id, ts DESC, id DESC)",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_sender ON messages(sender)",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_sender_uid ON messages(sender_uid)",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_ts ON messages(ts DESC)",
            [],
        );
        let _ = conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_me_active_thread ON messages(thread_id) WHERE direction = 'me' AND COALESCE(trashed, 0) = 0",
            [],
        );
        // Backfill 1 lần `sender_uid` từ cột `sender` cho các dòng còn giữ UID số hoặc globalId 32 ký tự.
        let sender_uid_done = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'sender_uid_v1'",
                [],
                |r| r.get::<_, String>(0),
            )
            .map(|v| v == "1")
            .unwrap_or(false);
        if !sender_uid_done {
            let _ = conn.execute(
                "UPDATE messages
                 SET sender_uid = trim(sender)
                 WHERE sender_uid = ''
                   AND sender IS NOT NULL
                   AND trim(sender) != ''
                   AND trim(sender) != '0'
                   AND (
                       (length(trim(sender)) >= 4 AND trim(sender) NOT GLOB '*[^0-9]*')
                       OR (length(trim(sender)) = 32 AND trim(sender) NOT GLOB '*[^0-9A-Za-z]*')
                   )",
                [],
            );
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES ('sender_uid_v1', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                [],
            );
        }
        // Chỉ chạy 5 bước dọn dẹp toàn bảng 1 lần cho DB lớn (> 2.000 tin) để khởi động tức thì (< 20ms).
        // DB nhỏ / test luôn chạy đầy đủ để bảo đảm tương thích test migration.
        let msg_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap_or(0);
        let maint_done: bool = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'db_maint_done_v1'",
                [],
                |r| r.get::<_, String>(0),
            )
            .map(|v| v == "1")
            .unwrap_or(false);
        if msg_count == 0 {
            // DB mới khởi tạo đã có sẵn lược đồ + partial index v2 và nén `propertyExt` ngay khi ghi:
            // đánh dấu sẵn `db_maint_done_v1` & `db_opt_v2` để không kích hoạt quét toàn bảng/VACUUM thừa
            // ở lần mở lại ứng dụng sau khi đồng bộ hàng trăm nghìn tin nhắn.
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES ('db_maint_done_v1', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                [],
            );
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES ('db_opt_v2', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                [],
            );
        } else if msg_count <= 2000 || !maint_done {
            cleanup_duplicate_messages(conn);
            cleanup_recalled_notices(conn);
            cleanup_delete_notices(conn);
            prune_empty_synced_conversations_in_conn(conn);
            repair_synced_message_labels_in_conn(conn);
            if msg_count > 2000 {
                let _ = conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('db_maint_done_v1', '1')
                     ON CONFLICT(key) DO UPDATE SET value = '1'",
                    [],
                );
            }
        }
        // Chỉ mục tìm kiếm toàn văn FTS5 v2 (external-content gồm cả `text` lẫn `thread_id`,
        // hỗ trợ giao cắt thẳng `thread_id` + tiếng Việt có dấu & không dấu trong < 2ms).
        let fts_v2_schema = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'fts5_schema_v2'",
                [],
                |r| r.get::<_, String>(0),
            )
            .map(|v| v == "1")
            .unwrap_or(false);
        if !fts_v2_schema {
            let _ = conn.execute_batch(
                "DROP TRIGGER IF EXISTS messages_ai;
                 DROP TRIGGER IF EXISTS messages_ad;
                 DROP TRIGGER IF EXISTS messages_au;
                 DROP TRIGGER IF EXISTS messages_fts_bg_ad;
                 DROP TRIGGER IF EXISTS messages_fts_bg_au;
                 DROP TABLE IF EXISTS messages_fts;
                 DELETE FROM settings WHERE key IN ('fts5_ready_v1', 'fts5_ready_v2', 'fts5_cursor_id');",
            );
        }
        let _ = conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                text,
                thread_id,
                content='messages',
                content_rowid='id',
                tokenize='unicode61 remove_diacritics 2'
            );",
        );
        if !fts_v2_schema {
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES ('fts5_schema_v2', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                [],
            );
        }
        // Chống tuyệt đối lỗi `SQLITE_CORRUPT_VTAB` do chèn trùng `rowid` vào external-content FTS5:
        // - Khi `fts5_ready_v2 == '1'` (hoặc DB nhỏ <= 5.000 tin rebuild ngay): bật bộ trigger chính `messages_ai/ad/au`.
        // - Khi `fts5_ready_v2 != '1'` (DB lớn > 5.000 tin đang chờ/resume `backfill_fts5_background`):
        //   GỠ BỎ `messages_ai/ad/au` để 0% trigger chạy chồng lên vùng `id > fts5_cursor_id`; chỉ giữ
        //   trigger bảo vệ vùng đã quét `id <= fts5_cursor_id`, và tạo lại `messages_ai/ad/au` nguyên tử ở bước chốt cuối!
        if msg_count <= 5000 {
            if !load_partial_idx_ready_from_conn(conn) {
                for ddl in PARTIAL_INDEX_DDLS {
                    let _ = conn.execute(ddl, []);
                }
                let _ = conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('partial_idx_v1', '1')
                     ON CONFLICT(key) DO UPDATE SET value = '1'",
                    [],
                );
            }
            let _ = conn.execute_batch(FTS5_DROP_BG_TRIGGERS_DDL);
            if !load_fts_ready_from_conn(conn)
                && conn
                    .execute("INSERT INTO messages_fts(messages_fts) VALUES('rebuild')", [])
                    .is_ok()
            {
                let _ = conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('fts5_ready_v2', '1')
                     ON CONFLICT(key) DO UPDATE SET value = '1'",
                    [],
                );
                let _ = conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('fts5_cursor_id', '0')
                     ON CONFLICT(key) DO UPDATE SET value = '0'",
                    [],
                );
            }
            let _ = conn.execute_batch(FTS5_CREATE_MAIN_TRIGGERS_DDL);
        } else if load_fts_ready_from_conn(conn) {
            let _ = conn.execute_batch(FTS5_DROP_BG_TRIGGERS_DDL);
            let _ = conn.execute_batch(FTS5_CREATE_MAIN_TRIGGERS_DDL);
        } else {
            let _ = conn.execute_batch(FTS5_DROP_MAIN_TRIGGERS_DDL);
            let cur: i64 = conn
                .query_row(
                    "SELECT value FROM settings WHERE key = 'fts5_cursor_id'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            if cur <= 0 {
                let _ = conn.execute(
                    "INSERT INTO messages_fts(messages_fts) VALUES('delete-all')",
                    [],
                );
                let _ = conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('fts5_cursor_id', '0')
                     ON CONFLICT(key) DO UPDATE SET value = '0'",
                    [],
                );
            }
            let _ = conn.execute_batch(FTS5_CREATE_BG_TRIGGERS_DDL);
        }

        // Đảm bảo bảng thống kê phân phối chỉ mục `sqlite_stat1` luôn sẵn sàng để Query Planner
        // chọn `idx_messages_msgid_only` / `idx_messages_climid_only` (O(log N)) thay vì quét theo `thread_id`.
        let analyzed_done = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'analyzed_v1'",
                [],
                |r| r.get::<_, String>(0),
            )
            .map(|v| v == "1")
            .unwrap_or(false);
        let stat1_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_stat1", [], |r| r.get(0))
            .unwrap_or(0);
        if msg_count > 0 && (!analyzed_done || stat1_rows == 0) {
            let _ = conn.execute_batch("PRAGMA analysis_limit = 1000; ANALYZE;");
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES ('analyzed_v1', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                [],
            );
        }
    Ok(())
}

/// Bản ghi tin nhắn chuẩn hoá sẵn để lưu hàng loạt trong 1 transaction SQLite (`save_sync_partition_batch`).
#[derive(Clone, Debug, Default)]
pub struct SyncMsgRow {
    pub direction: String,
    pub sender: String,
    pub sender_uid: String,
    pub text: String,
    pub ts: i64,
    pub msg_id: Option<String>,
    pub cli_msg_id: Option<String>,
    pub msg_type: String,
    pub content: String,
    pub recall_ids: Vec<String>,
    pub delete_ids: Vec<String>,
}

/// Hỗ trợ truyền chiều tin nhắn dạng chuỗi (`"me"`, `"them"`) hoặc `bool` (`from_me`).
pub trait AsMsgDirection {
    fn as_msg_direction(&self) -> &str;
}

impl AsMsgDirection for str {
    #[inline]
    fn as_msg_direction(&self) -> &str {
        self
    }
}

impl AsMsgDirection for &str {
    #[inline]
    fn as_msg_direction(&self) -> &str {
        self
    }
}

impl AsMsgDirection for String {
    #[inline]
    fn as_msg_direction(&self) -> &str {
        self.as_str()
    }
}

impl AsMsgDirection for &String {
    #[inline]
    fn as_msg_direction(&self) -> &str {
        self.as_str()
    }
}

impl AsMsgDirection for bool {
    #[inline]
    fn as_msg_direction(&self) -> &str {
        if *self { "me" } else { "them" }
    }
}

/// Cập nhật preview & metadata hội thoại đi kèm partition đồng bộ (chạy trong cùng transaction).
#[derive(Clone, Debug)]
pub struct SyncConvUpdate {
    pub conv_type: String,
    pub name: String,
    pub hint_oa: bool,
    pub last_label: String,
    pub last_msg_type: String,
    pub last_ts: i64,
    pub last_msg_id: String,
    pub last_cli_msg_id: String,
}

/// Loại bỏ trường `propertyExt` chỉ chứa telemetry mặc định của Zalo (`shouldParseLinkOrContact`,
/// `sSrcType`, thống kê `emoji`…) vốn không hề dùng ở UI và chiếm ~57MB trên 600K+ tin chữ.
/// GIỮ NGUYÊN 100% nếu `propertyExt` chứa `mentions` hoặc `decorInfo` (kiểu chữ/nhắc tên).
pub fn compact_message_content(content: &str) -> String {
    if content.is_empty() || !content.contains("propertyExt") {
        return content.to_string();
    }
    let Ok(mut val) = serde_json::from_str::<Value>(content) else {
        return content.to_string();
    };
    let Some(obj) = val.as_object_mut() else {
        return content.to_string();
    };
    let keep_prop = obj
        .get("propertyExt")
        .map(|p| {
            let s = p.to_string();
            s.contains("mentions") || s.contains("decorInfo")
        })
        .unwrap_or(false);
    if !keep_prop {
        obj.remove("propertyExt");
    } else {
        return content.to_string();
    }
    if obj.is_empty() {
        String::new()
    } else {
        val.to_string()
    }
}

/// Kiểm tra ID tin nhắn (`msg_id` / `cli_msg_id`) có hợp lệ để dedupe hay không.
fn valid_msg_id(id: Option<&str>) -> Option<&str> {
    id.map(str::trim).filter(|s| !s.is_empty() && *s != "0")
}

/// Các nhãn media/placeholder chung chung — nhiều ảnh/file/sticker khác nhau có thể
/// gửi trong cùng 1 giây/ms nên KHÔNG dedupe thuần theo `(ts, direction, text)`.
fn is_generic_media_label(text: &str) -> bool {
    matches!(
        text.trim(),
        "" | "[Ảnh]"
            | "[Tệp]"
            | "[Sticker]"
            | "[Video]"
            | "[Tin nhắn]"
            | "[Tin nhắn thoại]"
            | "[GIF]"
            | "[Danh thiếp]"
            | "[Liên kết]"
            | "[Vị trí]"
            | "[Hình vẽ]"
            | "[Cuộc gọi]"
    )
}

fn content_dedupe_prefix(content: &str) -> String {
    content.trim().chars().take(96).collect()
}

fn looks_like_raw_uid_or_gid(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t == "0" {
        return false;
    }
    (t.len() >= 4 && t.bytes().all(|b| b.is_ascii_digit()))
        || crate::chat::looks_like_global_id(t)
        || (t.len() == 32 && t.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn infer_sender_uid(direction: &str, sender: &str, explicit_uid: &str, content: &str) -> String {
    let exp = explicit_uid.trim();
    if !exp.is_empty() && exp != "0" {
        return exp.to_string();
    }
    if looks_like_raw_uid_or_gid(sender) {
        return sender.trim().to_string();
    }
    if direction != "me"
        && !content.is_empty()
        && (content.contains("uidFrom") || content.contains("senderUid"))
    {
        if let Ok(v) = serde_json::from_str::<Value>(content) {
            for key in ["senderUid", "uidFrom"] {
                if let Some(val) = v.get(key) {
                    let s = match val {
                        Value::String(st) => st.trim().to_string(),
                        Value::Number(n) => n.to_string(),
                        _ => String::new(),
                    };
                    if !s.is_empty() && s != "0" {
                        return s;
                    }
                }
            }
        }
    }
    String::new()
}

/// Tạo payload JSON bảo toàn nội dung gốc (`orig_text`, `orig_type`, `orig_content`) cho tính năng Anti-Recall.
fn build_recalled_content(orig_type: &str, orig_text: &str, orig_content: &str) -> String {
    if orig_type == "chat.undo" || orig_type == "recall" {
        if orig_content.contains("\"orig_text\"")
            || orig_content.contains("\"orig_content\"")
            || orig_content.contains("\"orig_type\"")
        {
            return orig_content.to_string();
        }
        if !orig_text.trim().is_empty() && orig_text.trim() != "Tin nhắn đã được thu hồi" {
            return serde_json::json!({
                "recalled": true,
                "orig_text": orig_text,
                "orig_type": orig_type,
                "orig_content": orig_content,
            })
            .to_string();
        }
        return if orig_content.trim().is_empty() {
            "{\"recalled\":true}".to_string()
        } else {
            orig_content.to_string()
        };
    }
    serde_json::json!({
        "recalled": true,
        "orig_text": orig_text,
        "orig_type": orig_type,
        "orig_content": orig_content,
    })
    .to_string()
}

/// Định vị `messages.id` qua truy vấn đơn cột `msg_id = ?1` và `cli_msg_id = ?1`
/// để SQLite luôn dùng `idx_messages_msgid_only` / `idx_messages_climid_only` trong `O(log N)` (0% `SCAN messages`).
fn find_message_rowids_by_ids(conn: &rusqlite::Connection, mid: &str, cid: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut keys: Vec<&str> = Vec::with_capacity(2);
    let m = mid.trim();
    if !m.is_empty() && m != "0" {
        keys.push(m);
    }
    let c = cid.trim();
    if !c.is_empty() && c != "0" && !keys.contains(&c) {
        keys.push(c);
    }
    if keys.is_empty() {
        return out;
    }
    if let Ok(mut st_m) = conn.prepare_cached("SELECT id FROM messages WHERE msg_id = ?1") {
        for &k in &keys {
            if let Ok(rows) = st_m.query_map(rusqlite::params![k], |r| r.get::<_, i64>(0)) {
                for id in rows.flatten() {
                    if !out.contains(&id) {
                        out.push(id);
                    }
                }
            }
        }
    }
    if let Ok(mut st_c) = conn.prepare_cached("SELECT id FROM messages WHERE cli_msg_id = ?1") {
        for &k in &keys {
            if let Ok(rows) = st_c.query_map(rusqlite::params![k], |r| r.get::<_, i64>(0)) {
                for id in rows.flatten() {
                    if !out.contains(&id) {
                        out.push(id);
                    }
                }
            }
        }
    }
    out
}

fn update_message_reactions_by_ids(
    conn: &rusqlite::Connection,
    mid: &str,
    cid: &str,
    json: &str,
) -> bool {
    let ids = find_message_rowids_by_ids(conn, mid, cid);
    if ids.is_empty() {
        return true;
    }
    let Ok(mut st) = conn.prepare_cached("UPDATE messages SET reactions = ?1 WHERE id = ?2") else {
        return false;
    };
    let mut ok = true;
    for id in ids {
        if st.execute(rusqlite::params![json, id]).is_err() {
            ok = false;
        }
    }
    ok
}

fn content_mentions_uid(content: &str, uid: &str) -> bool {
    if content.is_empty() || (!content.contains("uid") && !content.contains("mentions")) {
        return false;
    }
    let target = uid.trim();
    let check_arr = |arr: &[Value]| -> bool {
        for item in arr {
            let item_uid = match item.get("uid") {
                Some(Value::String(s)) => s.trim().to_string(),
                Some(Value::Number(n)) => n.to_string(),
                _ => String::new(),
            };
            if item_uid == "-1" || (!target.is_empty() && item_uid == target) {
                return true;
            }
        }
        false
    };
    if let Ok(v) = serde_json::from_str::<Value>(content) {
        if let Some(arr) = v.get("mentions").and_then(Value::as_array) {
            if check_arr(arr) {
                return true;
            }
        }
        if let Some(pm) = v.pointer("/propertyExt/mentions") {
            match pm {
                Value::Array(arr) if check_arr(arr) => return true,
                Value::String(s) => {
                    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(s) {
                        if check_arr(&arr) {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if content.contains("\"uid\":\"-1\"")
        || content.contains("\"uid\": \"-1\"")
        || content.contains("\"uid\":-1")
        || content.contains("\"uid\": -1")
        || content.contains("\\\"uid\\\":\\\"-1\\\"")
    {
        return true;
    }
    if !target.is_empty() {
        return content.contains(&format!("\"uid\":\"{target}\""))
            || content.contains(&format!("\"uid\": \"{target}\""))
            || content.contains(&format!("\"uid\":{target}"))
            || content.contains(&format!("\"uid\": {target}"))
            || content.contains(&format!("\\\"uid\\\":\\\"{target}\\\""));
    }
    false
}

impl Db {
    /// UID tài khoản sở hữu phiên DB hiện tại (`None` khi chưa gắn tài khoản hoặc đã `switch_to_empty`).
    pub fn current_owner_uid(&self) -> Option<String> {
        self.owner_uid
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .filter(|s| !s.trim().is_empty())
    }

    /// Thế hệ kết nối DB hiện hành (tăng đơn điệu mỗi lần chuyển tài khoản / đăng xuất).
    pub fn current_db_gen(&self) -> u64 {
        self.db_gen.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Kiểm tra nhanh DB hiện tại có còn thuộc về `expected_uid` hay không (chốt chặn `[CRIT-02]`).
    pub fn matches_owner(&self, expected_uid: &str) -> bool {
        !expected_uid.trim().is_empty()
            && self.current_owner_uid().as_deref() == Some(expected_uid.trim())
    }

    /// Chạy `PRAGMA optimize;` best-effort trên kết nối writer để cập nhật thống kê Query Planner.
    pub fn run_pragma_optimize(&self) {
        if let Ok(conn) = self.lock() {
            let _ = conn.execute_batch("PRAGMA optimize;");
        }
    }

    /// Tạm gỡ trigger FTS5 sống (`messages_ai/ad/au`) khi bắt đầu đồng bộ hàng loạt nhiều tin
    /// (đặc biệt trên DB mới xoá sạch `msg_count <= 5.000` vốn có trigger bật sẵn), giữ lại
    /// `fts5_cursor_id = MAX(id)` + trigger bảo vệ vùng cũ rồi để `resume_fts5_after_bulk_sync`
    /// backfill nền nhẹ sau khi sync hoàn tất.
    pub fn pause_fts5_for_bulk_sync(&self) {
        use std::sync::atomic::Ordering;
        // Luôn báo dừng luồng `db-fts5-backfill` đang chạy nền (kể cả khi `fts_ready` đã là `false`)
        // để tránh tranh chấp khoá writer SQLite và ghim 100% CPU khi đồng bộ lại sau sự cố.
        self.fts_backfill_paused.store(true, Ordering::Release);
        if !self.fts_ready.load(Ordering::Acquire) {
            return;
        }
        let Ok(mut conn) = self.lock() else {
            return;
        };
        if !load_fts_ready_from_conn(&conn) {
            self.fts_ready.store(false, Ordering::Release);
            return;
        }
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) else {
            return;
        };
        let max_id: i64 = tx
            .query_row("SELECT COALESCE(MAX(id), 0) FROM messages", [], |r| r.get(0))
            .unwrap_or(0);
        if tx.execute_batch(FTS5_DROP_MAIN_TRIGGERS_DDL).is_err() {
            return;
        }
        if tx
            .execute(
                "INSERT INTO settings (key, value) VALUES ('fts5_cursor_id', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![max_id.to_string()],
            )
            .is_err()
        {
            return;
        }
        if tx
            .execute(
                "INSERT INTO settings (key, value) VALUES ('fts5_ready_v2', '0')
                 ON CONFLICT(key) DO UPDATE SET value = '0'",
                [],
            )
            .is_err()
        {
            return;
        }
        let _ = tx.execute_batch(FTS5_CREATE_BG_TRIGGERS_DDL);
        if tx.commit().is_ok() {
            self.fts_ready.store(false, Ordering::Release);
        }
    }

    /// Chạy `ANALYZE` (lấy mẫu tối đa 1.000 dòng/index trong < 30ms) + `PRAGMA optimize`
    /// rồi khôi phục FTS5 nền sau khi đồng bộ kết thúc.
    pub fn resume_fts5_after_bulk_sync(&self) {
        self.fts_backfill_paused
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if let Ok(conn) = self.lock() {
            let _ = conn.execute_batch("PRAGMA analysis_limit = 1000; ANALYZE; PRAGMA optimize;");
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES ('analyzed_v1', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                [],
            );
        }
        self.backfill_fts5_background();
    }

    /// Tìm `(msg_type, text, content)` của một tin nhắn theo `msg_id` hoặc `cli_msg_id`
    /// trong đúng hội thoại (dùng index O(log N) `idx_messages_msgid_only` / `idx_messages_climid_only`).
    /// Quét nhanh các hội thoại đang có tin chưa đọc trong SQLite để khôi phục danh sách hội thoại
    /// có nhắc tên mình (`mentions[].uid == my_uid` hoặc `-1` `@All` trong nhóm) sau khi khởi động lại.
    pub fn unread_mention_thread_ids(
        &self,
        my_uid: &str,
        unread_threads: &[(String, i64, bool)],
    ) -> Vec<String> {
        let uid = my_uid.trim();
        if uid.is_empty() || unread_threads.is_empty() {
            return Vec::new();
        }
        fn content_mentions_uid(content: &str, my_uid: &str, is_group: bool) -> bool {
            let trimmed = content.trim();
            if !trimmed.starts_with('{') || !trimmed.contains("mentions") {
                return false;
            }
            let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
                return false;
            };
            let check_arr = |arr: &[Value]| -> bool {
                arr.iter().any(|item| {
                    let su = match item.get("uid") {
                        Some(Value::String(s)) => s.trim().to_string(),
                        Some(Value::Number(n)) => n.to_string(),
                        _ => String::new(),
                    };
                    su == my_uid || (is_group && su == "-1")
                })
            };
            if let Some(arr) = v.get("mentions").and_then(Value::as_array) {
                if check_arr(arr) {
                    return true;
                }
            }
            if let Some(s) = v.get("mentions").and_then(Value::as_str) {
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(s.trim()) {
                    if check_arr(&arr) {
                        return true;
                    }
                }
            }
            if let Some(pext) = v.get("propertyExt") {
                if let Some(arr) = pext.get("mentions").and_then(Value::as_array) {
                    if check_arr(arr) {
                        return true;
                    }
                }
            }
            false
        }

        self.with_read(|conn| {
            let Ok(mut stmt) = conn.prepare(
                "SELECT COALESCE(content, '')
                 FROM messages
                 WHERE thread_id = ?1
                   AND direction != 'me'
                   AND COALESCE(msg_type, '') != 'chat.undo'
                 ORDER BY ts DESC, id DESC
                 LIMIT ?2",
            ) else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for (tid, unread_cnt, is_group) in unread_threads {
                if tid.trim().is_empty() || *unread_cnt <= 0 {
                    continue;
                }
                let lim = (*unread_cnt).clamp(1, 50);
                let Ok(rows) = stmt.query_map(rusqlite::params![tid, lim], |r| {
                    r.get::<_, String>(0)
                }) else {
                    continue;
                };
                for c in rows.flatten() {
                    if content_mentions_uid(&c, uid, *is_group) {
                        out.push(tid.clone());
                        break;
                    }
                }
            }
            out
        })
        .unwrap_or_default()
    }

    pub fn find_message_raw_by_id(
        &self,
        thread_id: &str,
        msg_id: &str,
        cli_msg_id: &str,
    ) -> Option<(String, String, String)> {
        let tid = thread_id.trim();
        let mid = msg_id.trim();
        let cid = cli_msg_id.trim();
        if tid.is_empty() || (mid.is_empty() && cid.is_empty()) {
            return None;
        }
        self.with_read(|conn| {
            if !mid.is_empty() && mid != "0" {
                if let Ok(row) = conn.query_row(
                    "SELECT COALESCE(msg_type,''), COALESCE(text,''), COALESCE(content,'')
                     FROM messages
                     WHERE msg_id = ?1 AND msg_id IS NOT NULL AND +thread_id = ?2
                     LIMIT 1",
                    rusqlite::params![mid, tid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                ) {
                    return Some(row);
                }
            }
            if !cid.is_empty() && cid != "0" {
                if let Ok(row) = conn.query_row(
                    "SELECT COALESCE(msg_type,''), COALESCE(text,''), COALESCE(content,'')
                     FROM messages
                     WHERE cli_msg_id = ?1 AND cli_msg_id IS NOT NULL AND +thread_id = ?2
                     LIMIT 1",
                    rusqlite::params![cid, tid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                ) {
                    return Some(row);
                }
            }
            None
        })
        .ok()
        .flatten()
    }

    /// Lưu trọn một partition tin nhắn đồng bộ (lên tới 2.000 tin) trong **1 transaction duy nhất**
    /// với `HashSet` tra trùng trong RAM + prepared `INSERT`, tránh 2.000 `fsync()` rời rạc.
    pub fn save_sync_partition_batch(
        &self,
        thread_id: &str,
        rows: &[SyncMsgRow],
        conv: Option<&SyncConvUpdate>,
    ) -> u64 {
        self.save_sync_partition_batch_cancellable(thread_id, rows, conv, None)
    }

    /// Lưu 1 partition đồng bộ theo các sub-chunk 500 dòng, hỗ trợ ngắt tức thì qua `cancel` (`< 3ms`).
    pub fn save_sync_partition_batch_cancellable(
        &self,
        thread_id: &str,
        rows: &[SyncMsgRow],
        conv: Option<&SyncConvUpdate>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> u64 {
        let is_cancelled = || {
            cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire))
        };
        let tid = thread_id.trim();
        if tid.is_empty() || tid == "0" || rows.is_empty() || is_cancelled() {
            return 0;
        }

        // Thu thập toàn cục tập `delete_ids` và `recalled_ids` trên cả partition trước khi chèn
        // để xử lý đúng bất kể thứ tự thời gian (tăng dần hay giảm dần) trong batch đồng bộ.
        let mut batch_delete_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut recalled_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut present_target_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();

        for r in rows {
            let is_del_row = r.msg_type == "chat.delete" || !r.delete_ids.is_empty();
            if is_del_row {
                for did in &r.delete_ids {
                    let d = did.trim();
                    if !d.is_empty() && d != "0" {
                        batch_delete_ids.insert(d.to_string());
                    }
                }
                if r.msg_type == "chat.delete" && !r.content.is_empty() {
                    for did in deleted_ids_from_content(&r.content) {
                        let d = did.trim();
                        if !d.is_empty() && d != "0" {
                            batch_delete_ids.insert(d.to_string());
                        }
                    }
                }
                continue;
            }
            let content_recalls = if r.msg_type == "chat.undo" || r.msg_type == "recall" {
                recalled_ids_from_content(&r.content)
            } else {
                Vec::new()
            };
            let is_recall_notice = !r.recall_ids.is_empty() || !content_recalls.is_empty();
            if is_recall_notice {
                for rid in r.recall_ids.iter().chain(content_recalls.iter()) {
                    let clean = rid.trim();
                    if !clean.is_empty() && clean != "0" {
                        recalled_ids.insert(clean.to_string());
                    }
                }
            } else {
                if let Some(mid) = valid_msg_id(r.msg_id.as_deref()) {
                    present_target_ids.insert(mid.to_string());
                }
                if let Some(cid) = valid_msg_id(r.cli_msg_id.as_deref()) {
                    present_target_ids.insert(cid.to_string());
                }
            }
        }

        if !batch_delete_ids.is_empty() {
            let del_list: Vec<String> = batch_delete_ids.iter().cloned().collect();
            let _ = self.delete_messages_by_ids(&del_list);
        }
        let mut recalled_existing_keys: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        if !recalled_ids.is_empty() {
            let rec_list: Vec<String> = recalled_ids.iter().cloned().collect();
            if let Ok(mut conn) = self.lock() {
                if let Ok(tx) =
                    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                {
                    for rid in &rec_list {
                        if recall_messages_in_conn(&tx, std::slice::from_ref(rid)) > 0 {
                            recalled_existing_keys.insert(rid.clone());
                        }
                    }
                    let _ = tx.commit();
                }
            }
        }

        // Chia nhỏ 500 dòng/transaction để mỗi lần giữ Mutex DB chỉ tốn ~1–3ms,
        // giúp UI đọc hội thoại/tin nhắn mượt mà ngay cả khi sync hàng trăm nghìn tin ở nền.
        const SUB_CHUNK: usize = 500;
        let total_chunks = rows.len().div_ceil(SUB_CHUNK);
        let mut total_inserted: u64 = 0;
        let mut seen_msg_ids: std::collections::HashSet<String> =
            std::collections::HashSet::with_capacity(rows.len());
        let mut seen_cli_ids: std::collections::HashSet<String> =
            std::collections::HashSet::with_capacity(rows.len());
        let mut thread_had_prior_rows: Option<bool> = None;

        for (chunk_idx, chunk) in rows.chunks(SUB_CHUNK).enumerate() {
            if is_cancelled() {
                break;
            }
            let is_last = chunk_idx + 1 == total_chunks;
            let Ok(mut conn) = self.lock() else {
                break;
            };
            let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            else {
                break;
            };
            let check_db_existing = *thread_had_prior_rows.get_or_insert_with(|| {
                tx.query_row(
                    "SELECT 1 FROM messages WHERE thread_id = ?1 LIMIT 1",
                    rusqlite::params![tid],
                    |_| Ok(true),
                )
                .unwrap_or(false)
            });

            let mut min_ts = i64::MAX;
            let mut max_ts = i64::MIN;
            if check_db_existing {
                for r in chunk {
                    if r.msg_type == "chat.delete" || !r.delete_ids.is_empty() {
                        continue;
                    }
                    if r.ts < min_ts {
                        min_ts = r.ts;
                    }
                    if r.ts > max_ts {
                        max_ts = r.ts;
                    }
                }
            }
            let mut seen_exact: std::collections::HashSet<(i64, String, String)> =
                std::collections::HashSet::new();
            let mut seen_media_exact: std::collections::HashSet<(i64, String, String)> =
                std::collections::HashSet::new();
            if check_db_existing && min_ts <= max_ts {
                if let Ok(mut st) = tx.prepare_cached(
                    "SELECT ts, direction, COALESCE(text,''), COALESCE(msg_type,''), COALESCE(content,'')
                     FROM messages WHERE thread_id = ?1 AND ts >= ?2 AND ts <= ?3",
                ) {
                    if let Ok(iter) = st.query_map(rusqlite::params![tid, min_ts, max_ts], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                        ))
                    }) {
                        for (ts, dir, text, mtype, content) in iter.flatten() {
                            if !is_generic_media_label(&text) {
                                seen_exact.insert((ts, dir, text));
                            } else {
                                let pfx = content_dedupe_prefix(&content);
                                if !pfx.is_empty() {
                                    seen_media_exact.insert((ts, mtype, pfx));
                                }
                            }
                        }
                    }
                }
            }

            let mut inserted: u64 = 0;
            {
                let Ok(mut ins) = tx.prepare_cached(
                    "INSERT INTO messages (thread_id, direction, sender, sender_uid, text, ts, msg_id, cli_msg_id, msg_type, content)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                ) else {
                    break;
                };
                // Ép SQLite LUÔN dùng `idx_messages_msgid_only` / `idx_messages_climid_only` (O(log N))
                // kể cả khi DB vừa xoá sạch và `sqlite_stat1` đang trống:
                // - `col IS NOT NULL` khớp điều kiện partial index với tham số bind `?1`.
                // - `+thread_id = ?2` (unary `+`) chặn Query Planner chọn nhầm `idx_messages_thread_ts_id`
                //   vốn gây quét O(M) toàn bộ hội thoại lớn trên mỗi tin nhắn (O(N²) khi sync).
                let mut chk_mid = tx
                    .prepare_cached(
                        "SELECT id, COALESCE(msg_type,''), COALESCE(content,'')
                         FROM messages WHERE msg_id = ?1 AND msg_id IS NOT NULL AND +thread_id = ?2 LIMIT 1",
                    )
                    .ok();
                let mut chk_cid = tx
                    .prepare_cached(
                        "SELECT id, COALESCE(msg_type,''), COALESCE(content,'')
                         FROM messages WHERE cli_msg_id = ?1 AND cli_msg_id IS NOT NULL AND +thread_id = ?2 LIMIT 1",
                    )
                    .ok();
                let mut backfill_existing = tx
                    .prepare_cached(
                        "UPDATE messages SET
                             msg_id = COALESCE(NULLIF(NULLIF(msg_id, ''), '0'), ?1),
                             cli_msg_id = COALESCE(NULLIF(NULLIF(cli_msg_id, ''), '0'), ?2),
                             sender_uid = COALESCE(NULLIF(sender_uid, ''), ?3),
                             content = CASE WHEN ?4 != '' THEN ?4 ELSE content END
                         WHERE id = ?5",
                    )
                    .ok();

                for r in chunk {
                    // 1) Tuyệt đối không chèn dòng thông báo `chat.delete` hoặc tin nằm trong tombstone xoá!
                    if r.msg_type == "chat.delete" || !r.delete_ids.is_empty() {
                        continue;
                    }
                    let clean_mid = valid_msg_id(r.msg_id.as_deref());
                    let clean_cid = valid_msg_id(r.cli_msg_id.as_deref());
                    let is_tombstoned = self.is_message_deleted(tid, clean_mid, clean_cid, r.ts);
                    if clean_mid.is_some_and(|m| batch_delete_ids.contains(m))
                        || clean_cid.is_some_and(|c| batch_delete_ids.contains(c))
                        || is_tombstoned
                    {
                        continue;
                    }

                    // 2) Nếu là dòng notice thu hồi độc lập (`recall_ids` / `chat.undo`), bỏ qua nếu
                    //    đã áp dụng thu hồi lên tin gốc trong DB hoặc tin gốc nằm trong cùng batch!
                    let extra_recalls = if r.msg_type == "chat.undo" || r.msg_type == "recall" {
                        recalled_ids_from_content(&r.content)
                    } else {
                        Vec::new()
                    };
                    if !r.recall_ids.is_empty() || !extra_recalls.is_empty() {
                        let matched_target = r
                            .recall_ids
                            .iter()
                            .chain(extra_recalls.iter())
                            .map(|s| s.trim())
                            .any(|rid| {
                                !rid.is_empty()
                                    && (recalled_existing_keys.contains(rid)
                                        || present_target_ids.contains(rid))
                            });
                        if matched_target {
                            continue;
                        }
                    }

                    let eff_sender_uid =
                        infer_sender_uid(&r.direction, &r.sender, &r.sender_uid, &r.content);
                    let compacted_content = compact_message_content(&r.content);
                    let is_incoming_recall = r.msg_type == "chat.undo" || r.msg_type == "recall";

                    if let Some(mid) = clean_mid {
                        if seen_msg_ids.contains(mid) {
                            continue;
                        }
                        let found_db = if check_db_existing {
                            chk_mid.as_mut().and_then(|s| {
                                s.query_row(rusqlite::params![mid, tid], |row| {
                                    Ok((
                                        row.get::<_, i64>(0)?,
                                        row.get::<_, String>(1)?,
                                        row.get::<_, String>(2)?,
                                    ))
                                })
                                .ok()
                            })
                        } else {
                            None
                        };
                        if let Some((row_id, old_mtype, old_content)) = found_db {
                            let backfill_recalled = if (old_mtype == "chat.undo"
                                || old_mtype == "recall")
                                && !is_incoming_recall
                                && !old_content.contains("\"orig_text\"")
                            {
                                build_recalled_content(&r.msg_type, &r.text, &compacted_content)
                            } else {
                                String::new()
                            };
                            if let Some(ref mut bf) = backfill_existing {
                                let _ = bf.execute(rusqlite::params![
                                    clean_mid,
                                    clean_cid,
                                    eff_sender_uid,
                                    backfill_recalled,
                                    row_id,
                                ]);
                            }
                            seen_msg_ids.insert(mid.to_string());
                            continue;
                        }
                    }
                    // Dedupe theo `cli_msg_id` NGAY CẢ KHI `r.msg_id.is_some()` VÀ bù `msg_id` + `sender_uid`
                    // còn thiếu cho bản ghi cục bộ (`[MED-02]`).
                    if let Some(cid) = clean_cid {
                        if seen_cli_ids.contains(cid) {
                            continue;
                        }
                        let found_db = if check_db_existing {
                            chk_cid.as_mut().and_then(|s| {
                                s.query_row(rusqlite::params![cid, tid], |row| {
                                    Ok((
                                        row.get::<_, i64>(0)?,
                                        row.get::<_, String>(1)?,
                                        row.get::<_, String>(2)?,
                                    ))
                                })
                                .ok()
                            })
                        } else {
                            None
                        };
                        if let Some((row_id, old_mtype, old_content)) = found_db {
                            let backfill_recalled = if (old_mtype == "chat.undo"
                                || old_mtype == "recall")
                                && !is_incoming_recall
                                && !old_content.contains("\"orig_text\"")
                            {
                                build_recalled_content(&r.msg_type, &r.text, &compacted_content)
                            } else {
                                String::new()
                            };
                            if let Some(ref mut bf) = backfill_existing {
                                let _ = bf.execute(rusqlite::params![
                                    clean_mid,
                                    clean_cid,
                                    eff_sender_uid,
                                    backfill_recalled,
                                    row_id,
                                ]);
                            }
                            seen_cli_ids.insert(cid.to_string());
                            if let Some(mid) = clean_mid {
                                seen_msg_ids.insert(mid.to_string());
                            }
                            continue;
                        }
                    }

                    // Nếu tin này nằm trong tập bị thu hồi của cùng batch đồng bộ, chuyển ngay sang
                    // trạng thái `chat.undo` nhưng VẪN lưu `orig_text`/`orig_content` cho kho Anti-Recall!
                    let targeted_by_recall = clean_mid.is_some_and(|m| recalled_ids.contains(m))
                        || clean_cid.is_some_and(|c| recalled_ids.contains(c));
                    let (eff_text, eff_mtype, eff_content) = if targeted_by_recall {
                        (
                            "Tin nhắn đã được thu hồi",
                            "chat.undo",
                            build_recalled_content(&r.msg_type, &r.text, &compacted_content),
                        )
                    } else if is_incoming_recall {
                        (
                            "Tin nhắn đã được thu hồi",
                            "chat.undo",
                            build_recalled_content(&r.msg_type, &r.text, &compacted_content),
                        )
                    } else {
                        (r.text.as_str(), r.msg_type.as_str(), compacted_content)
                    };

                    let generic_label = is_generic_media_label(eff_text);
                    let media_pfx = if generic_label {
                        content_dedupe_prefix(&eff_content)
                    } else {
                        String::new()
                    };
                    if !generic_label {
                        if seen_exact.contains(&(r.ts, r.direction.clone(), eff_text.to_string())) {
                            continue;
                        }
                    } else if !media_pfx.is_empty()
                        && seen_media_exact.contains(&(
                            r.ts,
                            eff_mtype.to_string(),
                            media_pfx.clone(),
                        ))
                    {
                        continue;
                    }
                    if ins
                        .execute(rusqlite::params![
                            tid,
                            r.direction,
                            r.sender,
                            eff_sender_uid,
                            eff_text,
                            r.ts,
                            clean_mid,
                            clean_cid,
                            eff_mtype,
                            eff_content,
                        ])
                        .is_ok()
                    {
                        inserted += 1;
                        if let Some(mid) = clean_mid {
                            seen_msg_ids.insert(mid.to_string());
                        }
                        if let Some(cid) = clean_cid {
                            seen_cli_ids.insert(cid.to_string());
                        }
                        if !generic_label {
                            seen_exact.insert((r.ts, r.direction.clone(), eff_text.to_string()));
                        } else if !media_pfx.is_empty() {
                            seen_media_exact.insert((r.ts, eff_mtype.to_string(), media_pfx));
                        }
                    }
                }
            }

            // 2) Cập nhật `user_names` + `conversations` ở sub-chunk cuối trong cùng transaction.
            if is_last {
                if let Some(c) = conv {
                    let now = now_seconds();
                    if !c.name.trim().is_empty() {
                        let _ = tx.execute(
                            "INSERT INTO user_names (uid, name) VALUES (?1, ?2)
                             ON CONFLICT(uid) DO UPDATE SET name = excluded.name",
                            rusqlite::params![tid, c.name.trim()],
                        );
                    }
                    let ctype = if c.conv_type.trim().is_empty() {
                        "unknown"
                    } else {
                        c.conv_type.trim()
                    };
                    let _ = tx.execute(
                        "INSERT INTO conversations (id, name, avatar, conv_type, updated_at)
                         VALUES (?1, ?2, '', ?3, ?4)
                         ON CONFLICT(id) DO UPDATE SET
                            name = CASE WHEN trim(excluded.name) = '' THEN conversations.name ELSE excluded.name END,
                            conv_type = CASE
                                WHEN excluded.conv_type = 'unknown' THEN conversations.conv_type
                                WHEN excluded.conv_type = 'cloud' AND conversations.conv_type IN ('unknown', 'user') THEN 'cloud'
                                WHEN excluded.conv_type = 'oa' AND conversations.conv_type IN ('unknown', 'user') THEN 'oa'
                                WHEN excluded.conv_type = 'group' AND conversations.conv_type IN ('unknown', 'user') THEN 'group'
                                WHEN conversations.conv_type = 'unknown' OR excluded.conv_type = conversations.conv_type THEN excluded.conv_type
                                ELSE conversations.conv_type END,
                            updated_at = excluded.updated_at",
                        rusqlite::params![tid, c.name.trim(), ctype, now],
                    );
                    if c.hint_oa {
                        let _ = tx.execute(
                            "UPDATE conversations SET conv_type = 'oa' WHERE id = ?1 AND conv_type = 'unknown'",
                            rusqlite::params![tid],
                        );
                    }
                    if c.last_ts > 0
                        && !self.is_message_deleted(
                            tid,
                            Some(&c.last_msg_id),
                            Some(&c.last_cli_msg_id),
                            c.last_ts,
                        )
                    {
                        let _ = tx.execute(
                            "UPDATE conversations SET
                                last_text = CASE WHEN ?2 >= last_ts AND trim(?3) != '' THEN ?3 ELSE last_text END,
                                last_msg_type = CASE WHEN ?2 >= last_ts AND trim(?4) != '' THEN ?4 ELSE last_msg_type END,
                                last_ts = CASE WHEN ?2 >= last_ts THEN ?2 ELSE last_ts END,
                                last_msg_id = CASE WHEN ?2 >= last_ts AND trim(?5) != '' THEN ?5 ELSE last_msg_id END,
                                last_cli_msg_id = CASE WHEN ?2 >= last_ts AND trim(?6) != '' THEN ?6 ELSE last_cli_msg_id END,
                                updated_at = ?7
                             WHERE id = ?1",
                            rusqlite::params![
                                tid,
                                c.last_ts,
                                c.last_label.trim(),
                                c.last_msg_type.trim(),
                                c.last_msg_id.trim(),
                                c.last_cli_msg_id.trim(),
                                now,
                            ],
                        );
                    }
                }
            }

            if tx.commit().is_ok() {
                total_inserted += inserted;
            }
            drop(conn);
            if !is_last {
                // Nhường ngắn 2ms giữa các sub-chunk 500 dòng để luồng đọc UI không bị nghẽn khi sync nền.
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        total_inserted
    }

    /// Đọc toàn bộ watermark đồng bộ tăng dần: `partition_key -> (synced_min_ts, synced_max_ts, full_synced)`.
    pub fn get_sync_watermarks(&self) -> std::collections::HashMap<String, (i64, i64, bool)> {
        self.with_read(|conn| {
            let mut out = std::collections::HashMap::new();
            let Ok(mut st) = conn.prepare_cached(
                "SELECT partition_key, synced_min_ts, synced_max_ts, full_synced FROM sync_watermarks",
            ) else {
                return out;
            };
            if let Ok(rows) = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)? != 0,
                ))
            }) {
                for (k, min_ts, max_ts, full) in rows.flatten() {
                    if !k.trim().is_empty() {
                        out.insert(k, (min_ts, max_ts, full));
                    }
                }
            }
            out
        })
        .unwrap_or_default()
    }

    /// Cập nhật watermark đồng bộ cho nhiều hội thoại trong 1 transaction duy nhất
    /// (tránh 28+ commit autocommit rời rạc khi chốt chunk đồng bộ).
    pub fn upsert_sync_watermarks_batch(&self, items: &[(String, String, i64, i64, bool)]) {
        if items.is_empty() {
            return;
        }
        let Ok(mut conn) = self.lock() else {
            return;
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) else {
            return;
        };
        let now = now_seconds();
        if let Ok(mut stmt) = tx.prepare_cached(
            "INSERT INTO sync_watermarks (partition_key, thread_id, synced_min_ts, synced_max_ts, full_synced, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(partition_key) DO UPDATE SET
                thread_id = CASE WHEN trim(excluded.thread_id) != '' THEN excluded.thread_id ELSE sync_watermarks.thread_id END,
                synced_min_ts = CASE
                    WHEN excluded.synced_min_ts > 0 AND (sync_watermarks.synced_min_ts = 0 OR excluded.synced_min_ts < sync_watermarks.synced_min_ts)
                    THEN excluded.synced_min_ts
                    ELSE sync_watermarks.synced_min_ts END,
                synced_max_ts = CASE
                    WHEN excluded.synced_max_ts > sync_watermarks.synced_max_ts
                    THEN excluded.synced_max_ts
                    ELSE sync_watermarks.synced_max_ts END,
                full_synced = CASE WHEN excluded.full_synced = 1 THEN 1 ELSE sync_watermarks.full_synced END,
                updated_at = excluded.updated_at",
        ) {
            for (partition_key, thread_id, min_ts, max_ts, mark_full) in items {
                let key = partition_key.trim();
                if key.is_empty() {
                    continue;
                }
                let full_i: i64 = if *mark_full { 1 } else { 0 };
                let _ = stmt.execute(rusqlite::params![
                    key,
                    thread_id.trim(),
                    (*min_ts).max(0),
                    (*max_ts).max(0),
                    full_i,
                    now,
                ]);
            }
        }
        let _ = tx.commit();
    }

    /// Cập nhật watermark đồng bộ cho 1 hội thoại (giữ min nhỏ nhất, max lớn nhất, chỉ nâng `full_synced`).
    pub fn upsert_sync_watermark(
        &self,
        partition_key: &str,
        thread_id: &str,
        min_ts: i64,
        max_ts: i64,
        mark_full: bool,
    ) {
        let key = partition_key.trim();
        if key.is_empty() {
            return;
        }
        self.upsert_sync_watermarks_batch(&[(
            key.to_string(),
            thread_id.trim().to_string(),
            min_ts,
            max_ts,
            mark_full,
        )]);
    }

    /// Xoá toàn bộ watermark để chạy đồng bộ lại từ đầu (full resync).
    pub fn clear_sync_watermarks(&self) {
        if let Ok(conn) = self.lock() {
            let _ = conn.execute("DELETE FROM sync_watermarks", []);
        }
    }

    pub fn open(data_dir: &Path) -> Result<Self, String> {
        Self::open_with_key(data_dir, None)
    }

    /// Mở DB tại `<data_dir>/zalo-lite.db` với khoá SQLCipher tuỳ chọn (64 ký tự hex).
    pub fn open_with_key(data_dir: &Path, db_key_hex: Option<&str>) -> Result<Self, String> {
        let path = data_dir.join("zalo-lite.db");
        let conn = open_connection_at(&path, db_key_hex)?;
        let deleted = load_deleted_ids_from_conn(&conn);
        let trashed_hidden = load_trashed_or_hidden_from_conn(&conn);
        let fts_ready = load_fts_ready_from_conn(&conn);
        let partial_idx_ready = load_partial_idx_ready_from_conn(&conn);
        let rc = open_read_connection_at(&path, db_key_hex, 12000);
        let bg_rc = open_read_connection_at(&path, db_key_hex, 4000);
        let sc = open_read_connection_at(&path, db_key_hex, 8000);
        let handles = collect_interrupt_handles(&conn, rc.as_ref(), bg_rc.as_ref(), sc.as_ref());
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            read_conn: Arc::new(Mutex::new(rc)),
            bg_read_conn: Arc::new(Mutex::new(bg_rc)),
            search_conn: Arc::new(Mutex::new(sc)),
            interrupt_handles: Arc::new(Mutex::new(handles)),
            search_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            current_path: Arc::new(Mutex::new(Some(path))),
            owner_uid: Arc::new(Mutex::new(None)),
            db_gen: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            deleted_ids: Arc::new(Mutex::new(deleted)),
            trashed_or_hidden_ids: Arc::new(Mutex::new(trashed_hidden)),
            fts_ready: Arc::new(std::sync::atomic::AtomicBool::new(fts_ready)),
            partial_idx_ready: Arc::new(std::sync::atomic::AtomicBool::new(partial_idx_ready)),
            fts_backfilling: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            fts_backfill_paused: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    /// Mở DB tách riêng cho tài khoản `uid` tại `<data_dir>/accounts/<uid>/zalo-lite.db`
    /// (tự mã hoá SQLCipher AES-256 khi OS Keyring khả dụng).
    pub fn open_for_account(data_dir: &Path, uid: &str) -> Result<Self, String> {
        let clean_uid = uid.trim();
        let path = prepare_account_db_path(data_dir, clean_uid)?;
        let db_key = crate::vault::current_db_key_hex(clean_uid);
        if db_key.is_none() && !crate::vault::allow_unencrypted_storage() {
            // Không có OS Keyring và chưa cho phép lưu plaintext: nếu đã có DB mã hoá trên đĩa thì
            // báo lỗi rõ ràng; nếu chưa có DB thì giữ toàn bộ phiên trong RAM (`open_in_memory`).
            let existed_nonempty =
                std::fs::metadata(&path).map(|m| m.len() >= 16).unwrap_or(false);
            if existed_nonempty && !is_plaintext_sqlite_file(&path) {
                return Err(
                    "CSDL đã được mã hoá SQLCipher nhưng OS Keyring chưa sẵn sàng — hãy bật OS Keyring rồi thử lại."
                        .to_string(),
                );
            }
            let conn = rusqlite::Connection::open_in_memory()
                .map_err(|e| format!("tạo DB trong RAM: {e}"))?;
            conn.set_prepared_statement_cache_capacity(64);
            init_schema(&conn)?;
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES ('account_uid', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![clean_uid],
            );
            let handles = collect_interrupt_handles(&conn, None, None, None);
            return Ok(Self {
                conn: Arc::new(Mutex::new(conn)),
                read_conn: Arc::new(Mutex::new(None)),
                bg_read_conn: Arc::new(Mutex::new(None)),
                search_conn: Arc::new(Mutex::new(None)),
                interrupt_handles: Arc::new(Mutex::new(handles)),
                search_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                current_path: Arc::new(Mutex::new(None)),
                owner_uid: Arc::new(Mutex::new(Some(clean_uid.to_string()))),
                db_gen: Arc::new(std::sync::atomic::AtomicU64::new(1)),
                deleted_ids: Arc::new(Mutex::new(std::collections::HashSet::new())),
                trashed_or_hidden_ids: Arc::new(Mutex::new(std::collections::HashSet::new())),
                fts_ready: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                partial_idx_ready: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                fts_backfilling: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                fts_backfill_paused: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
        }
        let conn = open_connection_at(&path, db_key.as_deref())?;
        let _ = conn.execute(
            "INSERT INTO settings (key, value) VALUES ('account_uid', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![clean_uid],
        );
        let deleted = load_deleted_ids_from_conn(&conn);
        let trashed_hidden = load_trashed_or_hidden_from_conn(&conn);
        let fts_ready = load_fts_ready_from_conn(&conn);
        let partial_idx_ready = load_partial_idx_ready_from_conn(&conn);
        let rc = open_read_connection_at(&path, db_key.as_deref(), 12000);
        let bg_rc = open_read_connection_at(&path, db_key.as_deref(), 4000);
        let sc = open_read_connection_at(&path, db_key.as_deref(), 8000);
        let handles = collect_interrupt_handles(&conn, rc.as_ref(), bg_rc.as_ref(), sc.as_ref());
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            read_conn: Arc::new(Mutex::new(rc)),
            bg_read_conn: Arc::new(Mutex::new(bg_rc)),
            search_conn: Arc::new(Mutex::new(sc)),
            interrupt_handles: Arc::new(Mutex::new(handles)),
            search_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            current_path: Arc::new(Mutex::new(Some(path))),
            owner_uid: Arc::new(Mutex::new(Some(clean_uid.to_string()))),
            db_gen: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            deleted_ids: Arc::new(Mutex::new(deleted)),
            trashed_or_hidden_ids: Arc::new(Mutex::new(trashed_hidden)),
            fts_ready: Arc::new(std::sync::atomic::AtomicBool::new(fts_ready)),
            partial_idx_ready: Arc::new(std::sync::atomic::AtomicBool::new(partial_idx_ready)),
            fts_backfilling: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            fts_backfill_paused: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    /// Gọi `sqlite3_interrupt()` không khoá lên toàn bộ kết nối SQLite đang mở để ngắt ngay
    /// mọi truy vấn/ANALYZE/FTS5 dài khi người dùng đăng xuất, đổi tài khoản hoặc xoá DB.
    pub fn interrupt_all(&self) {
        if let Ok(handles) = self.interrupt_handles.lock() {
            for h in handles.iter() {
                h.interrupt();
            }
        }
    }

    /// Chuyển kết nối SQLite đang giữ sang DB riêng của tài khoản `uid` (nguyên tử).
    /// Bỏ qua ngay nếu đường dẫn đích trùng với DB đang mở; đóng kết nối cũ trước khi
    /// di dời/mở DB mới để tránh đỉnh 4 kết nối song song hoặc rename file đang mở.
    pub fn switch_account(&self, data_dir: &Path, uid: &str) -> Result<(), String> {
        let clean_uid = uid.trim();
        let acct_dir = account_dir(data_dir, clean_uid)
            .ok_or_else(|| format!("uid tài khoản không hợp lệ: {uid}"))?;
        let target = acct_dir.join("zalo-lite.db");

        // Kiểm tra nhanh trùng path trước khi ngắt truy vấn.
        if let Ok(pg) = self.current_path.lock() {
            if pg.as_deref() == Some(target.as_path()) && target.exists() {
                if let Ok(mut og) = self.owner_uid.lock() {
                    if og.as_deref() != Some(clean_uid) {
                        *og = Some(clean_uid.to_string());
                        self.db_gen
                            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    }
                }
                return Ok(());
            }
        }

        self.db_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.search_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.interrupt_all();

        let mut guard = self.lock()?;
        let mut rg = self
            .read_conn
            .lock()
            .map_err(|e| format!("db read lock: {e}"))?;
        let mut bg = self
            .bg_read_conn
            .lock()
            .map_err(|e| format!("db bg read lock: {e}"))?;
        let mut sg = self
            .search_conn
            .lock()
            .map_err(|e| format!("db search lock: {e}"))?;
        let mut pg = self
            .current_path
            .lock()
            .map_err(|e| format!("db path lock: {e}"))?;

        if pg.as_deref() == Some(target.as_path()) && target.exists() {
            if let Ok(mut og) = self.owner_uid.lock() {
                if og.as_deref() != Some(clean_uid) {
                    *og = Some(clean_uid.to_string());
                }
            }
            return Ok(());
        }

        // Đóng toàn bộ handle SQLite cũ trước khi di dời bundle legacy / mở DB mới.
        *rg = None;
        *bg = None;
        *sg = None;
        let tmp_mem = rusqlite::Connection::open_in_memory()
            .map_err(|e| format!("tạo DB tạm: {e}"))?;
        tmp_mem.set_prepared_statement_cache_capacity(64);
        let old_conn = std::mem::replace(&mut *guard, tmp_mem);
        drop(old_conn);
        *pg = None;
        if let Ok(mut og) = self.owner_uid.lock() {
            *og = None;
        }
        if let Ok(mut ih) = self.interrupt_handles.lock() {
            *ih = vec![guard.get_interrupt_handle()];
        }

        let path = match prepare_account_db_path(data_dir, clean_uid) {
            Ok(p) => p,
            Err(e) => {
                let _ = init_schema(&guard);
                return Err(e);
            }
        };
        let db_key = crate::vault::current_db_key_hex(clean_uid);
        if db_key.is_none() && !crate::vault::allow_unencrypted_storage() {
            let existed_nonempty =
                std::fs::metadata(&path).map(|m| m.len() >= 16).unwrap_or(false);
            if existed_nonempty && !is_plaintext_sqlite_file(&path) {
                let _ = init_schema(&guard);
                return Err(
                    "CSDL đã được mã hoá SQLCipher nhưng OS Keyring chưa sẵn sàng — hãy bật OS Keyring rồi thử lại."
                        .to_string(),
                );
            }
            let _ = init_schema(&guard);
            let _ = guard.execute(
                "INSERT INTO settings (key, value) VALUES ('account_uid', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![clean_uid],
            );
            if let Ok(mut og) = self.owner_uid.lock() {
                *og = Some(clean_uid.to_string());
            }
            if let Ok(mut dg) = self.deleted_ids.lock() {
                dg.clear();
            }
            if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
                tg.clear();
            }
            self.fts_ready
                .store(true, std::sync::atomic::Ordering::Release);
            self.partial_idx_ready
                .store(true, std::sync::atomic::Ordering::Release);
            return Ok(());
        }
        let new_conn = match open_connection_at(&path, db_key.as_deref()) {
            Ok(c) => c,
            Err(e) => {
                let _ = init_schema(&guard);
                return Err(e);
            }
        };
        let _ = new_conn.execute(
            "INSERT INTO settings (key, value) VALUES ('account_uid', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![clean_uid],
        );
        let deleted = load_deleted_ids_from_conn(&new_conn);
        let trashed_hidden = load_trashed_or_hidden_from_conn(&new_conn);
        let fts_ready = load_fts_ready_from_conn(&new_conn);
        let partial_idx_ready = load_partial_idx_ready_from_conn(&new_conn);
        let new_rc = open_read_connection_at(&path, db_key.as_deref(), 12000);
        let new_bg = open_read_connection_at(&path, db_key.as_deref(), 4000);
        let new_sc = open_read_connection_at(&path, db_key.as_deref(), 8000);
        let new_handles =
            collect_interrupt_handles(&new_conn, new_rc.as_ref(), new_bg.as_ref(), new_sc.as_ref());
        *guard = new_conn;
        *rg = new_rc;
        *bg = new_bg;
        *sg = new_sc;
        *pg = Some(path);
        if let Ok(mut ih) = self.interrupt_handles.lock() {
            *ih = new_handles;
        }
        if let Ok(mut og) = self.owner_uid.lock() {
            *og = Some(clean_uid.to_string());
        }
        if let Ok(mut dg) = self.deleted_ids.lock() {
            *dg = deleted;
        }
        if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
            *tg = trashed_hidden;
        }
        self.fts_ready
            .store(fts_ready, std::sync::atomic::Ordering::Release);
        self.partial_idx_ready
            .store(partial_idx_ready, std::sync::atomic::Ordering::Release);
        drop(guard);
        drop(rg);
        drop(bg);
        drop(sg);
        drop(pg);
        if !fts_ready || !partial_idx_ready {
            self.backfill_fts5_background();
        }
        Ok(())
    }

    /// Chuyển sang DB trống trong RAM khi đăng xuất — gọi `interrupt_all()` trước để
    /// ngắt mọi truy vấn dài trong vài ms và đóng sạch 100% file handle trên Windows NTFS.
    pub fn switch_to_empty(&self) -> Result<(), String> {
        self.db_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.search_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.interrupt_all();

        let new_conn = rusqlite::Connection::open_in_memory()
            .map_err(|e| format!("tạo DB trống: {e}"))?;
        new_conn.set_prepared_statement_cache_capacity(64);
        init_schema(&new_conn)?;
        let new_handle = new_conn.get_interrupt_handle();
        if let Ok(mut rg) = self.read_conn.lock() {
            *rg = None;
        }
        if let Ok(mut bg) = self.bg_read_conn.lock() {
            *bg = None;
        }
        if let Ok(mut sg) = self.search_conn.lock() {
            *sg = None;
        }
        {
            let mut guard = self.lock()?;
            let old = std::mem::replace(&mut *guard, new_conn);
            drop(old);
        }
        if let Ok(mut ih) = self.interrupt_handles.lock() {
            *ih = vec![new_handle];
        }
        if let Ok(mut pg) = self.current_path.lock() {
            *pg = None;
        }
        if let Ok(mut og) = self.owner_uid.lock() {
            *og = None;
        }
        if let Ok(mut dg) = self.deleted_ids.lock() {
            dg.clear();
        }
        if let Ok(mut tg) = self.trashed_or_hidden_ids.lock() {
            tg.clear();
        }
        self.fts_ready
            .store(true, std::sync::atomic::Ordering::Release);
        self.partial_idx_ready
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    /// Thực thi nguyên tử đúng 1 bước nạp FTS5 v2 (`batch_size` dòng) bên trong `Immediate` transaction:
    /// - Khi `cur == 0`: gỡ `messages_ai/ad/au`, chạy `'delete-all'`, bật trigger bảo vệ `id <= fts5_cursor_id`.
    /// - Khi chạm mốc cuối: quét hết mọi dòng còn lại `id > cur`, gỡ trigger nền, tạo lại `messages_ai/ad/au`,
    ///   đặt `fts5_ready_v2 = '1'` & `fts5_cursor_id = '0'` rồi `COMMIT` nguyên tử (0% overlap, 0% `SQLITE_CORRUPT_VTAB`).
    fn run_fts5_backfill_step(&self, batch_size: i64) -> Result<bool, String> {
        use std::sync::atomic::Ordering;
        let mut conn = self.lock()?;
        if load_fts_ready_from_conn(&conn) {
            self.fts_ready.store(true, Ordering::Release);
            return Ok(true);
        }
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let max_id: i64 = tx
            .query_row("SELECT COALESCE(MAX(id), 0) FROM messages", [], |r| r.get(0))
            .unwrap_or(0);
        let cur: i64 = tx
            .query_row(
                "SELECT value FROM settings WHERE key = 'fts5_cursor_id'",
                [],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if cur <= 0 {
            let _ = tx.execute_batch(FTS5_DROP_MAIN_TRIGGERS_DDL);
            tx.execute("INSERT INTO messages_fts(messages_fts) VALUES('delete-all')", [])
                .map_err(|e| e.to_string())?;
            let _ = tx.execute_batch(FTS5_CREATE_BG_TRIGGERS_DDL);
        } else {
            let _ = tx.execute_batch(FTS5_DROP_MAIN_TRIGGERS_DDL);
            let _ = tx.execute_batch(FTS5_CREATE_BG_TRIGGERS_DDL);
        }
        let step = batch_size.max(1);
        let next = (cur.max(0) + step).min(max_id);
        if next > cur.max(0) {
            tx.execute(
                "INSERT INTO messages_fts(rowid, text, thread_id)
                 SELECT id, text, thread_id FROM messages
                 WHERE id > ?1 AND id <= ?2",
                rusqlite::params![cur.max(0), next],
            )
            .map_err(|e| e.to_string())?;
        }
        if next >= max_id {
            // Quét bù bất kỳ dòng nào có `id > next` và khôi phục trigger chính trong cùng transaction.
            tx.execute(
                "INSERT INTO messages_fts(rowid, text, thread_id)
                 SELECT id, text, thread_id FROM messages
                 WHERE id > ?1",
                rusqlite::params![next],
            )
            .map_err(|e| e.to_string())?;
            tx.execute_batch(FTS5_DROP_BG_TRIGGERS_DDL)
                .map_err(|e| e.to_string())?;
            tx.execute_batch(FTS5_CREATE_MAIN_TRIGGERS_DDL)
                .map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT INTO settings (key, value) VALUES ('fts5_ready_v2', '1')
                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT INTO settings (key, value) VALUES ('fts5_cursor_id', '0')
                 ON CONFLICT(key) DO UPDATE SET value = '0'",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            self.fts_ready.store(true, Ordering::Release);
            Ok(true)
        } else {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES ('fts5_cursor_id', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![next.to_string()],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(false)
        }
    }

    /// Nạp ngầm các partial index (hidden/trashed/recalled/reactions/mentions) và
    /// chỉ mục FTS5 v2 `(text, thread_id)` theo từng lô 12.000 dòng cho DB lớn (> 5.000 tin)
    /// với khoảng nghỉ 15ms giữa các lô để không bao giờ gây khựng UI hay chặn ghi tin mới.
    pub fn backfill_fts5_background(&self) {
        use std::sync::atomic::Ordering;
        if self.fts_ready.load(Ordering::Acquire) && self.partial_idx_ready.load(Ordering::Acquire)
        {
            return;
        }
        if self.fts_backfill_paused.load(Ordering::SeqCst) {
            return;
        }
        if self.fts_backfilling.swap(true, Ordering::SeqCst) {
            return;
        }
        let db = self.clone();
        if std::thread::Builder::new()
            .name("db-fts5-backfill".to_string())
            .spawn(move || {
                let start_path = db.current_path.lock().ok().and_then(|g| g.clone());
                let start_gen = db.current_db_gen();

                // Pha 1: tạo các partial index siêu nhỏ (< 100 KB) để mở tin ẩn/thu hồi/thông báo < 2ms.
                if !db.partial_idx_ready.load(Ordering::Acquire) {
                    let t_idx = std::time::Instant::now();
                    let mut all_ok = true;
                    for ddl in PARTIAL_INDEX_DDLS {
                        let cur_path = db.current_path.lock().ok().and_then(|g| g.clone());
                        let same_db = cur_path == start_path && db.current_db_gen() == start_gen;
                        if !same_db || db.fts_backfill_paused.load(Ordering::SeqCst) {
                            db.fts_backfilling.store(false, Ordering::SeqCst);
                            if same_db && !db.fts_backfill_paused.load(Ordering::SeqCst) {
                                db.backfill_fts5_background();
                            }
                            return;
                        }
                        if let Ok(conn) = db.lock() {
                            if conn.execute(ddl, []).is_err() {
                                all_ok = false;
                            }
                        } else {
                            all_ok = false;
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                    if all_ok {
                        if let Ok(conn) = db.lock() {
                            let _ = conn.execute(
                                "INSERT INTO settings (key, value) VALUES ('partial_idx_v1', '1')
                                 ON CONFLICT(key) DO UPDATE SET value = '1'",
                                [],
                            );
                            db.partial_idx_ready.store(true, Ordering::Release);
                            eprintln!(
                                "[db] Partial indexes sẵn sàng ({}ms)",
                                t_idx.elapsed().as_millis()
                            );
                        }
                    }
                }

                // Pha 2: nạp FTS5 v2 `(text, thread_id)` theo lô nhỏ 1.200 dòng (resumable, nghỉ thích ứng
                // tối thiểu 80ms hoặc bằng thời gian chạy lô để không bao giờ ghim 100% đơn nhân / nghẽn chat,
                // đồng thời checkpoint WAL định kỳ mỗi 8 lô để tệp `-wal` không phình lớn).
                if db.fts_ready.load(Ordering::Acquire) {
                    db.fts_backfilling.store(false, Ordering::SeqCst);
                    return;
                }
                let t0 = std::time::Instant::now();
                const BATCH: i64 = 1_200;
                let mut steps: u32 = 0;
                loop {
                    let cur_path = db.current_path.lock().ok().and_then(|g| g.clone());
                    let same_db = cur_path == start_path && db.current_db_gen() == start_gen;
                    if !same_db || db.fts_backfill_paused.load(Ordering::SeqCst) {
                        db.fts_backfilling.store(false, Ordering::SeqCst);
                        if same_db && !db.fts_backfill_paused.load(Ordering::SeqCst) {
                            db.backfill_fts5_background();
                        }
                        return;
                    }
                    let t_step = std::time::Instant::now();
                    match db.run_fts5_backfill_step(BATCH) {
                        Ok(true) => {
                            if let Ok(conn) = db.lock() {
                                let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
                            }
                            eprintln!(
                                "[db] FTS5 v2 index sẵn sàng ({}ms)",
                                t0.elapsed().as_millis()
                            );
                            break;
                        }
                        Ok(false) => {
                            steps = steps.saturating_add(1);
                            if steps % 8 == 0 {
                                if let Ok(conn) = db.conn.try_lock() {
                                    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
                                }
                            }
                            let pause = std::time::Duration::from_millis(80)
                                .max(t_step.elapsed())
                                .min(std::time::Duration::from_millis(400));
                            std::thread::sleep(pause);
                        }
                        Err(_) => break,
                    }
                }
                db.fts_backfilling.store(false, Ordering::SeqCst);
            })
            .is_err()
        {
            self.fts_backfilling.store(false, Ordering::SeqCst);
        }
    }

    /// Giải phóng bộ nhớ cache/tạm SQLite trên các kết nối đang rảnh (dùng `try_lock`, 0ms chờ khoá),
    /// đồng thời trả trang trống C-heap (`libsqlite3`) về kernel qua `malloc_trim(0)` trên Linux GNU.
    pub fn shrink_memory(&self) {
        if let Ok(conn) = self.conn.try_lock() {
            let _ = conn.execute_batch("PRAGMA shrink_memory;");
        }
        if let Ok(rg) = self.read_conn.try_lock() {
            if let Some(rc) = rg.as_ref() {
                let _ = rc.execute_batch("PRAGMA shrink_memory;");
            }
        }
        if let Ok(bg) = self.bg_read_conn.try_lock() {
            if let Some(bc) = bg.as_ref() {
                let _ = bc.execute_batch("PRAGMA shrink_memory;");
            }
        }
        if let Ok(sg) = self.search_conn.try_lock() {
            if let Some(sc) = sg.as_ref() {
                let _ = sc.execute_batch("PRAGMA shrink_memory;");
            }
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        unsafe {
            extern "C" {
                fn malloc_trim(pad: usize) -> std::ffi::c_int;
            }
            let _ = malloc_trim(0);
        }
    }

    /// Thực thi truy vấn chỉ đọc UI trên kết nối WAL read-only riêng (`read_conn`).
    /// Fallback về writer connection cho DB trong RAM (`switch_to_empty`).
    pub fn with_read<T>(&self, f: impl FnOnce(&rusqlite::Connection) -> T) -> Result<T, String> {
        if let Ok(rg) = self.read_conn.lock() {
            if let Some(rc) = rg.as_ref() {
                return Ok(f(rc));
            }
        }
        let guard = self.lock()?;
        Ok(f(&guard))
    }

    /// Thực thi truy vấn chỉ đọc nền (`storage_summary`, `unresolved_sender_ids`, `list_local_files`,
    /// `backfill_cached_sender_names`) trên kết nối WAL `bg_read_conn` tách biệt hoàn toàn với UI `read_conn`.
    pub fn with_bg_read<T>(&self, f: impl FnOnce(&rusqlite::Connection) -> T) -> Result<T, String> {
        if let Ok(bg) = self.bg_read_conn.lock() {
            if let Some(bc) = bg.as_ref() {
                return Ok(f(bc));
            }
        }
        self.with_read(f)
    }

    /// Thực thi truy vấn tìm kiếm trên kết nối WAL tách biệt hoàn toàn với `read_conn`.
    fn with_search<T>(&self, f: impl FnOnce(&rusqlite::Connection) -> T) -> Result<T, String> {
        if let Ok(sg) = self.search_conn.lock() {
            if let Some(sc) = sg.as_ref() {
                return Ok(f(sc));
            }
        }
        self.with_read(f)
    }

    /// Tổng số tin nhắn hiện lưu trong DB tài khoản.
    pub fn message_count(&self) -> i64 {
        self.with_read(|conn| {
            conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get::<_, i64>(0))
                .unwrap_or(0)
        })
        .unwrap_or(0)
    }

    fn lock(&self) -> Result<MutexGuard<'_, rusqlite::Connection>, String> {
        self.conn
            .lock()
            .map_err(|e| format!("khoá SQLite bị lỗi: {e}"))
    }

    /// Lưu tin vào SQLite local, bỏ qua bản trùng (cùng thread + chiều + text trong 15s).
    /// Trả `true` nếu đã chèn mới. `msg_id` = globalMsgId, `cli_msg_id` = client id
/// Gộp `old` và `new` content JSON: luôn bảo toàn `quote` nếu 1 trong 2 bên có,
/// đồng thời ưu tiên chuỗi giàu thông tin hơn để WS echo không làm mất khung Reply.
fn merge_message_content(old: &str, new: &str) -> String {
    let old_t = old.trim();
    let new_t = new.trim();
    if new_t.is_empty() {
        return old.to_string();
    }
    if old_t.is_empty() {
        return new.to_string();
    }
    let old_v = serde_json::from_str::<Value>(old_t).ok();
    let new_v = serde_json::from_str::<Value>(new_t).ok();
    match (old_v, new_v) {
        (Some(Value::Object(mut o)), Some(Value::Object(mut n))) => {
            for keep_key in ["quote", "mentions"] {
                if !n.contains_key(keep_key) {
                    if let Some(v) = o.remove(keep_key) {
                        n.insert(keep_key.into(), v);
                    }
                }
            }
            if n.len() >= o.len() || new_t.len() >= old_t.len() {
                Value::Object(n).to_string()
            } else {
                for keep_key in ["quote", "mentions"] {
                    if !o.contains_key(keep_key) {
                        if let Some(v) = n.remove(keep_key) {
                            o.insert(keep_key.into(), v);
                        }
                    }
                }
                Value::Object(o).to_string()
            }
        }
        (Some(Value::Object(o)), None) if o.contains_key("quote") || o.contains_key("mentions") => {
            old.to_string()
        }
        (None, Some(Value::Object(n))) if n.contains_key("quote") || n.contains_key("mentions") => {
            new.to_string()
        }
        _ => {
            if new_t.len() > old_t.len() {
                new.to_string()
            } else {
                old.to_string()
            }
        }
    }
}

/// Trích xuất `callId` từ nội dung JSON của log cuộc gọi (`chat.recommended`),
/// hỗ trợ cả `callId` ở tầng gốc lẫn bên trong `params` (string JSON hoặc object).
fn extract_call_id(content: &str) -> Option<String> {
    let v = serde_json::from_str::<Value>(content.trim()).ok()?;
    let pick = |obj: &Value| -> Option<String> {
        let raw = obj.get("callId").or_else(|| obj.get("call_id"))?;
        let s = match raw {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        if s.is_empty() || s == "0" { None } else { Some(s) }
    };
    if let Some(id) = pick(&v) {
        return Some(id);
    }
    match v.get("params") {
        Some(p @ Value::Object(_)) => pick(p),
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok().and_then(|p| pick(&p)),
        _ => None,
    }
}

fn extract_call_duration(content: &str) -> u64 {
    let Ok(v) = serde_json::from_str::<Value>(content.trim()) else {
        return 0;
    };
    let read_dur = |obj: &Value| -> u64 {
        obj.get("duration")
            .and_then(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0)
    };
    let top = read_dur(&v);
    if top > 0 {
        return top;
    }
    match v.get("params") {
        Some(p @ Value::Object(_)) => read_dur(p),
        Some(Value::String(s)) => serde_json::from_str::<Value>(s)
            .ok()
            .map(|p| read_dur(&p))
            .unwrap_or(0),
        _ => 0,
    }
}

/// Gộp log cuộc gọi cục bộ và bản đồng bộ từ server có cùng `callId`:
/// ưu tiên dữ liệu chuẩn từ server nhưng bảo toàn `duration > 0` đã đo cục bộ
/// nếu bản `recommened.groupcall` từ server không gửi kèm `duration`.
fn merge_call_content(old: &str, new: &str) -> String {
    let old_dur = Self::extract_call_duration(old);
    let new_dur = Self::extract_call_duration(new);
    if old_dur == 0 || new_dur > 0 {
        return if new.trim().is_empty() {
            old.to_string()
        } else {
            new.to_string()
        };
    }
    let Ok(mut v) = serde_json::from_str::<Value>(new.trim()) else {
        return new.to_string();
    };
    match v.get_mut("params") {
        Some(Value::Object(map)) => {
            map.insert("duration".into(), Value::from(old_dur));
            return v.to_string();
        }
        Some(Value::String(s)) => {
            if let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(s) {
                map.insert("duration".into(), Value::from(old_dur));
                *s = Value::Object(map).to_string();
                return v.to_string();
            }
        }
        _ => {}
    }
    new.to_string()
}

    /// Lưu một tin nhắn vào SQLite; trả `true` nếu thực sự chèn mới (hoặc nâng cấp sender từ rỗng/UID sang tên).
    /// `cli_msg_id` là `clientId` lúc gửi (dùng làm khoá tham chiếu cho thả cảm xúc, thu hồi và xoá tin).
    #[allow(clippy::too_many_arguments)]
    pub fn cache_message(
        &self,
        thread_id: &str,
        direction: &str,
        sender: &str,
        text: &str,
        ts: i64,
        msg_id: Option<&str>,
        cli_msg_id: Option<&str>,
        msg_type: &str,
        content: &str,
    ) -> bool {
        self.cache_message_with_uid(
            thread_id, direction, sender, "", text, ts, msg_id, cli_msg_id, msg_type, content,
        )
    }

    /// Lưu một tin nhắn kèm `sender_uid` độc lập với tên hiển thị `sender` (`[HIGH-05]`).
    /// Hỗ trợ truyền tham số thứ 2 là `&str` (`"me"`/`"them"`) hoặc `bool` (`from_me`).
    /// Tự suy diễn `sender_uid` nếu truyền `""` từ `sender` (UID số / `globalId` 32 ký tự) hoặc JSON `content`.
    #[allow(clippy::too_many_arguments)]
    pub fn cache_message_with_uid(
        &self,
        thread_id: &str,
        direction: impl AsMsgDirection,
        sender: &str,
        sender_uid: &str,
        text: &str,
        ts: i64,
        msg_id: Option<&str>,
        cli_msg_id: Option<&str>,
        msg_type: &str,
        content: &str,
    ) -> bool {
        self.cache_message_inner(
            thread_id,
            direction.as_msg_direction(),
            sender,
            sender_uid,
            text,
            ts,
            msg_id,
            cli_msg_id,
            msg_type,
            content,
        )
    }

    /// Ghi đè giờ của tin đã lưu bằng giờ máy chủ. Tin tự gửi được lưu tạm theo đồng hồ máy
    /// này, lệch với giờ mà người nhận thấy. CHỈ gọi với `ts` đến từ máy chủ (WS / lịch sử).
    /// Trả `true` nếu có tin được sửa.
    pub fn adopt_server_ts(&self, thread_id: &str, msg_id: Option<&str>, ts: i64) -> bool {
        let Some(mid) = valid_msg_id(msg_id) else {
            return false;
        };
        // Chỉ nhận mốc mili-giây hợp lý, tránh ghi đè bằng 0 hoặc giá trị tính theo giây.
        if ts < 1_000_000_000_000 {
            return false;
        }
        let Ok(conn) = self.lock() else {
            return false;
        };
        let changed = conn
            .execute(
                "UPDATE messages SET ts = ?1 WHERE thread_id = ?2 AND msg_id = ?3 AND ts <> ?1",
                rusqlite::params![ts, thread_id, mid],
            )
            .unwrap_or(0);
        let _ = conn.execute(
            "UPDATE conversations SET last_ts = ?1 WHERE id = ?2 AND last_msg_id = ?3 AND last_ts <> ?1",
            rusqlite::params![ts, thread_id, mid],
        );
        changed > 0
    }

    #[allow(clippy::too_many_arguments)]
    fn cache_message_inner(
        &self,
        thread_id: &str,
        direction: &str,
        sender: &str,
        sender_uid: &str,
        text: &str,
        ts: i64,
        msg_id: Option<&str>,
        cli_msg_id: Option<&str>,
        msg_type: &str,
        content: &str,
    ) -> bool {
        let content_owned = compact_message_content(content);
        let content = content_owned.as_str();
        let clean_mid = valid_msg_id(msg_id);
        let clean_cid = valid_msg_id(cli_msg_id);
        // Không bao giờ hồi sinh tin đã nằm trong tombstone xoá (`deleted_tombstones`).
        if self.is_message_deleted(thread_id, clean_mid, clean_cid, ts) {
            return false;
        }
        let eff_sender_uid = infer_sender_uid(direction, sender, sender_uid, content);
        let incoming_is_recall = msg_type == "chat.undo" || msg_type == "recall";

        let Ok(conn) = self.lock() else {
            return false;
        };
        // A conversation deletion may have committed while waiting for the writer.
        if self.is_message_deleted(thread_id, clean_mid, clean_cid, ts) {
            return false;
        }

        let maybe_upgrade_sender =
            |conn: &rusqlite::Connection, row_id: i64, new_sender: &str, new_uid: &str| -> bool {
                if !new_uid.is_empty() {
                    if let Ok(mut st) = conn.prepare_cached(
                        "UPDATE messages SET sender_uid = COALESCE(NULLIF(sender_uid, ''), ?1) WHERE id = ?2",
                    ) {
                        let _ = st.execute(rusqlite::params![new_uid, row_id]);
                    }
                }
                let new_s = new_sender.trim();
                if new_s.is_empty() {
                    return false;
                }
                let old_sender: String = conn
                    .prepare_cached("SELECT COALESCE(sender,'') FROM messages WHERE id = ?1")
                    .and_then(|mut st| st.query_row(rusqlite::params![row_id], |r| r.get(0)))
                    .unwrap_or_default();
                let old_s = old_sender.trim();
                let is_raw = |s: &str| {
                    !s.is_empty()
                        && ((s.len() >= 6 && s.bytes().all(|b| b.is_ascii_digit()))
                            || crate::chat::looks_like_global_id(s))
                };
                let upgrade = old_s.is_empty() || (is_raw(old_s) && !is_raw(new_s));
                if upgrade {
                    if is_raw(old_s) {
                        if let Ok(mut st_uid) = conn.prepare_cached(
                            "UPDATE messages SET sender_uid = COALESCE(NULLIF(sender_uid, ''), ?1) WHERE id = ?2",
                        ) {
                            let _ = st_uid.execute(rusqlite::params![old_s, row_id]);
                        }
                    }
                    if let Ok(mut st) =
                        conn.prepare_cached("UPDATE messages SET sender = ?1 WHERE id = ?2")
                    {
                        let _ = st.execute(rusqlite::params![new_s, row_id]);
                    }
                }
                upgrade
            };

        let update_matched_row = |conn: &rusqlite::Connection,
                                  row_id: i64,
                                  old_text: &str,
                                  old_content: &str,
                                  old_mtype: &str|
         -> bool {
            let old_is_recalled = old_mtype == "chat.undo" || old_mtype == "recall";
            if old_is_recalled {
                // [CRIT-06]: Dòng đã ở trạng thái thu hồi (`chat.undo`/`recall`) là bất biến —
                // TUYỆT ĐỐI không cho tin gốc đến trễ (> 31B) ghi đè lại văn bản nhạy cảm!
                // Nếu chưa có `orig_text`, chỉ cất nội dung trễ vào kho Anti-Recall bên trong `content`.
                let updated_content = if !incoming_is_recall
                    && !old_content.contains("\"orig_text\"")
                    && (!text.trim().is_empty() || !content.trim().is_empty())
                {
                    build_recalled_content(msg_type, text, content)
                } else if old_content.trim().is_empty() {
                    "{\"recalled\":true}".to_string()
                } else {
                    old_content.to_string()
                };
                if let Ok(mut st) = conn.prepare_cached(
                    "UPDATE messages SET
                        msg_id = COALESCE(NULLIF(NULLIF(msg_id,''),'0'), ?1),
                        cli_msg_id = COALESCE(NULLIF(NULLIF(cli_msg_id,''),'0'), ?2),
                        sender_uid = COALESCE(NULLIF(sender_uid,''), ?3),
                        text = 'Tin nhắn đã được thu hồi',
                        msg_type = 'chat.undo',
                        content = ?4,
                        reactions = NULL
                     WHERE id = ?5",
                ) {
                    let _ = st.execute(rusqlite::params![
                        clean_mid,
                        clean_cid,
                        eff_sender_uid,
                        updated_content,
                        row_id,
                    ]);
                }
                return maybe_upgrade_sender(conn, row_id, sender, &eff_sender_uid);
            }

            if incoming_is_recall {
                let preserved = build_recalled_content(old_mtype, old_text, old_content);
                if let Ok(mut st) = conn.prepare_cached(
                    "UPDATE messages SET
                        msg_id = COALESCE(NULLIF(NULLIF(msg_id,''),'0'), ?1),
                        cli_msg_id = COALESCE(NULLIF(NULLIF(cli_msg_id,''),'0'), ?2),
                        sender_uid = COALESCE(NULLIF(sender_uid,''), ?3),
                        text = 'Tin nhắn đã được thu hồi',
                        msg_type = 'chat.undo',
                        content = ?4,
                        reactions = NULL
                     WHERE id = ?5",
                ) {
                    let _ = st.execute(rusqlite::params![
                        clean_mid,
                        clean_cid,
                        eff_sender_uid,
                        preserved,
                        row_id,
                    ]);
                }
                return maybe_upgrade_sender(conn, row_id, sender, &eff_sender_uid);
            }

            let better_text = text != "[Tin nhắn]"
                && text != "[Tệp]"
                && (old_text == "[Tin nhắn]"
                    || old_text == "[Tệp]"
                    || text.len() > old_text.len());
            let merged_content = Self::merge_message_content(old_content, content);
            if let Ok(mut st) = conn.prepare_cached(
                "UPDATE messages SET
                    msg_id = COALESCE(NULLIF(NULLIF(msg_id,''),'0'), ?1),
                    cli_msg_id = COALESCE(NULLIF(NULLIF(cli_msg_id,''),'0'), ?2),
                    sender_uid = COALESCE(NULLIF(sender_uid,''), ?3),
                    text = CASE WHEN ?4 THEN ?5 ELSE text END,
                    msg_type = CASE WHEN COALESCE(msg_type,'') = '' THEN ?6 ELSE msg_type END,
                    content = ?7
                 WHERE id = ?8",
            ) {
                let _ = st.execute(rusqlite::params![
                    clean_mid,
                    clean_cid,
                    eff_sender_uid,
                    better_text,
                    text,
                    msg_type,
                    merged_content,
                    row_id,
                ]);
            }
            maybe_upgrade_sender(conn, row_id, sender, &eff_sender_uid)
        };

        // 1) Ưu tiên dedupe theo globalMsgId (`idx_messages_msgid_only`).
        if let Some(mid) = clean_mid {
            let found: Option<(i64, String, String, String)> = conn
                .prepare_cached(
                    "SELECT id, COALESCE(text,''), COALESCE(content,''), COALESCE(msg_type,'')
                     FROM messages WHERE msg_id=?1 AND thread_id=?2 LIMIT 1",
                )
                .and_then(|mut st| {
                    st.query_row(rusqlite::params![mid, thread_id], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })
                })
                .ok();
            if let Some((row_id, old_text, old_content, old_mtype)) = found {
                return update_matched_row(&conn, row_id, &old_text, &old_content, &old_mtype);
            }
        }
        // 2) Dedupe theo `(cli_msg_id, thread_id)` khi `cli_msg_id` hợp lệ (`idx_messages_climid_only`).
        if let Some(cid) = clean_cid {
            let found: Option<(i64, String, String, String)> = conn
                .prepare_cached(
                    "SELECT id, COALESCE(text,''), COALESCE(content,''), COALESCE(msg_type,'')
                     FROM messages WHERE cli_msg_id=?1 AND thread_id=?2 LIMIT 1",
                )
                .and_then(|mut st| {
                    st.query_row(rusqlite::params![cid, thread_id], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })
                })
                .ok();
            if let Some((row_id, old_text, old_content, old_mtype)) = found {
                return update_matched_row(&conn, row_id, &old_text, &old_content, &old_mtype);
            }
        }
        // Khi bản ghi mới đã có `msg_id` (từ sync/server/WS) và bước tra
        // theo `msg_id` ở trên không thấy, chỉ được gộp mờ theo 15s với bản ghi
        // cục bộ chưa có `msg_id` (optimistic/preload cũ). Nếu cả hai đều có
        // `msg_id` khác nhau (vd: gửi nhiều ảnh/file/sticker trong 15s), KHÔNG
        // được coi là trùng kẻo mất tin lặng lẽ.
        let low_c = content.to_ascii_lowercase();
        let is_call_log = low_c.contains("recommened.calltime")
            || low_c.contains("recommened.groupcall")
            || low_c.contains("recommened.misscall")
            || low_c.contains("recommened.calling")
            || low_c.contains("recommened.receivecall");
        if is_call_log {
            if let Some(call_id) = Self::extract_call_id(content) {
                let pat = format!("%{call_id}%");
                let existing_call: Option<(i64, String, String)> = conn
                    .prepare_cached(
                        "SELECT id, COALESCE(text,''), COALESCE(content,'') FROM messages
                         WHERE thread_id=?1 AND msg_type='chat.recommended' AND content LIKE ?2
                         ORDER BY id DESC LIMIT 10",
                    )
                    .ok()
                    .and_then(|mut stmt| {
                        let rows = stmt
                            .query_map(rusqlite::params![thread_id, pat], |r| {
                                Ok((
                                    r.get::<_, i64>(0)?,
                                    r.get::<_, String>(1)?,
                                    r.get::<_, String>(2)?,
                                ))
                            })
                            .ok()?;
                        for row in rows.flatten() {
                            if Self::extract_call_id(&row.2).as_deref() == Some(call_id.as_str()) {
                                return Some(row);
                            }
                        }
                        None
                    });
                if let Some((row_id, old_text, old_content)) = existing_call {
                    let merged = Self::merge_call_content(&old_content, content);
                    let better_text = !text.is_empty()
                        && text != "[Tin nhắn]"
                        && text != "[Cuộc gọi]"
                        && text != "sendGroupCallMessage"
                        && text != "sendBubbleMessage"
                        && (old_text.is_empty()
                            || old_text == "[Tin nhắn]"
                            || old_text == "[Cuộc gọi]"
                            || old_text == "sendGroupCallMessage");
                    if let Ok(mut st) = conn.prepare_cached(
                        "UPDATE messages SET
                            msg_id = COALESCE(NULLIF(NULLIF(msg_id,''),'0'), ?1),
                            cli_msg_id = COALESCE(NULLIF(NULLIF(cli_msg_id,''),'0'), ?2),
                            sender_uid = COALESCE(NULLIF(sender_uid,''), ?3),
                            text = CASE WHEN ?4 THEN ?5 ELSE text END,
                            content = ?6
                         WHERE id = ?7",
                    ) {
                        let _ = st.execute(rusqlite::params![
                            clean_mid,
                            clean_cid,
                            eff_sender_uid,
                            better_text,
                            text,
                            merged,
                            row_id,
                        ]);
                    }
                    return false;
                }
            }
        }
        let exists: Option<(i64, String, String, String)> = if is_call_log && clean_mid.is_some() {
            None
        } else if clean_mid.is_some() {
            let optimistic = conn
                .prepare_cached(
                    "SELECT id, COALESCE(text,''), COALESCE(content,''), COALESCE(msg_type,'')
                     FROM messages
                     WHERE thread_id=?1 AND direction=?2 AND text=?3
                       AND (msg_id IS NULL OR msg_id = '' OR msg_id = '0')
                       AND ABS(ts - ?4) < 15000
                     LIMIT 1",
                )
                .and_then(|mut st| {
                    st.query_row(rusqlite::params![thread_id, direction, text, ts], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })
                })
                .ok();
            if optimistic.is_some() {
                optimistic
            } else if !is_generic_media_label(text) {
                conn.prepare_cached(
                    "SELECT id, COALESCE(text,''), COALESCE(content,''), COALESCE(msg_type,'')
                     FROM messages
                     WHERE thread_id=?1 AND direction=?2 AND ts=?3
                       AND COALESCE(msg_type,'')=?4 AND text=?5
                     LIMIT 1",
                )
                .and_then(|mut st| {
                    st.query_row(
                        rusqlite::params![thread_id, direction, ts, msg_type, text],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                })
                .ok()
            } else {
                let pfx = content_dedupe_prefix(content);
                if pfx.is_empty() {
                    None
                } else {
                    conn.prepare_cached(
                        "SELECT id, COALESCE(text,''), COALESCE(content,''), COALESCE(msg_type,'')
                         FROM messages
                         WHERE thread_id=?1 AND direction=?2 AND ts=?3
                           AND COALESCE(msg_type,'')=?4 AND text=?5
                           AND substr(trim(COALESCE(content,'')), 1, 96) = ?6
                         LIMIT 1",
                    )
                    .and_then(|mut st| {
                        st.query_row(
                            rusqlite::params![thread_id, direction, ts, msg_type, text, pfx],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                        )
                    })
                    .ok()
                }
            }
        } else {
            conn.prepare_cached(
                "SELECT id, COALESCE(text,''), COALESCE(content,''), COALESCE(msg_type,'')
                 FROM messages
                 WHERE thread_id=?1 AND direction=?2 AND text=?3 AND ABS(ts - ?4) < 15000
                 LIMIT 1",
            )
            .and_then(|mut st| {
                st.query_row(rusqlite::params![thread_id, direction, text, ts], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
            })
            .ok()
        };
        if let Some((row_id, old_text, old_content, old_mtype)) = exists {
            let old_is_recalled = old_mtype == "chat.undo" || old_mtype == "recall";
            if old_is_recalled {
                return update_matched_row(&conn, row_id, &old_text, &old_content, &old_mtype);
            }
            let merged_content = Self::merge_message_content(&old_content, content);
            if let Ok(mut st) = conn.prepare_cached(
                "UPDATE messages SET
                    msg_id = COALESCE(NULLIF(NULLIF(msg_id,''),'0'), ?1),
                    cli_msg_id = COALESCE(NULLIF(NULLIF(cli_msg_id,''),'0'), ?2),
                    sender_uid = COALESCE(NULLIF(sender_uid,''), ?3),
                    msg_type = CASE WHEN COALESCE(msg_type,'') = '' THEN ?4 ELSE msg_type END,
                    content = ?5
                 WHERE id = ?6",
            ) {
                let _ = st.execute(rusqlite::params![
                    clean_mid,
                    clean_cid,
                    eff_sender_uid,
                    msg_type,
                    merged_content,
                    row_id,
                ]);
            }
            return maybe_upgrade_sender(&conn, row_id, sender, &eff_sender_uid);
        }
        conn.prepare_cached(
            "INSERT INTO messages (thread_id, direction, sender, sender_uid, text, ts, msg_id, cli_msg_id, msg_type, content)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        )
        .and_then(|mut st| {
            st.execute(rusqlite::params![
                thread_id,
                direction,
                sender,
                eff_sender_uid,
                text,
                ts,
                clean_mid,
                clean_cid,
                msg_type,
                content,
            ])
        })
        .is_ok()
    }

    /// Giới hạn mặc định gửi lên `GET /api/preloadconvers/get-last-msgs`:
    /// tối đa 60 hội thoại mới nhất và <= 2600 byte JSON thô để sau AES+Base64
    /// query string luôn < 4 KB (tránh lỗi HTTP 414 URI Too Long của Nginx Zalo).
    pub const LOCAL_MSG_MAP_MAX_THREADS: usize = 60;
    pub const LOCAL_MSG_MAP_MAX_BYTES: usize = 2600;

    /// Mốc tin cuối đã có cho tối đa 60 hội thoại gần nhất (`{"threadId":"msgId"}`).
    pub fn local_msg_map(&self) -> String {
        self.local_latest_ts_and_msg_map(
            Self::LOCAL_MSG_MAP_MAX_THREADS,
            Self::LOCAL_MSG_MAP_MAX_BYTES,
        )
        .0
    }

    /// Trả đồng thời:
    /// 1) Chuỗi JSON `{"threadId":"msgId"}` đã giới hạn theo `max_threads` hội thoại
    ///    hoạt động gần nhất (và ngân sách byte `max_json_bytes`) để tránh HTTP 414.
    /// 2) Bảng `thread_id -> latest_ts` cục bộ cho toàn bộ hội thoại trong DB để
    ///    đối chiếu phát hiện hội thoại vừa có tin mới trên server cần đồng bộ nền.
    pub fn local_latest_ts_and_msg_map(
        &self,
        max_threads: usize,
        max_json_bytes: usize,
    ) -> (String, std::collections::HashMap<String, i64>) {
        self.with_read(|conn| {
            let mut tids: Vec<String> = Vec::new();
            if let Ok(mut st) = conn.prepare_cached("SELECT DISTINCT thread_id FROM messages") {
                if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
                    tids = rows.flatten().collect();
                }
            }
            let mut local_ts = std::collections::HashMap::with_capacity(tids.len());
            let mut candidates: Vec<(i64, String, String)> = Vec::with_capacity(tids.len());
            if let Ok(mut st_last) = conn.prepare_cached(
                "SELECT ts, msg_id FROM messages WHERE thread_id = ?1 ORDER BY ts DESC, id DESC LIMIT 1",
            ) {
                for tid in tids {
                    if let Ok((ts, mid_opt)) = st_last.query_row(rusqlite::params![&tid], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
                    }) {
                        if ts > 0 {
                            local_ts.insert(tid.clone(), ts);
                        }
                        if let Some(mid) = mid_opt {
                            if !mid.trim().is_empty() {
                                candidates.push((ts, tid, mid));
                            }
                        }
                    }
                }
            }
            // Ưu tiên hội thoại mới nhất (ts giảm dần), tie-break theo tid để kết quả ổn định.
            candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let cap = max_threads.min(candidates.len());
            let mut map = serde_json::Map::with_capacity(cap);
            // Ước lượng độ dài JSON (`{` + `"k":"v",` + `}`) để giữ chặt trong ngân sách byte.
            let mut est_bytes: usize = 2;
            for (_, tid, mid) in candidates.into_iter().take(cap) {
                let entry_bytes = tid.len() + mid.len() + 6;
                if !map.is_empty() && est_bytes + entry_bytes > max_json_bytes {
                    break;
                }
                est_bytes += entry_bytes;
                map.insert(tid, Value::String(mid));
            }
            let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
            (json, local_ts)
        })
        .unwrap_or_else(|_| ("{}".into(), std::collections::HashMap::new()))
    }

    /// Tin mới nhất còn hiển thị của thread để làm preview khi server không trả
    /// text (get-last-msgs thiếu) — trả (msg_type, text, ts).
    /// Bỏ qua notice `chat.delete` và các tin đã bị xoá; giải mã text hệ thống.
    /// Lịch sử bình chọn của một nhóm: quét `content` chứa poll từ tin mới về cũ.
    /// Trả `(ts, content_json)` thô — UI tự parse bằng `parse_poll_value`.
    pub fn polls_for_thread(&self, thread_id: &str, limit: usize) -> Vec<(i64, String)> {
        self.with_read(|conn| {
            let Ok(mut stmt) = conn.prepare_cached(
                "SELECT ts, COALESCE(content,'') FROM messages
                 WHERE thread_id = ?1
                   AND (COALESCE(msg_type,'') LIKE '%poll%' OR COALESCE(content,'') LIKE '%poll_id%' OR COALESCE(content,'') LIKE '%pollDetail%')
                 ORDER BY ts DESC LIMIT ?2",
            ) else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map(
                rusqlite::params![thread_id, limit as i64],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            ) else {
                return Vec::new();
            };
            rows.filter_map(|r| r.ok())
                .filter(|(_, c)| !c.trim().is_empty())
                .collect()
        })
        .unwrap_or_default()
    }

    pub fn latest_preview(&self, thread_id: &str) -> Option<(String, String, i64)> {
        self.latest_preview_with_who(thread_id)
            .map(|(mt, text, ts, _, _)| (mt, text, ts))
    }

    /// Trả tin hiệu lực mới nhất kèm `(msg_type, text, ts, direction, sender)` —
    /// bỏ qua `chat.delete`, tin đã xoá, tin bị ẩn (`hidden=1`) và tin trong thùng rác (`trashed=1`).
    pub fn latest_preview_with_who(
        &self,
        thread_id: &str,
    ) -> Option<(String, String, i64, String, String)> {
        let ram_deleted = self
            .deleted_ids
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        self.with_read(|conn| {
            let db_del = deleted_msg_ids_from_conn(conn, thread_id);
            latest_preview_from_conn_with_deleted(conn, thread_id, &ram_deleted, Some(&db_del))
        })
        .ok()
        .flatten()
    }

    /// Nạp preview mới nhất theo lô cho nhiều hội thoại trong ĐÚNG 1 lần khóa kết nối đọc WAL,
    /// gom toàn bộ `chat.delete` trong 1 truy vấn partial index duy nhất thay vì lặp `N_threads` lần (`[CRIT-04]`).
    pub fn latest_previews_batch(
        &self,
        thread_ids: &[String],
    ) -> std::collections::HashMap<String, (String, String, i64, String, String)> {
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
                if let Some(p) = latest_preview_from_conn_with_deleted(
                    conn,
                    tid,
                    &ram_deleted,
                    db_deleted_by_tid.get(tid),
                ) {
                    out.insert(tid.clone(), p);
                }
            }
            out
        })
        .unwrap_or_default()
    }

    /// Id các tin bị xoá theo notice `chat.delete` trong thread.
    pub fn deleted_msg_ids(&self, thread_id: &str) -> std::collections::HashSet<String> {
        self.with_read(|conn| deleted_msg_ids_from_conn(conn, thread_id))
            .unwrap_or_default()
    }

    /// Kiểm tra nhanh (O(1) trong RAM) xem tin nhắn đã nằm trong tombstone xoá chưa
    /// (khớp theo `msg_id`, `cli_msg_id`, hoặc cặp `ts:{thread_id}:{ts}`).
    pub fn is_message_deleted(
        &self,
        thread_id: &str,
        msg_id: Option<&str>,
        cli_msg_id: Option<&str>,
        ts: i64,
    ) -> bool {
        let Ok(dg) = self.deleted_ids.lock() else {
            return false;
        };
        if dg.is_empty() {
            return false;
        }
        if let Some(m) = valid_msg_id(msg_id) {
            if dg.contains(m) {
                return true;
            }
        }
        if let Some(c) = valid_msg_id(cli_msg_id) {
            if dg.contains(c) {
                return true;
            }
        }
        if ts > 0 && !thread_id.trim().is_empty() {
            let ts_key = format!("ts:{}:{ts}", thread_id.trim());
            if dg.contains(&ts_key) {
                return true;
            }
        }
        thread_tombstone_keys(thread_id, msg_id, cli_msg_id).any(|key| dg.contains(&key))
    }

    /// Kiểm tra O(1) trên RAM xem tin có đang bị chuyển vào thùng rác hoặc ẩn cục bộ không
    /// (tránh `get-last-msgs` chạy SQL lặp hoặc đưa lại lên preview sidebar).
    pub fn is_message_trashed_or_hidden(
        &self,
        thread_id: &str,
        msg_id: Option<&str>,
        cli_msg_id: Option<&str>,
        ts: i64,
    ) -> bool {
        let Ok(tg) = self.trashed_or_hidden_ids.lock() else {
            return false;
        };
        if tg.is_empty() {
            return false;
        }
        if let Some(m) = valid_msg_id(msg_id) {
            if tg.contains(m) {
                return true;
            }
        }
        if let Some(c) = valid_msg_id(cli_msg_id) {
            if tg.contains(c) {
                return true;
            }
        }
        if ts > 0 && !thread_id.trim().is_empty() {
            let ts_key = format!("ts:{}:{ts}", thread_id.trim());
            if tg.contains(&ts_key) {
                return true;
            }
        }
        false
    }

    /// Tra nhanh `conv_type` (`"group"`, `"user"`, `"oa"`, `"cloud"`) từ bảng `conversations` theo khoá chính.
    pub fn conversation_type(&self, id: &str) -> Option<String> {
        let tid = id.trim();
        if tid.is_empty() || tid == "0" {
            return None;
        }
        self.with_read(|conn| {
            conn.prepare_cached("SELECT conv_type FROM conversations WHERE id = ?1 LIMIT 1")
                .and_then(|mut st| st.query_row(rusqlite::params![tid], |r| r.get::<_, String>(0)))
                .ok()
        })
        .ok()
        .flatten()
    }

    /// Xoá các tin theo `msg_id` hoặc `cli_msg_id` trong 1 transaction `Immediate`,
    /// lưu tombstone bền vào `deleted_tombstones` (gồm cả `ts:{tid}:{ts}`) cắt tỉa theo `deleted_at DESC`
    /// để `get-last-msgs` / `sync-v2` không hồi sinh tin đã xoá, và cập nhật lại preview `conversations`.
    pub fn delete_messages_by_ids(&self, ids: &[String]) -> usize {
        self.delete_messages_by_ids_with_threads(ids).0
    }

    /// Giống `delete_messages_by_ids` nhưng trả thêm danh sách `thread_id` thực sự bị ảnh hưởng
    /// để tầng realtime/UI cập nhật tức thì mà không cần đoán lại `thread_id`.
    pub fn delete_messages_by_ids_with_threads(&self, ids: &[String]) -> (usize, Vec<String>) {
        if ids.is_empty() {
            return (0, Vec::new());
        }
        let Ok(mut conn) = self.lock() else {
            return (0, Vec::new());
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return (0, Vec::new());
        };
        let mut touched_threads = std::collections::HashSet::new();
        let mut tombstones: Vec<String> = Vec::new();
        let mut removed = 0usize;
        {
            let mut st_meta = tx
                .prepare_cached(
                    "SELECT thread_id, COALESCE(msg_id, ''), COALESCE(cli_msg_id, ''), COALESCE(ts, 0), COALESCE(trashed, 0)
                     FROM messages WHERE id = ?1",
                )
                .ok();
            let mut st_del = tx
                .prepare_cached("DELETE FROM messages WHERE id = ?1")
                .ok();

            for id in ids {
                let id = id.trim();
                if id.is_empty() || id == "0" {
                    continue;
                }
                let matched_rowids = find_message_rowids_by_ids(&tx, id, id);
                let mut any_preserved_trash = false;
                for row_id in matched_rowids {
                    let mut is_trashed = false;
                    if let Some(ref mut sm) = st_meta {
                        if let Ok((tid, mid, cid, ts, trashed_flag)) =
                            sm.query_row(rusqlite::params![row_id], |r| {
                                Ok((
                                    r.get::<_, String>(0)?,
                                    r.get::<_, String>(1)?,
                                    r.get::<_, String>(2)?,
                                    r.get::<_, i64>(3)?,
                                    r.get::<_, i64>(4)?,
                                ))
                            })
                        {
                            is_trashed = trashed_flag != 0;
                            touched_threads.insert(tid.clone());
                            if !is_trashed {
                                if !tid.trim().is_empty() && ts > 0 {
                                    tombstones.push(format!("ts:{}:{ts}", tid.trim()));
                                }
                                if !mid.trim().is_empty() && mid != "0" {
                                    tombstones.push(mid);
                                }
                                if !cid.trim().is_empty() && cid != "0" {
                                    tombstones.push(cid);
                                }
                            }
                        }
                    }
                    if is_trashed {
                        // Bản ghi đang nằm trong Thùng rác cục bộ (`trashed = 1`): giữ nguyên
                        // để không bị echo `chat.delete` từ server Zalo xoá cứng mất bản sao.
                        any_preserved_trash = true;
                        continue;
                    }
                    if let Some(ref mut sd) = st_del {
                        if let Ok(n) = sd.execute(rusqlite::params![row_id]) {
                            removed += n;
                        }
                    }
                }
                if !any_preserved_trash {
                    tombstones.push(id.to_string());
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
        if tx.commit().is_err() {
            return (0, Vec::new());
        }
        if !tombstones.is_empty() {
            if let Ok(mut dg) = self.deleted_ids.lock() {
                if pruned || dg.len() + tombstones.len() > MAX_DELETED_TOMBSTONES {
                    *dg = load_deleted_ids_from_conn(&conn);
                } else {
                    for tk in tombstones {
                        let clean = tk.trim();
                        if !clean.is_empty() && clean != "0" {
                            dg.insert(clean.to_string());
                        }
                    }
                }
            }
        }
        let mut touched_vec: Vec<String> = touched_threads
            .into_iter()
            .filter(|t| !t.trim().is_empty() && t != "0")
            .collect();
        touched_vec.sort();
        (removed, touched_vec)
    }

    /// Đồng bộ lại `conversations.last_*` từ tin mới nhất còn lại trong bảng `messages`.
    pub fn refresh_conversation_last(&self, thread_id: &str) {
        let tid = thread_id.trim();
        if tid.is_empty() || tid == "0" {
            return;
        }
        if let Ok(conn) = self.lock() {
            refresh_conversation_last_in_conn(&conn, tid);
        }
    }

    /// Đánh dấu thu hồi (`chat.undo`) cho các tin gốc theo `msg_id` hoặc `cli_msg_id`,
    /// đồng thời cập nhật lại preview hội thoại nếu tin vừa thu hồi là tin mới nhất.
    pub fn recall_messages_by_ids(&self, ids: &[String]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let Ok(mut conn) = self.lock() else {
            return 0;
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return 0;
        };
        let updated = recall_messages_in_conn(&tx, ids);
        let _ = tx.commit();
        updated
    }

    /// Ghi nhớ tên hiển thị của uid (bỏ qua uid/name rỗng). Ghi đè tên cũ
    /// bằng tên mới để kết quả tìm bạn bè/history cập nhật dần.
    pub fn remember_user(&self, uid: &str, name: &str) {
        let uid = uid.trim();
        let name = name.trim();
        if uid.is_empty() || name.is_empty() {
            return;
        }
        if let Ok(conn) = self.lock() {
            let _ = conn.execute(
                "INSERT INTO user_names (uid, name) VALUES (?1, ?2)
                 ON CONFLICT(uid) DO UPDATE SET name = excluded.name",
                rusqlite::params![uid, name],
            );
        }
    }

    /// Ghi lô hàng trăm `(uid, name)` trong đúng 1 transaction SQLite (dùng cho phase `conversation` sync).
    pub fn remember_users_batch(&self, pairs: &[(String, String)]) {
        if pairs.is_empty() {
            return;
        }
        let Ok(mut conn) = self.lock() else {
            return;
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) else {
            return;
        };
        if let Ok(mut stmt) = tx.prepare_cached(
            "INSERT INTO user_names (uid, name) VALUES (?1, ?2)
             ON CONFLICT(uid) DO UPDATE SET name = excluded.name",
        ) {
            for (uid, name) in pairs {
                let u = uid.trim();
                let n = name.trim();
                if u.is_empty() || n.is_empty() {
                    continue;
                }
                let _ = stmt.execute(rusqlite::params![u, n]);
            }
        }
        let _ = tx.commit();
    }

    /// Toàn bộ uid → tên đã biết (dùng cho `history.reaction_users`).
    pub fn user_names(&self) -> std::collections::HashMap<String, String> {
        self.with_read(user_names_from_conn).unwrap_or_default()
    }

    pub fn history(
        &self,
        thread_id: &str,
        before_ts: Option<i64>,
        after_ts: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Value>, String> {
        let before = before_ts.unwrap_or(i64::MAX);
        let ram_deleted = self
            .deleted_ids
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();

        struct RawHistoryRow {
            row_id: i64,
            direction: String,
            text: String,
            raw_sender: String,
            ts: i64,
            msg_type: String,
            content: String,
            msg_id: String,
            cli_msg_id: String,
            starred: bool,
            reactions_raw: Option<String>,
            hidden: bool,
            db_sender_uid: String,
        }

        let (out, repaired_reactions) = self.with_read(
            |conn| -> Result<(Vec<Value>, Vec<(i64, String)>), String> {
                let mut deleted = deleted_msg_ids_from_conn(conn, thread_id);
                for k in &ram_deleted {
                    deleted.insert(k.clone());
                }
                let mut name_cache: std::collections::HashMap<String, String> =
                    std::collections::HashMap::new();
                let (max_seen_id, max_deliver_id): (i64, i64) = conn
                    .query_row(
                        "SELECT COALESCE(MAX(seen_msg_id), 0), COALESCE(MAX(deliver_msg_id), 0)
                         FROM conv_msg_status WHERE thread_id = ?1",
                        rusqlite::params![thread_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap_or((0, 0));
                let (sql, order_desc) = match after_ts {
                    Some(_) => (
                        "SELECT id, direction, text, sender, ts, msg_type, content, msg_id, cli_msg_id, starred, reactions, COALESCE(hidden,0), COALESCE(sender_uid,'') FROM messages
                         WHERE thread_id = ?1 AND ts > ?2 AND COALESCE(trashed,0) = 0 ORDER BY ts ASC, id ASC LIMIT ?3",
                        false,
                    ),
                    None => (
                        "SELECT id, direction, text, sender, ts, msg_type, content, msg_id, cli_msg_id, starred, reactions, COALESCE(hidden,0), COALESCE(sender_uid,'') FROM messages
                         WHERE thread_id = ?1 AND ts < ?2 AND COALESCE(trashed,0) = 0 ORDER BY ts DESC, id DESC LIMIT ?3",
                        true,
                    ),
                };
                // DB cũ hiếm khi thiếu cột `sender_uid`/`hidden`/`reactions`: fallback tuần tự an toàn.
                let mut has_sender_uid = true;
                let mut has_hidden = true;
                let mut has_reactions = true;
                let mut stmt = match conn.prepare_cached(sql) {
                    Ok(st) => st,
                    Err(_) => {
                        has_sender_uid = false;
                        let sql1 = sql.replace(", COALESCE(sender_uid,'')", "");
                        match conn.prepare_cached(&sql1) {
                            Ok(st) => st,
                            Err(_) => {
                                has_hidden = false;
                                let sql2 = sql1
                                    .replace(", COALESCE(hidden,0)", "")
                                    .replace(" AND COALESCE(trashed,0) = 0", "");
                                match conn.prepare_cached(&sql2) {
                                    Ok(st) => st,
                                    Err(_) => {
                                        has_reactions = false;
                                        let fallback =
                                            sql2.replace(", starred, reactions", ", starred");
                                        conn.prepare_cached(&fallback)
                                            .map_err(|e| e.to_string())?
                                    }
                                }
                            }
                        }
                    }
                };
                let map_raw_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<RawHistoryRow> {
                    Ok(RawHistoryRow {
                        row_id: r.get::<_, i64>(0)?,
                        direction: r.get::<_, String>(1)?,
                        text: r.get::<_, String>(2)?,
                        raw_sender: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        ts: r.get::<_, i64>(4)?,
                        msg_type: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                        content: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                        msg_id: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                        cli_msg_id: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                        starred: r.get::<_, Option<i64>>(9)?.unwrap_or(0) == 1,
                        reactions_raw: if has_reactions {
                            r.get::<_, Option<String>>(10)?
                        } else {
                            None
                        },
                        hidden: if has_reactions && has_hidden {
                            r.get::<_, Option<i64>>(11)?.unwrap_or(0) == 1
                        } else {
                            false
                        },
                        db_sender_uid: if has_reactions && has_hidden && has_sender_uid {
                            r.get::<_, Option<String>>(12)?.unwrap_or_default()
                        } else {
                            String::new()
                        },
                    })
                };

                let mut raw_rows: Vec<RawHistoryRow> = stmt
                    .query_map(
                        rusqlite::params![thread_id, after_ts.unwrap_or(before), limit as i64],
                        map_raw_row,
                    )
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string())?;
                drop(stmt);

                // [MED-04]: Khi phân trang ngược (`before_ts` / `after_ts.is_none()`) chạm đúng trần `limit`,
                // nạp nốt tối đa 20 dòng anh em có cùng `ts = min_ts AND id < min_id` để các ảnh trong cùng
                // 1 album gửi cùng millisecond không bao giờ bị chẻ đôi hay rơi mất qua biên `ts < oldest.ts`!
                if order_desc
                    && has_reactions
                    && has_hidden
                    && has_sender_uid
                    && limit > 0
                    && raw_rows.len() == limit as usize
                {
                    if let Some(oldest) = raw_rows.last() {
                        let min_ts = oldest.ts;
                        let min_id = oldest.row_id;
                        if let Ok(mut sib_stmt) = conn.prepare_cached(
                            "SELECT id, direction, text, sender, ts, msg_type, content, msg_id, cli_msg_id, starred, reactions, COALESCE(hidden,0), COALESCE(sender_uid,'')
                             FROM messages
                             WHERE thread_id = ?1 AND ts = ?2 AND id < ?3 AND COALESCE(trashed,0) = 0
                             ORDER BY id DESC LIMIT 20",
                        ) {
                            if let Ok(sibs) = sib_stmt.query_map(
                                rusqlite::params![thread_id, min_ts, min_id],
                                map_raw_row,
                            ) {
                                raw_rows.extend(sibs.flatten());
                            }
                        }
                    }
                }

                let mut out = Vec::with_capacity(raw_rows.len());
                let mut repairs: Vec<(i64, String)> = Vec::new();
                for raw in raw_rows {
                    if raw.msg_type == "chat.delete" {
                        continue;
                    }
                    if is_deleted(&deleted, &raw.msg_id, &raw.cli_msg_id) {
                        continue;
                    }
                    let ts_key = format!("ts:{}:{ts}", thread_id.trim(), ts = raw.ts);
                    if raw.ts > 0 && ram_deleted.contains(&ts_key) {
                        continue;
                    }
                    let sender_uid = if !raw.db_sender_uid.trim().is_empty() {
                        raw.db_sender_uid.trim().to_string()
                    } else if (!raw.raw_sender.is_empty()
                        && raw.raw_sender.chars().all(|c| c.is_ascii_digit()))
                        || crate::chat::looks_like_global_id(&raw.raw_sender)
                    {
                        raw.raw_sender.clone()
                    } else {
                        String::new()
                    };
                    let mut final_text = raw.text;
                    if should_decode_text(&raw.msg_type, &raw.content, &final_text) {
                        if let Some(decoded) =
                            decode_action_text(&raw.msg_type, &raw.content, &final_text)
                        {
                            if !decoded.trim().is_empty() {
                                final_text = decoded;
                            }
                        }
                    }
                    let mut reactions_val = raw
                        .reactions_raw
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .unwrap_or_else(|| serde_json::json!({}));

                    // [CRIT-04]: KHÔNG GỌI `UPDATE` trên `read_conn` (`query_only = ON`)!
                    // Gom `(row_id, json_str)` để ghi hàng loạt trên `self.lock()` ngay sau khi nhả `read_conn`.
                    let cur_rx_total: usize = reactions_val
                        .as_object()
                        .map(|m| {
                            m.values()
                                .filter_map(|v| v.as_array())
                                .map(|a| a.len())
                                .sum()
                        })
                        .unwrap_or(0);
                    if raw.msg_type != "chat.undo"
                        && raw.msg_type != "recall"
                        && (!raw.msg_id.is_empty() || !raw.cli_msg_id.is_empty())
                    {
                        if let Some(rebuilt) =
                            Self::recompute_reactions_from_ledger(conn, &raw.msg_id, &raw.cli_msg_id)
                        {
                            let ledger_total: usize = rebuilt.values().map(|v| v.len()).sum();
                            if ledger_total > 0 && (cur_rx_total == 0 || ledger_total > cur_rx_total)
                            {
                                let json_str = serde_json::to_string(&rebuilt)
                                    .unwrap_or_else(|_| "{}".into());
                                if let Ok(v) = serde_json::from_str::<Value>(&json_str) {
                                    reactions_val = v;
                                }
                                repairs.push((raw.row_id, json_str));
                            }
                        }
                    }

                    let mut reaction_users = serde_json::Map::new();
                    if let Some(map) = reactions_val.as_object() {
                        for uids in map.values() {
                            let Some(arr) = uids.as_array() else { continue };
                            for uid in arr {
                                let Some(uid) = uid.as_str() else { continue };
                                if uid.is_empty() || reaction_users.contains_key(uid) {
                                    continue;
                                }
                                let uname = name_cache
                                    .entry(uid.to_string())
                                    .or_insert_with(|| {
                                        conn.prepare_cached(
                                            "SELECT name FROM user_names WHERE uid = ?1 LIMIT 1",
                                        )
                                        .ok()
                                        .and_then(|mut s| {
                                            s.query_row(rusqlite::params![uid], |r| {
                                                r.get::<_, String>(0)
                                            })
                                            .ok()
                                        })
                                        .unwrap_or_default()
                                    })
                                    .clone();
                                reaction_users.insert(uid.to_string(), Value::String(uname));
                            }
                        }
                    }
                    let mut row = serde_json::json!({
                        "from": raw.direction,
                        "text": final_text,
                        "sender": raw.raw_sender,
                        "senderUid": sender_uid,
                        "ts": raw.ts,
                        "msg_type": raw.msg_type,
                        "content": raw.content,
                        "msgId": raw.msg_id,
                        "cliMsgId": raw.cli_msg_id,
                        "starred": raw.starred,
                        "reactions": reactions_val,
                        "hidden": raw.hidden,
                        "reaction_users": Value::Object(reaction_users),
                    });
                    if row.get("from").and_then(Value::as_str) == Some("me") {
                        if let Ok(mid_num) = raw.msg_id.parse::<i64>() {
                            if mid_num > 0 {
                                let is_seen = max_seen_id > 0 && mid_num <= max_seen_id;
                                let is_deliv =
                                    is_seen || (max_deliver_id > 0 && mid_num <= max_deliver_id);
                                row["seen"] = Value::Bool(is_seen);
                                row["delivered"] = Value::Bool(is_deliv);
                            }
                        }
                    }
                    out.push(row);
                }
                if order_desc {
                    out.reverse();
                }
                Ok((out, repairs))
            },
        )??;

        if !repaired_reactions.is_empty() {
            // Dùng `try_lock()` không chờ: đường đọc `history()` tuyệt đối không bị treo theo khoá ghi
            // khi sync/FTS5 đang bận (dữ liệu trả ra trong `out` đã có sẵn `reactions_val` chính xác).
            if let Ok(mut wconn) = self.conn.try_lock() {
                if let Ok(tx) =
                    wconn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                {
                    if let Ok(mut upd) =
                        tx.prepare_cached("UPDATE messages SET reactions = ?1 WHERE id = ?2")
                    {
                        for (row_id, json_str) in repaired_reactions {
                            let _ = upd.execute(rusqlite::params![json_str, row_id]);
                        }
                    }
                    let _ = tx.commit();
                }
            }
        }

        Ok(out)
    }

    /// Đọc trực tiếp cửa sổ ngữ cảnh quanh mốc `target_ts` (`before` tin cũ hơn/bằng + `after` tin mới hơn)
    /// dùng thẳng index `(thread_id, ts)` trên `read_conn` (< 2ms kể cả khi tin cách hiện tại hàng năm).
    /// Trả về `(messages_asc, has_older, has_newer)`.
    pub fn history_around(
        &self,
        thread_id: &str,
        target_ts: i64,
        before: usize,
        after: usize,
    ) -> Result<(Vec<Value>, bool, bool), String> {
        let before_n = before.clamp(1, 200);
        let after_n = after.clamp(0, 200);
        let mut older = self.history(
            thread_id,
            Some(target_ts.saturating_add(1)),
            None,
            (before_n + 1) as u32,
        )?;
        let has_older = older.len() > before_n;
        if has_older {
            let excess = older.len() - before_n;
            older.drain(..excess);
        }
        let mut newer = if after_n > 0 {
            self.history(thread_id, None, Some(target_ts), (after_n + 1) as u32)?
        } else {
            Vec::new()
        };
        let has_newer = newer.len() > after_n;
        if has_newer {
            newer.truncate(after_n);
        }
        older.extend(newer);
        Ok((older, has_older, has_newer))
    }

    /// Tìm kiếm tin nhắn cục bộ trong SQLite (trong 1 hội thoại hoặc trên
    /// toàn bộ DB): dùng **FTS5 v2** (`messages_fts(text, thread_id)`, `< 5ms` kể cả với
    /// từ khoá 1 ký tự trên 800K+ tin) với `WITH fts_ids AS MATERIALIZED (... ORDER BY rowid DESC LIMIT N)`
    /// trên kết nối `search_conn` tách biệt hoàn toàn khỏi `read_conn`.
    pub fn search_messages(
        &self,
        thread_id: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Value>, String> {
        let q_raw = query.trim();
        let q = q_raw.to_lowercase();
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let cap = limit.min(200);
        let tid = thread_id.map(str::trim).filter(|s| !s.is_empty());
        let my_gen = self
            .search_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            .wrapping_add(1);
        let use_fts = self.fts_ready.load(std::sync::atomic::Ordering::Relaxed);
        let fts_terms = if use_fts {
            build_fts5_query(q_raw)
        } else {
            None
        };
        let fts_expr = fts_terms.map(|terms| {
            if let Some(t) = tid {
                let esc = t.replace('"', "\"\"");
                format!("thread_id:\"{esc}\" AND text:({terms})")
            } else {
                format!("text:({terms})")
            }
        });

        self.with_search(|conn| -> Result<Vec<Value>, String> {
            // Nếu người dùng đã gõ ký tự mới hơn trong lúc chờ lock -> huỷ ngay truy vấn cũ!
            if self.search_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                return Ok(Vec::new());
            }
            let names = user_names_from_conn(conn);
            let mut deleted_cache: std::collections::HashMap<
                String,
                std::collections::HashSet<String>,
            > = std::collections::HashMap::new();
            let mut out = Vec::new();
            let mut seen_keys = std::collections::HashSet::<(String, i64, String)>::new();

            let mut push_row = |out: &mut Vec<Value>,
                                rtid: String,
                                direction: String,
                                sender: String,
                                text: String,
                                ts: i64,
                                msg_type: String,
                                msg_id: String,
                                cli_msg_id: String| {
                let key = (rtid.clone(), ts, msg_id.clone());
                if !seen_keys.insert(key) {
                    return;
                }
                let deleted = deleted_cache
                    .entry(rtid.clone())
                    .or_insert_with(|| deleted_msg_ids_from_conn(conn, &rtid));
                if is_deleted(deleted, &msg_id, &cli_msg_id) {
                    return;
                }
                let resolved_sender = if sender.is_empty() {
                    String::new()
                } else {
                    names.get(&sender).cloned().unwrap_or(sender)
                };
                out.push(serde_json::json!({
                    "thread_id": rtid,
                    "from": direction,
                    "sender": resolved_sender,
                    "text": text,
                    "ts": ts,
                    "msg_type": msg_type,
                    "msgId": msg_id,
                    "cliMsgId": cli_msg_id,
                }));
            };

            let read_tuple = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(
                String,
                String,
                String,
                String,
                i64,
                String,
                String,
                String,
            )> {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                    r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                ))
            };

            let has_punct = q
                .chars()
                .any(|c| !c.is_alphanumeric() && !c.is_whitespace() && !is_combining_diacritic(c));
            let q_folded = fold_vi_diacritics(&q);
            let query_has_diacritics = q
                .chars()
                .filter(|c| !is_combining_diacritic(*c))
                .collect::<String>()
                != q_folded
                || q.chars().any(is_combining_diacritic);
            let matches_query = |text: &str| -> bool {
                if query_has_diacritics {
                    text.to_lowercase().contains(&q)
                        || (q.chars().any(is_combining_diacritic)
                            && fold_vi_diacritics(text).contains(&q_folded))
                } else {
                    fold_vi_diacritics(text).contains(&q_folded)
                }
            };

            // 1) Đường nhanh FTS5 v2: `MATERIALIZED` chặn cứng FTS5 tối đa `fts_limit` rowid mới nhất
            //    (`ORDER BY rowid DESC LIMIT ?2`) -> luôn < 5ms kể cả với từ khoá 1 ký tự như "a".
            if let Some(ref expr) = fts_expr {
                let fts_limit = ((cap * 5).max(250)).min(500) as i64;
                let fts_sql = if tid.is_some() {
                    "WITH fts_ids AS MATERIALIZED (
                         SELECT rowid AS mid FROM messages_fts
                         WHERE messages_fts MATCH ?1
                         ORDER BY rowid DESC
                         LIMIT ?2
                     )
                     SELECT m.thread_id, m.direction, m.sender, m.text, m.ts, m.msg_type, m.msg_id, m.cli_msg_id
                     FROM fts_ids f
                     JOIN messages m ON m.id = f.mid
                     WHERE m.thread_id = ?3
                       AND COALESCE(m.msg_type, '') != 'chat.delete'
                       AND COALESCE(m.hidden, 0) = 0
                       AND COALESCE(m.trashed, 0) = 0"
                } else {
                    "WITH fts_ids AS MATERIALIZED (
                         SELECT rowid AS mid FROM messages_fts
                         WHERE messages_fts MATCH ?1
                         ORDER BY rowid DESC
                         LIMIT ?2
                     )
                     SELECT m.thread_id, m.direction, m.sender, m.text, m.ts, m.msg_type, m.msg_id, m.cli_msg_id
                     FROM fts_ids f
                     JOIN messages m ON m.id = f.mid
                     LEFT JOIN conversations c ON c.id = m.thread_id
                     WHERE COALESCE(m.msg_type, '') != 'chat.delete'
                       AND COALESCE(m.hidden, 0) = 0
                       AND COALESCE(m.trashed, 0) = 0
                       AND COALESCE(c.hidden, 0) = 0"
                };
                let mut fts_executed = false;
                if let Ok(mut stmt) = conn.prepare_cached(fts_sql) {
                    let rows_res = if let Some(t) = tid {
                        stmt.query_map(rusqlite::params![expr, fts_limit, t], read_tuple)
                    } else {
                        stmt.query_map(rusqlite::params![expr, fts_limit], read_tuple)
                    };
                    if let Ok(rows) = rows_res {
                        fts_executed = true;
                        for row in rows.flatten() {
                            if !matches_query(&row.3) {
                                continue;
                            }
                            push_row(&mut out, row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7);
                        }
                    }
                }
                if fts_executed {
                    out.sort_by(|a, b| {
                        let ta = a.get("ts").and_then(|v| v.as_i64()).unwrap_or(0);
                        let tb = b.get("ts").and_then(|v| v.as_i64()).unwrap_or(0);
                        tb.cmp(&ta)
                    });
                    out.truncate(cap);
                    // Khi FTS5 v2 đã thực thi thành công cho từ khoá chữ/số bình thường,
                    // trả kết quả ngay (< 5ms), tuyệt đối không rơi xuống quét bảng full scan.
                    if !out.is_empty() || !has_punct {
                        return Ok(out);
                    }
                }
            }

            // 2) Fallback có trần cứng (chỉ dùng trong vài giây đang backfill lần đầu, hoặc truy vấn ký tự đặc biệt):
            let (sql, scan_limit): (&str, i64) = if tid.is_some() {
                (
                    "SELECT thread_id, direction, sender, text, ts, msg_type, msg_id, cli_msg_id
                     FROM messages
                     WHERE thread_id = ?1
                       AND COALESCE(msg_type, '') != 'chat.delete'
                       AND COALESCE(hidden, 0) = 0
                       AND COALESCE(trashed, 0) = 0
                       AND length(COALESCE(text, '')) > 0
                     ORDER BY ts DESC LIMIT ?2",
                    3_000,
                )
            } else {
                (
                    "SELECT m.thread_id, m.direction, m.sender, m.text, m.ts, m.msg_type, m.msg_id, m.cli_msg_id
                     FROM messages m
                     LEFT JOIN conversations c ON c.id = m.thread_id
                     WHERE COALESCE(m.msg_type, '') != 'chat.delete'
                       AND COALESCE(m.hidden, 0) = 0
                       AND COALESCE(m.trashed, 0) = 0
                       AND COALESCE(c.hidden, 0) = 0
                       AND length(COALESCE(m.text, '')) > 0
                     ORDER BY m.ts DESC LIMIT ?1",
                    3_000,
                )
            };
            let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
            let mut rows = if let Some(t) = tid {
                stmt.query(rusqlite::params![t, scan_limit])
                    .map_err(|e| e.to_string())?
            } else {
                stmt.query(rusqlite::params![scan_limit])
                    .map_err(|e| e.to_string())?
            };
            while let Some(r) = rows.next().map_err(|e| e.to_string())? {
                if self.search_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                    return Ok(Vec::new());
                }
                let text = r.get::<_, Option<String>>(3).unwrap_or(None).unwrap_or_default();
                if !matches_query(&text) {
                    continue;
                }
                if let Ok(tup) = read_tuple(r) {
                    push_row(&mut out, tup.0, tup.1, tup.2, tup.3, tup.4, tup.5, tup.6, tup.7);
                    if out.len() >= cap {
                        break;
                    }
                }
            }
            Ok(out)
        })?
    }

    /// Lọc nhanh tin nhắn trên toàn bộ hội thoại theo tiêu chí:
    /// - `"mentions"`: dùng partial index `idx_messages_at_mention_ts` (`instr(text, '@') > 0`).
    /// - `"reactions"`: dùng partial index `idx_messages_reactions_ts` (`reactions IS NOT NULL AND length(reactions) > 2`).
    pub fn filter_messages_global(
        &self,
        mode: &str,
        own_uid: &str,
        own_name: &str,
        limit: usize,
    ) -> Result<Vec<Value>, String> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_read(|conn| -> Result<Vec<Value>, String> {
        let names = user_names_from_conn(conn);
        let mut deleted_cache: std::collections::HashMap<String, std::collections::HashSet<String>> =
            std::collections::HashMap::new();
        let cap = limit.min(120);
        let mut out = Vec::new();
        let uid = own_uid.trim();
        let uname_low = own_name.trim().to_lowercase();

        let sql = match mode {
            "reactions" => {
                "SELECT m.thread_id, m.direction, m.sender, m.text, m.ts, m.msg_type, m.msg_id, m.cli_msg_id, COALESCE(m.content, ''), COALESCE(m.reactions, '')
                 FROM messages m
                 LEFT JOIN conversations c ON c.id = m.thread_id
                 WHERE m.reactions IS NOT NULL
                   AND length(m.reactions) > 2
                   AND COALESCE(m.msg_type, '') != 'chat.delete'
                   AND COALESCE(m.trashed, 0) = 0
                   AND COALESCE(m.hidden, 0) = 0
                   AND COALESCE(c.hidden, 0) = 0
                 ORDER BY m.ts DESC LIMIT 500"
            }
            "mentions" => {
                "SELECT m.thread_id, m.direction, m.sender, m.text, m.ts, m.msg_type, m.msg_id, m.cli_msg_id, COALESCE(m.content, ''), COALESCE(m.reactions, '')
                 FROM messages m
                 LEFT JOIN conversations c ON c.id = m.thread_id
                 WHERE instr(m.text, '@') > 0
                   AND COALESCE(m.msg_type, '') != 'chat.delete'
                   AND COALESCE(m.trashed, 0) = 0
                   AND COALESCE(m.hidden, 0) = 0
                   AND COALESCE(c.hidden, 0) = 0
                 ORDER BY m.ts DESC LIMIT 800"
            }
            _ => return Ok(Vec::new()),
        };

        let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
        let mut rows = stmt.query([]).map_err(|e| e.to_string())?;

        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            let rtid = r.get::<_, String>(0).unwrap_or_default();
            let direction = r.get::<_, Option<String>>(1).unwrap_or(None).unwrap_or_default();
            let sender = r.get::<_, Option<String>>(2).unwrap_or(None).unwrap_or_default();
            let text = r.get::<_, Option<String>>(3).unwrap_or(None).unwrap_or_default();
            let ts = r.get::<_, Option<i64>>(4).unwrap_or(None).unwrap_or(0);
            let msg_type = r.get::<_, Option<String>>(5).unwrap_or(None).unwrap_or_default();
            let msg_id = r.get::<_, Option<String>>(6).unwrap_or(None).unwrap_or_default();
            let cli_msg_id = r.get::<_, Option<String>>(7).unwrap_or(None).unwrap_or_default();
            let content = r.get::<_, Option<String>>(8).unwrap_or(None).unwrap_or_default();
            let reactions = r.get::<_, Option<String>>(9).unwrap_or(None).unwrap_or_default();
            let matched = match mode {
                "reactions" => serde_json::from_str::<Value>(&reactions)
                    .ok()
                    .and_then(|v| v.as_object().cloned())
                    .is_some_and(|m| m.values().any(|arr| arr.as_array().is_some_and(|a| !a.is_empty()))),
                "mentions" => {
                    let tl = text.to_lowercase();
                    let tf = fold_vi_diacritics(&tl);
                    let by_text = tl.contains("@all")
                        || tf.contains("@tat ca")
                        || (!uname_low.is_empty() && tl.contains(&format!("@{uname_low}")));
                    let by_content = content_mentions_uid(&content, uid);
                    by_text || by_content
                }
                _ => false,
            };
            if !matched {
                continue;
            }
            let deleted = deleted_cache
                .entry(rtid.clone())
                .or_insert_with(|| deleted_msg_ids_from_conn(conn, &rtid));
            if is_deleted(deleted, &msg_id, &cli_msg_id) {
                continue;
            }
            let resolved_sender = if sender.is_empty() {
                String::new()
            } else {
                names.get(&sender).cloned().unwrap_or(sender)
            };
            let react_val = serde_json::from_str::<Value>(&reactions).unwrap_or_else(|_| Value::Null);
            out.push(serde_json::json!({
                "thread_id": rtid,
                "from": direction,
                "sender": resolved_sender,
                "text": text,
                "ts": ts,
                "msg_type": msg_type,
                "msgId": msg_id,
                "cliMsgId": cli_msg_id,
                "reactions": react_val,
            }));
            if out.len() >= cap {
                break;
            }
        }
        Ok(out)
        })?
    }

    /// Kiểm tra tin nhắn mục tiêu (`msg_id`/`cli_msg_id`) có phải do chính mình gửi (`direction = 'me'`) không.
    /// Tách riêng truy vấn đơn cột `msg_id = ?1` và `cli_msg_id = ?1` trên `read_conn` (`O(log N)`, 0% `SCAN messages`).
    pub fn is_self_message(&self, msg_id: &str, cli_msg_id: &str) -> bool {
        let mid = msg_id.trim();
        let cid = cli_msg_id.trim();
        if (mid.is_empty() || mid == "0") && (cid.is_empty() || cid == "0") {
            return false;
        }
        self.with_read(|conn| {
            let mut keys: Vec<&str> = Vec::with_capacity(2);
            if !mid.is_empty() && mid != "0" {
                keys.push(mid);
            }
            if !cid.is_empty() && cid != "0" && !keys.contains(&cid) {
                keys.push(cid);
            }
            for sql in [
                "SELECT direction FROM messages WHERE msg_id = ?1 LIMIT 1",
                "SELECT direction FROM messages WHERE cli_msg_id = ?1 LIMIT 1",
            ] {
                if let Ok(mut st) = conn.prepare_cached(sql) {
                    for &k in &keys {
                        if let Ok(dir) = st.query_row(rusqlite::params![k], |r| r.get::<_, String>(0))
                        {
                            return dir == "me";
                        }
                    }
                }
            }
            false
        })
        .unwrap_or(false)
    }

    pub fn apply_reaction(&self, msg_id: &str, icon: &str, uid: &str, remove: bool) -> bool {
        self.apply_reaction_ids(msg_id, msg_id, icon, uid, remove)
    }

    /// Cập nhật reaction theo cặp `(msg_id, cli_msg_id)` không đếm kép khi 1 tin khớp cả 2 ID.
    pub fn apply_reaction_ids(
        &self,
        msg_id: &str,
        cli_msg_id: &str,
        icon: &str,
        uid: &str,
        remove: bool,
    ) -> bool {
        self.apply_reaction_ids_action(msg_id, cli_msg_id, "", icon, uid, remove)
    }

    /// Đọc toàn bộ sự kiện `reaction_actions` khớp `mid` hoặc `cid` bằng 2 truy vấn chỉ mục đơn cột
    /// (`idx_ra_msg` & `idx_ra_cli` — `O(log N)`, 0% `SCAN reaction_actions`).
    fn fetch_reaction_actions_for_ids(
        conn: &rusqlite::Connection,
        mid: &str,
        cid: &str,
    ) -> Vec<(i64, String, String, String, i64, i64)> {
        let mut keys: Vec<&str> = Vec::with_capacity(2);
        let m = mid.trim();
        if !m.is_empty() && m != "0" {
            keys.push(m);
        }
        let c = cid.trim();
        if !c.is_empty() && c != "0" && !keys.contains(&c) {
            keys.push(c);
        }
        if keys.is_empty() {
            return Vec::new();
        }
        let mut seen_rowids = std::collections::HashSet::new();
        let mut out = Vec::new();
        for sql in [
            "SELECT rowid, action_id, icon, uid, removed, ts FROM reaction_actions WHERE msg_id = ?1",
            "SELECT rowid, action_id, icon, uid, removed, ts FROM reaction_actions WHERE cli_msg_id = ?1",
        ] {
            if let Ok(mut st) = conn.prepare_cached(sql) {
                for &k in &keys {
                    if let Ok(rows) = st.query_map(rusqlite::params![k], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, i64>(4)?,
                            r.get::<_, i64>(5)?,
                        ))
                    }) {
                        for item in rows.flatten() {
                            if seen_rowids.insert(item.0) {
                                out.push(item);
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Dựng lại map `{icon: [uid, ...]}` chuẩn xác từ sổ cái `reaction_actions` theo thứ tự
    /// `action_id` tăng dần — loại bỏ hoàn toàn đếm kép & giữ được reaction đến trước tin nhắn.
    fn recompute_reactions_from_ledger(
        conn: &rusqlite::Connection,
        mid: &str,
        cid: &str,
    ) -> Option<std::collections::BTreeMap<String, Vec<String>>> {
        let mut entries = Self::fetch_reaction_actions_for_ids(conn, mid, cid);
        if entries.is_empty() {
            return None;
        }
        let cast_sqlite_int = |s: &str| -> i64 {
            let t = s.trim_start();
            let end = t
                .char_indices()
                .take_while(|&(i, ch)| {
                    ch.is_ascii_digit() || (i == 0 && (ch == '-' || ch == '+'))
                })
                .map(|(i, ch)| i + ch.len_utf8())
                .last()
                .unwrap_or(0);
            t[..end].parse::<i64>().unwrap_or(0)
        };
        entries.sort_by(|a, b| {
            cast_sqlite_int(&a.1)
                .cmp(&cast_sqlite_int(&b.1))
                .then_with(|| a.1.cmp(&b.1))
        });
        let mut map: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        for (_, _, ricon, ruid, rrem, _) in entries {
            let norm = ricon.trim();
            if rrem != 0 || norm.is_empty() {
                for uids in map.values_mut() {
                    uids.retain(|u| u != &ruid);
                }
                map.retain(|_, uids| !uids.is_empty());
            } else {
                map.entry(norm.to_string()).or_default().push(ruid);
            }
        }
        Some(map)
    }

    /// Ghép lại toàn bộ cảm xúc từ sổ cái `reaction_actions` sang bảng `messages` sau khi đồng bộ
    /// lịch sử hoàn tất (xử lý trường hợp queue `610/611` về trước khi `transfer-sync-v2` ghi xong
    /// tin nhắn, nên `messages.reactions` đang trống hoặc thiếu lượt đếm).
    pub fn backfill_reactions_from_ledger(&self) -> usize {
        let targets: Vec<(String, String)> = self
            .with_read(|conn| {
                let mut out = Vec::new();
                if let Ok(mut st) = conn.prepare_cached(
                    "SELECT DISTINCT COALESCE(msg_id,''), COALESCE(cli_msg_id,'')
                     FROM reaction_actions",
                ) {
                    if let Ok(rows) = st.query_map([], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    }) {
                        for pair in rows.flatten() {
                            if !pair.0.is_empty() || !pair.1.is_empty() {
                                out.push(pair);
                            }
                        }
                    }
                }
                out
            })
            .unwrap_or_default();
        if targets.is_empty() {
            return 0;
        }
        let mut updated: usize = 0;
        for chunk in targets.chunks(250) {
            let Ok(mut conn) = self.lock() else {
                break;
            };
            let Ok(tx) =
                conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            else {
                break;
            };
            for (mid, cid) in chunk {
                let Some(map) = Self::recompute_reactions_from_ledger(&tx, mid, cid) else {
                    continue;
                };
                if map.is_empty() {
                    continue;
                }
                let row_ids = find_message_rowids_by_ids(&tx, mid, cid);
                if row_ids.is_empty() {
                    continue;
                }
                let ledger_total: usize = map.values().map(|v| v.len()).sum();
                let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
                for row_id in row_ids {
                    let existing: Option<(String, Option<String>)> = tx
                        .prepare_cached(
                            "SELECT COALESCE(msg_type,''), reactions FROM messages WHERE id = ?1",
                        )
                        .ok()
                        .and_then(|mut s| {
                            s.query_row(rusqlite::params![row_id], |r| {
                                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                            })
                            .ok()
                        });
                    let Some((mtype, cur_raw)) = existing else {
                        continue;
                    };
                    if mtype == "chat.undo" || mtype == "recall" {
                        continue;
                    }
                    let cur_total: usize = cur_raw
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .and_then(|v| v.as_object().cloned())
                        .map(|m| {
                            m.values()
                                .filter_map(|v| v.as_array())
                                .map(|a| a.len())
                                .sum()
                        })
                        .unwrap_or(0);
                    if cur_total == 0 || ledger_total > cur_total {
                        if let Ok(mut upd) =
                            tx.prepare_cached("UPDATE messages SET reactions = ?1 WHERE id = ?2")
                        {
                            if upd.execute(rusqlite::params![json, row_id]).is_ok() {
                                updated += 1;
                            }
                        }
                    }
                }
            }
            let _ = tx.commit();
        }
        updated
    }

    /// Cập nhật reaction có chống trùng `action_id` bền vững trên SQLite:
    /// - Khi có `action_id`: ghi vào sổ cái `reaction_actions` (kể cả khi tin nhắn chưa sync về DB)
    ///   và dựng lại `messages.reactions` trực tiếp từ sổ cái → không bao giờ đếm kép hay mất cảm xúc.
    /// - Khi không có `action_id` (lạc quan cục bộ / test): cộng dồn hoặc gỡ trực tiếp trên `messages`.
    pub fn apply_reaction_ids_action(
        &self,
        msg_id: &str,
        cli_msg_id: &str,
        action_id: &str,
        icon: &str,
        uid: &str,
        remove: bool,
    ) -> bool {
        let mid = msg_id.trim();
        let cid = cli_msg_id.trim();
        let aid = action_id.trim();
        if ((mid.is_empty() || mid == "0") && (cid.is_empty() || cid == "0")) || uid.is_empty() {
            return false;
        }
        let Ok(conn) = self.lock() else { return false };
        let norm_icon = icon.trim();
        let is_rem = remove || norm_icon.is_empty();
        if !aid.is_empty() {
            let norm_store_icon = if is_rem { "" } else { norm_icon };
            let rem_flag = if is_rem { 1i64 } else { 0i64 };
            let now_sec = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let exists: bool = conn
                .prepare_cached("SELECT 1 FROM reaction_actions WHERE action_id = ?1 LIMIT 1")
                .and_then(|mut st| st.query_row(rusqlite::params![aid], |_| Ok(true)))
                .unwrap_or(false);
            if exists {
                return false;
            }

            let existing_entries = Self::fetch_reaction_actions_for_ids(&conn, mid, cid);
            let is_provisional_action_id = aid.starts_with("18");
            if is_provisional_action_id {
                let recently_canonical = existing_entries.iter().any(
                    |(_, act_id, ricon, ruid, rrem, rts)| {
                        ruid == uid
                            && ricon == norm_store_icon
                            && *rrem == rem_flag
                            && !act_id.starts_with("18")
                            && (*rts - now_sec).abs() <= 120
                    },
                );
                if recently_canonical {
                    return false;
                }
            } else {
                let provisional_rowid = existing_entries
                    .iter()
                    .filter(|(_, act_id, ricon, ruid, rrem, _)| {
                        ruid == uid
                            && ricon == norm_store_icon
                            && *rrem == rem_flag
                            && act_id.starts_with("18")
                    })
                    .min_by_key(|(rowid, _, _, _, _, rts)| (*rts, *rowid))
                    .map(|(rowid, ..)| *rowid);
                let replaced = if let Some(prow) = provisional_rowid {
                    conn.prepare_cached("DELETE FROM reaction_actions WHERE rowid = ?1")
                        .and_then(|mut st| st.execute(rusqlite::params![prow]))
                        .unwrap_or(0)
                } else {
                    0
                };
                if let Ok(mut st) = conn.prepare_cached(
                    "INSERT OR IGNORE INTO reaction_actions
                     (action_id, msg_id, cli_msg_id, icon, uid, removed, ts)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                ) {
                    let _ = st.execute(rusqlite::params![
                        aid,
                        mid,
                        cid,
                        norm_store_icon,
                        uid,
                        rem_flag,
                        now_sec,
                    ]);
                }
                if let Some(map) = Self::recompute_reactions_from_ledger(&conn, mid, cid) {
                    let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
                    let _ = update_message_reactions_by_ids(&conn, mid, cid, &json);
                }
                return replaced == 0;
            }

            let inserted = conn
                .prepare_cached(
                    "INSERT OR IGNORE INTO reaction_actions
                     (action_id, msg_id, cli_msg_id, icon, uid, removed, ts)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )
                .and_then(|mut st| {
                    st.execute(rusqlite::params![
                        aid,
                        mid,
                        cid,
                        norm_store_icon,
                        uid,
                        rem_flag,
                        now_sec,
                    ])
                })
                .unwrap_or(0);
            if inserted == 0 {
                return false;
            }
            if let Some(map) = Self::recompute_reactions_from_ledger(&conn, mid, cid) {
                let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
                let _ = update_message_reactions_by_ids(&conn, mid, cid, &json);
            }
            return true;
        }

        let target_ids = find_message_rowids_by_ids(&conn, mid, cid);
        let current: Option<String> = target_ids.first().and_then(|&row_id| {
            conn.prepare_cached("SELECT reactions FROM messages WHERE id = ?1")
                .and_then(|mut st| st.query_row(rusqlite::params![row_id], |r| r.get(0)))
                .ok()
                .flatten()
        });
        let mut map: std::collections::BTreeMap<String, Vec<String>> = current
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if is_rem {
            for uids in map.values_mut() {
                uids.retain(|u| u != uid);
            }
            map.retain(|_, uids| !uids.is_empty());
        } else {
            map.entry(norm_icon.to_string())
                .or_default()
                .push(uid.to_string());
        }
        let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
        update_message_reactions_by_ids(&conn, mid, cid, &json)
    }

    /// Ghi nhanh bản ghi tin nhắn vừa gửi vào cơ sở dữ liệu cục bộ.
    pub fn insert_sent(&self, thread_id: &str, text: &str, ts: i64) -> bool {
        let Ok(conn) = self.lock() else {
            return false;
        };
        conn.execute(
            "INSERT INTO messages (thread_id, direction, sender, text, ts)
             VALUES (?1,'me',NULL,?2,?3)",
            rusqlite::params![thread_id, text, ts],
        )
        .is_ok()
    }

    /// Điền msgId (server) + cliMsgId (clientId lúc gửi) cho tin vừa gửi —
    /// reaction/undo/delete dùng đúng cặp id này.
    pub fn update_sent_ids(
        &self,
        thread_id: &str,
        text: &str,
        ts: i64,
        msg_id: Option<&str>,
        cli_msg_id: Option<&str>,
    ) -> bool {
        let Ok(conn) = self.lock() else {
            return false;
        };
        conn.execute(
            "UPDATE messages SET msg_id = COALESCE(msg_id, ?1), cli_msg_id = COALESCE(cli_msg_id, ?2)
             WHERE thread_id = ?3 AND direction = 'me' AND text = ?4 AND ABS(ts - ?5) < 15000
             AND (msg_id IS NULL OR cli_msg_id IS NULL)",
            rusqlite::params![msg_id, cli_msg_id, thread_id, text, ts],
        )
        .is_ok()
    }

    /// Đánh dấu / bỏ đánh dấu tin (star) — LOCAL-ONLY, không chạm mạng.
    /// Trạng thái đánh dấu sao được lưu thuần cục bộ trong SQLite (`starred = 1`),
    /// không phát sinh truy vấn mạng và không đồng bộ sang thiết bị khác.
    /// Hoạt động tức thì cả khi ngoại tuyến.
    /// Trả `Some(true/false)` = trạng thái mới, `None` = không tìm thấy tin.
    pub fn toggle_starred(&self, thread_id: &str, ts: i64, text: &str) -> Option<bool> {
        let Ok(conn) = self.lock() else {
            return None;
        };
        // Khớp bản ghi gần nhất theo (thread, text, ts): ts insert local có thể
        // lệch vài ms so với ts server/clientId, nên chọn dòng gần nhất.
        let row: Option<(i64, i64)> = conn
            .query_row(
                "SELECT id, starred FROM messages WHERE thread_id = ?1 AND text = ?2
                 ORDER BY ABS(ts - ?3), id DESC LIMIT 1",
                rusqlite::params![thread_id, text, ts],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let (id, cur) = row?;
        let next = if cur == 1 { 0 } else { 1 };
        conn.execute("UPDATE messages SET starred = ?1 WHERE id = ?2", rusqlite::params![next, id])
            .ok()?;
        Some(next == 1)
    }

    /// Đọc/ghi key-value vào bảng `settings` (dùng cho registry nhóm, ...).
    pub fn setting(&self, key: &str) -> Option<String> {
        self.with_read(|conn| {
            conn.prepare_cached("SELECT value FROM settings WHERE key = ?1")
                .and_then(|mut st| st.query_row(rusqlite::params![key], |r| r.get(0)))
                .ok()
        })
        .ok()
        .flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        if let Ok(conn) = self.lock() {
            let _ = conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![key, value],
            );
        }
    }

    /// Đọc danh sách UID bạn bè đang bị chặn xem Nhật ký (lưu bền trong bảng `settings`).
    pub fn blocked_feed_uids(&self) -> std::collections::HashSet<String> {
        self.setting("blocked_feed_uids")
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|u| !u.trim().is_empty())
            .collect()
    }

    /// Cập nhật trạng thái chặn / bỏ chặn xem Nhật ký của 1 UID vào bảng `settings`.
    pub fn set_feed_blocked(&self, uid: &str, blocked: bool) {
        let uid = uid.trim();
        if uid.is_empty() {
            return;
        }
        let mut set = self.blocked_feed_uids();
        let changed = if blocked {
            set.insert(uid.to_string())
        } else {
            set.remove(uid)
        };
        if changed {
            let mut list: Vec<String> = set.into_iter().collect();
            list.sort();
            if let Ok(raw) = serde_json::to_string(&list) {
                self.set_setting("blocked_feed_uids", &raw);
            }
        }
    }

    /// Danh sách id nhóm đã biết — id nhóm Zalo cũng có thể toàn chữ số nên
    /// không thể đoán bằng hình dạng id (xem `AppCore::is_group`).
    pub fn group_ids(&self) -> std::collections::HashSet<String> {
        self.setting("group_ids")
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .collect()
    }

    pub fn save_group_ids(&self, ids: &[String]) {
        if let Ok(s) = serde_json::to_string(ids) {
            self.set_setting("group_ids", &s);
        }
    }

    /// Gộp thêm id nhóm (additive, không mất registry cũ): `getlg/v3` là
    /// phản hồi incremental nên mỗi lượt chỉ trả một phần; id nhóm còn từ
    /// `isGroup` của preload, `conv_type=2` của sync-v2 và msgKey `group/`
    /// của WS. Id rỗng/"0" bỏ qua; trùng tự khử.
    pub fn merge_group_ids(&self, ids: &[String]) {
        let mut merged: Vec<String> = self
            .group_ids()
            .into_iter()
            .collect::<Vec<_>>();
        let mut changed = false;
        for id in ids {
            let id = id.trim();
            if id.is_empty() || id == "0" || merged.iter().any(|x| x == id) {
                continue;
            }
            merged.push(id.to_string());
            changed = true;
        }
        if changed {
            merged.sort();
            self.save_group_ids(&merged);
        }
    }

    /// Dọn các `globalId` 32 ký tự chữ HOA+số từng lỡ lọt vào `group_ids` hoặc
    /// `conversations` ở bản sync cũ:
    /// - gỡ khỏi `settings['group_ids']`;
    /// - xoá dòng `conversations` rỗng (0 tin nhắn trong bảng `messages`) mang globalId;
    /// - hạ `conv_type='group'` về `'unknown'` cho dòng globalId không có `member_count`.
    pub fn prune_stale_global_id_groups(&self) {
        let is_gid = |s: &str| {
            s.len() == 32
                && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                && s.chars().any(|c| c.is_ascii_uppercase())
        };
        let cur = self.group_ids();
        let cleaned: Vec<String> = cur.iter().filter(|id| !is_gid(id)).cloned().collect();
        if cleaned.len() != cur.len() {
            let mut sorted = cleaned;
            sorted.sort();
            self.save_group_ids(&sorted);
        }
        let Ok(mut conn) = self.lock() else { return };
        let convs: Vec<(String, String, i64)> = conn
            .prepare("SELECT id, conv_type, member_count FROM conversations")
            .ok()
            .and_then(|mut st| {
                st.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    ))
                })
                .ok()
                .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return;
        };
        for (id, ctype, mcount) in convs {
            if !is_gid(&id) {
                continue;
            }
            let msg_cnt: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM messages WHERE thread_id = ?1",
                    rusqlite::params![&id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if msg_cnt == 0 {
                let _ = tx.execute(
                    "DELETE FROM conversations WHERE id = ?1",
                    rusqlite::params![&id],
                );
            } else if ctype == "group" && mcount <= 0 {
                let _ = tx.execute(
                    "UPDATE conversations SET conv_type = 'unknown' WHERE id = ?1",
                    rusqlite::params![&id],
                );
            }
        }
        let _ = tx.commit();
    }

    /// Tìm tên người gửi (`sender` không phải uid/globalId thô) gần nhất trong
    /// lịch sử tin nhắn của một thread — dùng cứu tên cho người lạ / OA chưa có
    /// trong danh bạ.
    pub fn latest_sender_name(&self, thread_id: &str) -> Option<String> {
        self.with_read(|conn| {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT sender FROM messages
                     WHERE thread_id = ?1 AND direction = 'them'
                       AND length(trim(COALESCE(sender, ''))) > 0
                     ORDER BY ts DESC LIMIT 20",
                )
                .ok()?;
            let rows = stmt
                .query_map(rusqlite::params![thread_id], |r| r.get::<_, String>(0))
                .ok()?;
            for s in rows.flatten() {
                let t = s.trim();
                if t.is_empty() || t == thread_id || t.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                if t.len() == 32 && t.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                {
                    continue;
                }
                return Some(t.to_string());
            }
            None
        })
        .ok()
        .flatten()
    }
}
