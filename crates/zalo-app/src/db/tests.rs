    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn remember_user_and_history_reaction_users() {
        let dir = TempDir::new("reaction-user-names");
        let db = Db::open(&dir.0).expect("open db");
        db.remember_user("u1", "An");
        db.remember_user("u2", "  ");
        db.remember_user("", "Nobody");
        db.remember_user("u1", "An Mới");
        let names = db.user_names();
        assert_eq!(names.get("u1").map(String::as_str), Some("An Mới"));
        assert!(!names.contains_key("u2"));

        db.cache_message("t1", "them", "An", "hi", 1_000, Some("m1"), Some("c1"), "chat.text", "");
        db.cache_message("t1", "them", "Bình", "hello", 1_100, Some("m2"), Some("c2"), "chat.text", "");
        db.apply_reaction("m1", "❤", "u1", false);
        db.apply_reaction("m1", "❤", "u2", false);

        let rows = db.history("t1", None, None, 10).expect("history");
        assert_eq!(rows.len(), 2);
        let row = rows.iter().find(|r| r["msgId"] == "m1").expect("m1");
        assert_eq!(row["reaction_users"]["u1"], "An Mới");
        assert_eq!(row["reaction_users"]["u2"], "");
        let row2 = rows.iter().find(|r| r["msgId"] == "m2").expect("m2");
        assert_eq!(row2["reaction_users"], serde_json::json!({}));
    }

    #[test]
    fn toggle_starred_roundtrip() {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("zalo-star-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        let db = Db::open(&dir).expect("open db");
        // Chưa có tin → None.
        assert_eq!(db.toggle_starred("u1", 1, "x"), None);
        db.cache_message("u1", "them", "An", "hay", 1_000, Some("m1"), Some("c1"), "chat.text", "");
        // Bật → true, tắt → false.
        assert_eq!(db.toggle_starred("u1", 1_000, "hay"), Some(true));
        assert_eq!(db.toggle_starred("u1", 1_000, "hay"), Some(false));
        let hist = db.history("u1", Some(1_000_000), None, 10).expect("history");
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0]["starred"], serde_json::json!(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = SEQ.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "zalo-app-test-{tag}-{}-{seq}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn schema_is_created_and_columns_exist() {
        let dir = TempDir::new("schema");
        let db = Db::open(&dir.0).expect("open db");
        let conn = db.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
            .unwrap();
        let tables: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .flatten()
            .collect();
        assert!(tables.iter().any(|t| t == "messages"));
        assert!(tables.iter().any(|t| t == "settings"));
        assert!(tables.iter().any(|t| t == "user_names"));
        assert!(
            tables.iter().any(|t| t == "conversations"),
            "registry hội thoại phải có ngay khi mở db"
        );
        let cols: Vec<String> = conn
            .prepare("PRAGMA table_info(conversations)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .flatten()
            .collect();
        for col in [
            "id",
            "name",
            "avatar",
            "conv_type",
            "hidden",
            "muted",
            "pinned",
            "unread",
            "last_ts",
            "last_msg_id",
            "last_cli_msg_id",
            "last_text",
            "last_msg_type",
            "updated_at",
            "last_seen_ts",
            "last_seen_msg_id",
        ] {
            assert!(cols.iter().any(|c| c == col), "thiếu cột {col}");
        }
        let cols: Vec<String> = conn
            .prepare("PRAGMA table_info(messages)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .flatten()
            .collect();
        for col in ["msg_id", "msg_type", "content"] {
            assert!(cols.iter().any(|c| c == col), "thiếu cột {col}");
        }
    }

    #[test]
    fn conversation_registry_roundtrip_and_upgrade_rules() {
        let dir = TempDir::new("registry");
        let db = Db::open(&dir.0).expect("open db");
        assert!(db.conversations().is_empty());

        // Dòng rỗng id / id "0" bị bỏ.
        db.remember_conversation("", "X", "", "user");
        db.remember_conversation("0", "X", "", "user");
        assert!(db.conversations().is_empty());

        db.remember_conversation("u1", "An", "av.png", "user");
        // Tên/avatar rỗng không xoá dữ liệu cũ.
        db.remember_conversation("u1", "", "", "");
        // user → oa được nâng cấp; oa → user KHÔNG được hạ cấp.
        db.remember_conversation("u1", "", "", "oa");
        db.remember_conversation("u1", "", "", "user");
        let rows = db.conversations();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "An");
        assert_eq!(rows[0].avatar, "av.png");
        assert_eq!(rows[0].conv_type, "oa");
        assert!(!rows[0].hidden);

        // Cờ trạng thái: None giữ nguyên, Some ghi đè.
        db.set_conversation_flags("u1", Some(true), None, None, Some(4));
        db.set_conversation_flags("u1", None, Some(true), None, None);
        let rows = db.conversations();
        assert!(rows[0].hidden);
        assert!(rows[0].muted);
        assert!(!rows[0].pinned);
        assert_eq!(rows[0].unread, 4);
        // Flags cho id lạ tạo dòng mới (thread ẩn chưa từng sync).
        db.set_conversation_flags("hidden9", Some(true), None, None, None);
        assert_eq!(db.conversations().len(), 2);
    }

    #[test]
    fn open_thread_clears_unread_and_advances_watermark() {
        let dir = TempDir::new("read-watermark");
        let db = Db::open(&dir.0).expect("open db");
        // 3 tin của người khác sau khi thread chưa từng đọc (last_seen_ts=0).
        db.cache_message("t1", "them", "An", "một", 1_000, Some("m1"), Some("c1"), "webchat", "");
        db.cache_message("t1", "them", "An", "hai", 2_000, Some("m2"), Some("c2"), "webchat", "");
        db.cache_message("t1", "them", "An", "ba", 3_000, Some("m3"), Some("c3"), "webchat", "");
        db.update_conversation_last("t1", "user", "ba", "webchat", 3_000, "m3", "c3");
        // Tin realtime khi thread không mở: bump từng tin.
        assert!(db.bump_unread("t1", 1_000));
        assert!(db.bump_unread("t1", 2_000));
        assert!(db.bump_unread("t1", 3_000));
        let row = &db.conversations()[0];
        assert_eq!(row.unread, 3);

        // Mở thread: reset đếm + đẩy mốc đọc tới tin cuối.
        db.mark_thread_read("t1");
        let row = &db.conversations()[0];
        assert_eq!(row.unread, 0, "mở thread phải xoá unread");
        assert_eq!(row.last_seen_ts, 3_000, "mốc đọc = tin cuối đã xem");
        assert_eq!(row.last_seen_msg_id, "m3");
        // Tin cũ hơn mốc đọc (sync lịch sử arrives muộn) không được tăng đếm.
        assert!(!db.bump_unread("t1", 500), "tin trước mốc đọc không tính");
        // Tin mới đến sau khi mở → cache + bump → tính lại là 1.
        assert!(db.cache_message("t1", "them", "An", "bốn", 4_000, Some("m4"), Some("c4"), "webchat", ""));
        assert!(db.bump_unread("t1", 4_000));
        let row = &db.conversations()[0];
        assert_eq!(row.unread, 1);
        // Đếm từ cache sau mốc đọc: chỉ tin ts=4000.
        assert_eq!(db.count_unread_after("t1", 3_000), 1);
        assert_eq!(db.msg_ts_by_id("t1", "m2"), Some(2_000));
        // id lạ/rỗng không crash, không đếm.
        assert_eq!(db.count_unread_after("", 0), 0);
        assert_eq!(db.msg_ts_by_id("t1", ""), None);
    }

    #[test]
    fn unread_persists_across_app_restart() {
        let dir = TempDir::new("unread-restart");
        {
            let db = Db::open(&dir.0).expect("open db lần 1");
            for (ts, mid) in [(1_000i64, "m1"), (2_000, "m2"), (3_000, "m3")] {
                db.cache_message("t9", "them", "An", "tin", ts, Some(mid), None, "webchat", "");
                db.update_conversation_last("t9", "user", "tin", "webchat", ts, mid, "");
                db.bump_unread("t9", ts);
            }
        }
        // "Restart app": mở lại Db từ cùng thư mục dữ liệu.
        let db = Db::open(&dir.0).expect("open db lần 2");
        let row = db
            .conversations()
            .into_iter()
            .find(|r| r.id == "t9")
            .expect("registry giữ dòng");
        assert_eq!(row.unread, 3, "số chưa đọc phải sống qua restart");
        // mark_thread_read trước khi tắt → sau restart vẫn 0.
        db.mark_thread_read("t9");
        drop(db);
        let db = Db::open(&dir.0).expect("open db lần 3");
        let row = db
            .conversations()
            .into_iter()
            .find(|r| r.id == "t9")
            .expect("registry giữ dòng");
        assert_eq!(row.unread, 0, "trạng thái đã đọc cũng phải sống qua restart");
        assert_eq!(row.last_seen_ts, 3_000);
        assert_eq!(row.last_seen_msg_id, "m3");
    }

    #[test]
    fn conversation_last_message_does_not_regress() {
        let dir = TempDir::new("registry-last");
        let db = Db::open(&dir.0).expect("open db");
        db.update_conversation_last("u1", "user", "tin mới", "webchat", 5_000, "m9", "c9");
        // Batch cũ hơn (sync lệch thứ tự) không được ghi đè preview.
        db.update_conversation_last("u1", "user", "tin cũ", "webchat", 4_000, "m1", "c1");
        let rows = db.conversations();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].last_text, "tin mới");
        assert_eq!(rows[0].last_ts, 5_000);
        assert_eq!(rows[0].last_msg_id, "m9");
        // Preview rỗng không xoá text; ts mới hơn vẫn cập nhật mốc.
        db.update_conversation_last("u1", "", "", "", 6_000, "", "");
        let rows = db.conversations();
        assert_eq!(rows[0].last_text, "tin mới");
        assert_eq!(rows[0].last_ts, 6_000);
        // Cùng ts + text mới → ghi đè (bản đầy đủ hơn đến sau).
        db.update_conversation_last("u1", "user", "bản rõ hơn", "webchat", 6_000, "m10", "");
        let rows = db.conversations();
        assert_eq!(rows[0].last_text, "bản rõ hơn");
        assert_eq!(rows[0].last_msg_id, "m10");
    }

    #[test]
    fn migrate_global_ids_moves_and_merges_registry_rows() {
        let dir = TempDir::new("registry-migrate");
        let db = Db::open(&dir.0).expect("open db");
        db.remember_conversation("GID1", "Bạn cũ", "", "unknown");
        db.update_conversation_last("GID1", "user", "hello", "webchat", 7_000, "m1", "");
        // uid chưa có dòng → dời cả id lẫn dữ liệu.
        db.migrate_global_ids(&[("GID1".into(), "u1".into(), "An".into())], "MG");
        let rows = db.conversations();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "u1");
        assert_eq!(rows[0].last_text, "hello");
        assert_eq!(rows[0].conv_type, "user");

        // uid đã có dòng: gộp preview mới hơn + ẩn, xoá dòng gid.
        db.remember_conversation("GID2", "", "", "unknown");
        db.set_conversation_flags("GID2", Some(true), None, None, None);
        db.update_conversation_last("GID2", "unknown", "tin gid", "webchat", 9_000, "", "");
        db.remember_conversation("u2", "Bình", "", "user");
        db.update_conversation_last("u2", "user", "tin uid", "webchat", 8_000, "", "");
        db.migrate_global_ids(&[("GID2".into(), "u2".into(), "Bình".into())], "MG");
        let rows = db.conversations();
        assert_eq!(rows.len(), 2, "phải gộp, không nhân đôi");
        let u2 = rows.iter().find(|r| r.id == "u2").expect("u2");
        assert_eq!(u2.last_text, "tin gid", "ts lớn hơn thắng");
        assert!(u2.hidden, "flag từ dòng gid phải được giữ");
        assert!(rows.iter().all(|r| r.id != "GID2"));

        // me_global → gắn type cloud cho partition của mình.
        db.remember_conversation("MG", "", "", "unknown");
        db.migrate_global_ids(&[], "MG");
        let rows = db.conversations();
        assert_eq!(
            rows.iter().find(|r| r.id == "MG").map(|r| r.conv_type.as_str()),
            Some("cloud")
        );
    }

    #[test]
    fn wipe_messages_keeps_registry_identity_wipe_all_removes_it() {
        let dir = TempDir::new("registry-wipe");
        let db = Db::open(&dir.0).expect("open db");
        db.remember_conversation("u1", "An", "a.png", "user");
        db.set_conversation_flags("u1", Some(true), None, Some(true), Some(3));
        db.update_conversation_last("u1", "user", "hello", "webchat", 5_000, "m1", "");
        db.insert_sent("u1", "hello", 5_000);

        db.wipe_messages().expect("wipe messages");
        let rows = db.conversations();
        assert_eq!(rows.len(), 1, "danh tính + cờ phải còn sau wipe messages");
        assert!(rows[0].hidden);
        assert!(rows[0].pinned);
        assert_eq!(rows[0].last_text, "", "preview của tin đã xoá phải biến mất");
        assert_eq!(rows[0].last_ts, 0);
        assert_eq!(rows[0].unread, 0);

        db.wipe_all().expect("wipe all");
        assert!(db.conversations().is_empty(), "logout-wipe xoá registry");
    }

    #[test]
    fn cache_dedupe_and_history_shape() {
        let dir = TempDir::new("cache");
        let db = Db::open(&dir.0).expect("open db");
        assert!(db.cache_message("u1", "them", "An", "xin chào", 1_000, Some("m1"), Some("c1"), "chat.text", ""));
        // Cùng nội dung trong 15s → coi là trùng.
        assert!(!db.cache_message("u1", "them", "An", "xin chào", 2_000, Some("m1"), Some("c1"), "chat.text", ""));
        assert!(db.cache_message("u1", "me", "", "chào An", 3_000, None, None, "chat.text", ""));
        assert_eq!(db.count_messages("u1"), 2);

        let page = db.history("u1", None, None, 10).expect("history");
        assert_eq!(page.len(), 2);
        assert_eq!(page[0]["text"], "xin chào");
        assert_eq!(page[0]["from"], "them");
        assert_eq!(page[1]["from"], "me");
        assert_eq!(page[1]["sender"], "");

        let newer = db.history("u1", None, Some(1_500), 10).expect("after");
        assert_eq!(newer.len(), 1);
        assert_eq!(newer[0]["text"], "chào An");
    }

    #[test]
    fn local_msg_map_uses_latest_message_with_msg_id() {
        let dir = TempDir::new("map");
        let db = Db::open(&dir.0).expect("open db");
        assert!(db.cache_message("u1", "them", "An", "một", 1_000, Some("m1"), Some("c1"), "chat.text", ""));
        assert!(db.cache_message("u2", "them", "Bình", "hai", 2_000, Some("m2"), Some("c2"), "chat.text", ""));
        let map = db.local_msg_map();
        assert!(map.contains("\"u1\":\"m1\""), "local_msg_map thiếu u1: {map}");
        assert!(map.contains("\"u2\":\"m2\""), "local_msg_map thiếu u2: {map}");

        // Tin mới nhất không có msgId → server không có mốc để hỏi incremental.
        assert!(db.cache_message("u1", "me", "", "ba", 3_000, None, None, "chat.text", ""));
        let map = db.local_msg_map();
        assert!(!map.contains("\"u1\""), "u1 không nên có mốc khi tin cuối thiếu msgId");
        assert!(map.contains("\"u2\":\"m2\""));
    }

    #[test]
    fn group_ids_roundtrip_in_settings() {
        let dir = TempDir::new("groupids");
        let db = Db::open(&dir.0).expect("open db");
        assert!(db.group_ids().is_empty());
        // Id nhóm thật có thể toàn chữ số — phải giữ nguyên.
        let ids = vec!["2000000000000000001".to_string(), "g123".to_string()];
        db.save_group_ids(&ids);
        let got = db.group_ids();
        assert_eq!(got.len(), 2);
        assert!(got.contains("2000000000000000001"));
        assert!(got.contains("g123"));
        // Ghi đè lần sau thay vì cộng dồn.
        db.save_group_ids(&["42".to_string()]);
        assert_eq!(db.group_ids().into_iter().collect::<Vec<_>>(), vec!["42".to_string()]);
    }

    #[test]
    fn merge_group_ids_adds_without_losing_old_registry() {
        let dir = TempDir::new("mergegroupids");
        let db = Db::open(&dir.0).expect("open db");
        // getlg/v3 incremental: lượt 1 trả nhóm A.
        db.merge_group_ids(&["2000000000000000001".to_string()]);
        // Lượt 2 trả nhóm B (không có A) — A phải sống sót.
        db.merge_group_ids(&["1234567890123456789".to_string()]);
        let got = db.group_ids();
        assert_eq!(got.len(), 2, "merge additive, không mất registry cũ");
        assert!(got.contains("2000000000000000001"));
        assert!(got.contains("1234567890123456789"));
        // Trùng/rỗng/"0" tự khử, không nhân bản.
        db.merge_group_ids(&[
            "2000000000000000001".to_string(),
            String::new(),
            "0".to_string(),
        ]);
        assert_eq!(db.group_ids().len(), 2, "trùng + rỗng + 0 bị bỏ");
        // Persist thật sự: mở lại DB cùng thư mục.
        drop(db);
        let db2 = Db::open(&dir.0).expect("reopen db");
        assert_eq!(db2.group_ids().len(), 2, "registry sống qua restart");
    }

    #[test]
    fn remember_group_persists_identity_avatar_and_member_count() {
        let dir = TempDir::new("remembergroup");
        let db = Db::open(&dir.0).expect("open db");
        // Nguồn 1: getlg/v3 có đủ tên + sĩ số.
        db.remember_group("2000000000000000001", "Dự án ZaNeik", "https://avt/g.jpg", 5);
        // Nguồn 2: preload `isGroup` chỉ biết loại — không được xoá tên/sĩ số.
        db.remember_group("2000000000000000001", "", "", 0);
        // Nguồn 3: getmg-v2 trả sĩ số cập nhật.
        db.remember_group("2000000000000000001", "", "", 8);
        let row = db
            .conversations()
            .into_iter()
            .find(|r| r.id == "2000000000000000001")
            .expect("nhóm phải vào registry hội thoại");
        assert_eq!(row.name, "Dự án ZaNeik");
        assert_eq!(row.avatar, "https://avt/g.jpg");
        assert_eq!(row.member_count, 8, "sĩ số chỉ tăng, không hạ");
        assert_eq!(row.conv_type, "group");
        // Nâng cấp loại khi trước đó bị ghi nhầm `user` (resolve_conversation
        // chưa phân giải được) — id nhóm không thể trùng uid nên nâng an toàn.
        db.remember_conversation("9876543210987654321", "", "", "user");
        db.remember_group("9876543210987654321", "Nhóm mới", "", 3);
        let upgraded = db
            .conversations()
            .into_iter()
            .find(|r| r.id == "9876543210987654321")
            .expect("row");
        assert_eq!(upgraded.conv_type, "group");
        assert_eq!(upgraded.member_count, 3);
        // Id rỗng/"0" bỏ qua.
        db.remember_group("", "rác", "", 1);
        db.remember_group("0", "rác", "", 1);
        assert!(db.conversations().iter().all(|r| r.name != "rác"));
    }

    fn cache_oa(db: &Db, id: &str, ts: i64) {
        assert!(db.cache_message("oa1", "them", "OA", id, ts, Some(id), None, "webchat", ""));
        db.update_conversation_last("oa1", "oa", id, "webchat", ts, id, "");
    }

    #[test]
    fn thread_delete_keeps_arrivals_and_preview_after_reopen() {
        let dir = TempDir::new("delete-arrival");
        let db = Db::open_for_account(&dir.0, "1001").unwrap();
        cache_oa(&db, "100", 1000);
        let cutoff = db.thread_delete_cutoff("oa1").unwrap();
        cache_oa(&db, "101", 1000);
        db.delete_thread_local("oa1", cutoff, db.current_db_gen())
            .unwrap();
        drop(db);

        let db = Db::open_for_account(&dir.0, "1001").unwrap();
        let history = db.history("oa1", None, None, 10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["msgId"], "101");
        assert_eq!(db.conversations()[0].last_msg_id, "101");
        let cutoff = db.thread_delete_cutoff("oa1").unwrap();
        db.delete_thread_local("oa1", cutoff, db.current_db_gen())
            .unwrap();
        assert!(db.history("oa1", None, None, 10).unwrap().is_empty());
        assert!(db.conversations().is_empty());
    }

    #[test]
    fn thread_delete_rolls_back_when_preview_delete_fails() {
        let dir = TempDir::new("delete-rollback");
        let db = Db::open_for_account(&dir.0, "1001").unwrap();
        cache_oa(&db, "100", 1000);
        let cutoff = db.thread_delete_cutoff("oa1").unwrap();
        db.lock()
            .unwrap()
            .execute_batch(
                "CREATE TEMP TRIGGER fail_delete BEFORE DELETE ON conversations
             BEGIN SELECT RAISE(ABORT, 'cannot remove preview'); END;",
            )
            .unwrap();
        let err = db
            .delete_thread_local("oa1", cutoff, db.current_db_gen())
            .unwrap_err();
        assert!(err.contains("cannot remove preview"));
        assert!(!db.is_message_deleted("oa1", Some("100"), None, 1000));
        assert_eq!(db.history("oa1", None, None, 10).unwrap().len(), 1);
        assert_eq!(db.conversations()[0].last_msg_id, "100");
    }

    #[test]
    fn thread_delete_rejects_account_switch() {
        let dir = TempDir::new("delete-switch");
        let db = Db::open_for_account(&dir.0, "1001").unwrap();
        cache_oa(&db, "100", 1000);
        let generation = db.current_db_gen();
        let cutoff = db.thread_delete_cutoff("oa1").unwrap();
        db.switch_account(&dir.0, "1002").unwrap();
        cache_oa(&db, "200", 1000);
        assert!(db.delete_thread_local("oa1", cutoff, generation).is_err());
        assert_eq!(db.history("oa1", None, None, 1).unwrap()[0]["msgId"], "200");
    }

    #[test]
    fn history_hides_deleted_messages_and_notice_and_decodes_actions() {
        let dir = TempDir::new("delete-decode");
        let db = Db::open(&dir.0).expect("open db");

        // Target khớp globalDelMsgId qua msg_id.
        assert!(db.cache_message(
            "u1",
            "them",
            "An",
            "tin bị xoá global",
            1_000,
            Some("9000000000001"),
            Some("c1"),
            "webchat",
            ""
        ));
        // Target chỉ khớp clientDelMsgId qua cli_msg_id (fallback).
        assert!(db.cache_message(
            "u1",
            "them",
            "An",
            "tin bị xoá client",
            17_000,
            Some("m2"),
            Some("987654321"),
            "webchat",
            ""
        ));
        assert!(db.cache_message(
            "u1",
            "them",
            "Bình",
            "giữ lại",
            34_000,
            Some("m3"),
            Some("c3"),
            "webchat",
            ""
        ));
        // Notice xoá: không được hiện như bubble.
        let del = r#"[{"actionType":0,"clientDelMsgId":987654321,"globalDelMsgId":9000000000001,"type":1,"uidFrom":1,"uidTo":2}]"#;
        assert!(db.cache_message(
            "u1",
            "them",
            "An",
            "[Tin nhắn]",
            51_000,
            Some("d1"),
            Some("dc1"),
            "chat.delete",
            del
        ));
        // Tin hệ thống ghim: text placeholder phải được giải mã.
        let pin = serde_json::json!({
            "action": "msginfo.actionlist",
            "description": "",
            "params": serde_json::json!({
                "msg": {"vi": "%1$s đã ghim tin nhắn %2$s."},
                "highLightsV2": [{"dpn": "Dô La"}, {"dpn": "gì thế ku?"}]
            }).to_string()
        })
        .to_string();
        assert!(db.cache_message(
            "u1",
            "them",
            "An",
            "[Tin nhắn]",
            68_000,
            Some("p1"),
            Some("pc1"),
            "webchat",
            &pin
        ));

        let deleted = db.deleted_msg_ids("u1");
        assert!(deleted.contains("9000000000001"));
        assert!(deleted.contains("987654321"));

        let page = db.history("u1", None, None, 20).expect("history");
        let texts: Vec<&str> = page
            .iter()
            .filter_map(|m| m.get("text").and_then(Value::as_str))
            .collect();
        assert!(!texts.contains(&"tin bị xoá global"), "target global còn: {texts:?}");
        assert!(!texts.contains(&"tin bị xoá client"), "target client còn: {texts:?}");
        assert!(!texts.contains(&"[Tin nhắn]"), "notice/placeholder còn: {texts:?}");
        assert!(texts.contains(&"giữ lại"));
        assert!(texts.contains(&"Dô La đã ghim tin nhắn gì thế ku."));
        assert!(page.iter().all(|m| m["msg_type"] != "chat.delete"));
    }

    #[test]
    fn delete_messages_by_ids_matches_global_or_client_id() {
        let dir = TempDir::new("delete-ids");
        let db = Db::open(&dir.0).expect("open db");
        assert!(db.cache_message("u1", "them", "An", "a", 1_000, Some("g1"), Some("c1"), "webchat", ""));
        assert!(db.cache_message("u1", "them", "An", "b", 17_000, Some("g2"), Some("c2"), "webchat", ""));
        assert_eq!(db.delete_messages_by_ids(&["g1".to_string()]), 1);
        assert_eq!(db.delete_messages_by_ids(&["c2".to_string()]), 1);
        assert_eq!(db.count_messages("u1"), 0);
    }

    #[test]
    fn insert_sent_is_visible_in_history() {
        let dir = TempDir::new("sent");
        let db = Db::open(&dir.0).expect("open db");
        assert!(db.insert_sent("g1", "hello", 42));
        let page = db.history("g1", None, None, 10).expect("history");
        assert_eq!(page.len(), 1);
        assert_eq!(page[0]["from"], "me");
        assert_eq!(page[0]["text"], "hello");
    }

    #[test]
    fn cache_message_dedupes_by_msg_id_and_prefers_decoded_text() {
        let dir = TempDir::new("dedupe");
        let db = Db::open(&dir.0).expect("open db");
        assert!(db.cache_message("t", "me", "A", "[Tin nhắn]", 1000, Some("m1"), Some("c1"), "webchat", "{}"));
        assert!(!db.cache_message("t", "me", "A", "A đã ghim tin nhắn B.", 1200, Some("m1"), Some("c1"), "webchat", "{}"));
        let rows = db.history("t", None, None, 10).expect("history");
        assert_eq!(rows.len(), 1, "cùng msg_id chỉ 1 dòng");
        assert_eq!(rows[0]["text"], "A đã ghim tin nhắn B.");
    }

    #[test]
    fn open_cleans_duplicate_msg_ids_and_merges_reactions() {
        let dir = TempDir::new("dedupe2");
        {
            let db = Db::open(&dir.0).expect("open db");
            let conn = db.lock().expect("lock");
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, reactions)
                 VALUES ('t','me','A','[Tệp]',1000,'m1',NULL)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, reactions)
                 VALUES ('t','me','A','file.pdf',1001,'m1','{\"/-heart\":[\"u1\"]}')",
                [],
            )
            .unwrap();
        }
        let db = Db::open(&dir.0).expect("reopen db");
        let rows = db.history("t", None, None, 10).expect("history");
        assert_eq!(rows.len(), 1, "mở lại phải dọn bản trùng");
        assert_eq!(rows[0]["text"], "file.pdf");
        assert_eq!(rows[0]["reactions"]["/-heart"][0], "u1");
    }

    #[test]
    fn cleanup_keeps_empty_msg_id_rows_and_merges_longest_content() {
        let dir = TempDir::new("dedupe3");
        {
            let db = Db::open(&dir.0).expect("open db");
            let conn = db.lock().expect("lock");
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, content)
                 VALUES ('t','me','A','một',1000,'m1','{\"a\":1}')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, content)
                 VALUES ('t','me','A','một',1001,'m1','{\"a\":1,\"b\":2}')",
                [],
            )
            .unwrap();
            // msg_id rỗng là dữ liệu cũ: không được GROUP BY/cleanup xoá.
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id)
                 VALUES ('t','me','A','giữ một',2000,'')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id)
                 VALUES ('t','me','A','giữ hai',2001,'')",
                [],
            )
            .unwrap();
        }
        let db = Db::open(&dir.0).expect("reopen db");
        let conn = db.lock().expect("lock");
        let dup: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE msg_id='m1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(dup, 1, "bản trùng cùng msg_id phải gộp");
        let content: String = conn
            .query_row(
                "SELECT content FROM messages WHERE msg_id='m1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(content, "{\"a\":1,\"b\":2}", "phải gộp content dài hơn");
        let empty: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE msg_id=''",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(empty, 2, "msg_id rỗng không được bị cleanup xoá");
    }

    #[test]
    fn cache_message_distinct_msg_ids_within_15s_not_dropped() {
        let dir = TempDir::new("dedupe-15s");
        let db = Db::open(&dir.0).expect("open db");
        assert!(db.cache_message(
            "t1",
            "me",
            "Me",
            "[Ảnh]",
            10_000,
            Some("mid_1"),
            Some("cid_1"),
            "chat.photo",
            "{\"href\":\"a.jpg\"}",
        ));
        assert!(db.cache_message(
            "t1",
            "me",
            "Me",
            "[Ảnh]",
            11_500,
            Some("mid_2"),
            Some("cid_2"),
            "chat.photo",
            "{\"href\":\"b.jpg\"}",
        ));
        let hist = db.history("t1", None, None, 20).expect("history");
        assert_eq!(
            hist.len(),
            2,
            "2 ảnh khác msg_id gửi trong 15s không được gộp mất"
        );
    }

    #[test]
    fn search_messages_vietnamese_case_insensitive_and_respects_deleted() {
        let dir = TempDir::new("search-vi");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("t1", "peer", "An", "Họp ĐẦU TUẦN lúc 9h", 1000, Some("m1"), None, "webchat", "");
        db.cache_message("t1", "me", "", "Đã nhận đơn hàng", 2000, Some("m2"), None, "webchat", "");
        db.cache_message("t1", "peer", "An", "Tin bị xoá có đầu tuần", 3000, Some("m3"), None, "webchat", "");
        db.cache_message(
            "t1",
            "peer",
            "An",
            "",
            3500,
            Some("del1"),
            None,
            "chat.delete",
            "[{\"globalDelMsgId\":\"m3\"}]",
        );
        db.cache_message("t2", "peer", "Bình", "Đầu tuần vui vẻ", 4000, Some("m4"), None, "webchat", "");

        let in_t1 = db.search_messages(Some("t1"), "đầu tuần", 20).expect("search t1");
        assert_eq!(in_t1.len(), 1);
        assert_eq!(in_t1[0]["msgId"], "m1");

        let global = db.search_messages(None, "ĐẦU TUẦN", 20).expect("search global");
        assert_eq!(global.len(), 2);
        assert_eq!(global[0]["msgId"], "m4");
        assert_eq!(global[1]["msgId"], "m1");
    }

    #[test]
    fn prune_stale_global_id_groups_cleans_phantom_entries() {
        let dir = TempDir::new("prune-gid-groups");
        let db = Db::open(&dir.0).expect("open db");
        let gid_empty = "PTKF91J5K60LUPR271ILABCDEF123456";
        let gid_with_msg = "VT5FKOEG1MFULKNHH1234567890ABCDE";
        let real_group = "2000000000000000001";
        db.merge_group_ids(&[
            gid_empty.to_string(),
            gid_with_msg.to_string(),
            real_group.to_string(),
        ]);
        db.remember_conversation(gid_empty, "", "", "group");
        db.remember_conversation(gid_with_msg, "", "", "group");
        db.remember_group(real_group, "Nhóm thật", "", 5);
        db.cache_message(gid_with_msg, "them", "VinaPhone", "Khuyến mãi", 1000, Some("m1"), None, "webchat", "");

        db.prune_stale_global_id_groups();

        let gids = db.group_ids();
        assert!(gids.contains(real_group));
        assert!(!gids.contains(gid_empty));
        assert!(!gids.contains(gid_with_msg));
        let convs = db.conversations();
        assert!(!convs.iter().any(|c| c.id == gid_empty), "globalId rỗng phải bị xoá");
        let kept = convs.iter().find(|c| c.id == gid_with_msg).expect("giữ hội thoại có tin");
        assert_eq!(kept.conv_type, "unknown", "không được giữ cờ group trên globalId");
        assert_eq!(db.latest_sender_name(gid_with_msg).as_deref(), Some("VinaPhone"));
    }

    #[test]
    fn conv_msg_status_monotonic_and_hydrates_history_ticks() {
        let dir = TempDir::new("msg-status-wm");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("t1", "me", "", "m1", 1000, Some("100"), Some("c1"), "webchat", "");
        db.cache_message("t1", "me", "", "m2", 2000, Some("200"), Some("c2"), "webchat", "");
        db.cache_message("t1", "me", "", "m3", 3000, Some("300"), Some("c3"), "webchat", "");

        db.upsert_msg_status("t1", "u1", 150, 250, 5000);
        // Không được giảm watermark khi nhận mốc nhỏ hơn.
        db.upsert_msg_status("t1", "u1", 50, 100, 6000);
        let rows = db.list_msg_status("t1");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, 150);
        assert_eq!(rows[0].2, 250);

        let hist = db.history("t1", None, None, 10).expect("history");
        assert_eq!(hist.len(), 3);
        assert_eq!(hist[0]["seen"], true);
        assert_eq!(hist[0]["delivered"], true);
        assert_eq!(hist[1]["seen"], false);
        assert_eq!(hist[1]["delivered"], true);
        assert_eq!(hist[2]["seen"], false);
        assert_eq!(hist[2]["delivered"], false);
    }

    #[test]
    fn server_ts_replaces_local_clock_ts() {
        let dir = TempDir::new("server-ts");
        let db = Db::open(&dir.0).expect("open db");
        let local = 1_800_000_600_000; // đồng hồ máy nhanh 10 phút
        let server = 1_800_000_000_000;
        db.cache_message("u1", "me", "", "chào", local, Some("m1"), Some("c1"), "webchat", "");
        db.update_conversation_last("u1", "user", "chào", "webchat", local, "m1", "c1");
        // Bản echo trùng msgId không tự đổi giờ.
        db.cache_message("u1", "me", "", "chào", server, Some("m1"), None, "webchat", "");
        assert!(!db.adopt_server_ts("u1", Some("m1"), 0));
        assert!(db.adopt_server_ts("u1", Some("m1"), server));
        assert!(!db.adopt_server_ts("u1", Some("m1"), server));
        let row = db.conversations().into_iter().find(|r| r.id == "u1").unwrap();
        assert_eq!(row.last_ts, server);
    }

    #[test]
    fn trashed_message_not_resurrected_by_sync_redelivery() {
        let dir = TempDir::new("trash-sync-resurrect");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("t1", "me", "Tôi", "Tin bị xoá ở PC", 2000, Some("m2"), Some("c2"), "webchat", "");
        assert_eq!(db.set_message_trashed("t1", "m2", "c2", 2000, true).unwrap(), 1);
        // Echo `chat.delete` từ server về: bản sao Thùng rác phải được giữ nguyên.
        let (removed, _) = db.delete_messages_by_ids_with_threads(&["m2".into()]);
        assert_eq!(removed, 0);
        // Sync partition sau đó gửi lại đúng tin này từ server: không được sống lại.
        let rows = vec![SyncMsgRow {
            direction: "me".into(),
            sender: "Tôi".into(),
            text: "Tin bị xoá ở PC".into(),
            ts: 2000,
            msg_id: Some("m2".into()),
            cli_msg_id: Some("c2".into()),
            msg_type: "webchat".into(),
            ..Default::default()
        }];
        db.save_sync_partition_batch("t1", &rows, None);
        let hist = db.history("t1", None, None, 10).unwrap();
        assert!(
            hist.iter().all(|r| r["msgId"] != "m2"),
            "tin đã xoá không được sống lại sau sync: {hist:?}"
        );
    }

    #[test]
    fn hidden_trashed_messages_and_local_todos_persist_cleanly() {
        let dir = TempDir::new("hidden-trash-todo");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("t1", "them", "An", "Tin bí mật", 1000, Some("m1"), Some("c1"), "webchat", "");
        db.cache_message("t1", "them", "An", "Tin rác", 2000, Some("m2"), Some("c2"), "webchat", "");

        assert_eq!(db.set_message_hidden("t1", "m1", "c1", 1000, true).unwrap(), 1);
        assert_eq!(db.set_message_trashed("t1", "m2", "c2", 2000, true).unwrap(), 1);

        let hist = db.history("t1", None, None, 10).unwrap();
        assert_eq!(hist.len(), 1, "tin trong thùng rác không hiện trong history mặc định");
        assert_eq!(hist[0]["msgId"], "m1");
        assert_eq!(hist[0]["hidden"], true);

        let hidden_list = db.list_hidden_or_trashed_messages(20);
        assert_eq!(hidden_list.len(), 2);

        let todo = db.todo_insert_local("Kiểm tra bản build", 0, "t1").unwrap();
        let tid = todo["id"].as_str().unwrap().to_string();
        assert!(tid.starts_with("local-"));
        assert_eq!(db.todo_list_local().len(), 1);
        db.todo_toggle_local(&tid, true).unwrap();
        assert_eq!(db.todo_list_local()[0]["status"], 2);
        db.todo_delete_local(&tid).unwrap();
        assert!(db.todo_list_local().is_empty());
    }

    #[test]
    fn permanent_delete_and_clear_trash_preserve_hidden_messages() {
        let dir = TempDir::new("perm-delete-trash");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("t1", "them", "An", "Tin ẩn", 1000, Some("m1"), Some("c1"), "webchat", "");
        db.cache_message("t1", "them", "An", "Tin rác 1", 2000, Some("m2"), Some("c2"), "webchat", "");
        db.cache_message("t1", "them", "An", "Tin rác 2", 3000, Some("m3"), Some("c3"), "webchat", "");
        db.cache_message("t1", "them", "An", "Tin bình thường", 4000, Some("m4"), Some("c4"), "webchat", "");

        assert_eq!(db.set_message_hidden("t1", "m1", "c1", 1000, true).unwrap(), 1);
        assert_eq!(db.set_message_trashed("t1", "m2", "c2", 2000, true).unwrap(), 1);
        assert_eq!(db.set_message_trashed("t1", "m3", "c3", 3000, true).unwrap(), 1);

        // Xoá hẳn 1 tin trong thùng rác
        assert_eq!(db.permanently_delete_trashed_message("t1", "m2", "c2", 2000).unwrap(), 1);
        assert!(db.is_message_deleted("t1", Some("m2"), Some("c2"), 2000));
        // Không xoá tin đang chỉ ẩn (hidden = 1, trashed = 0)
        assert_eq!(db.permanently_delete_trashed_message("t1", "m1", "c1", 1000).unwrap(), 0);
        assert!(!db.is_message_deleted("t1", Some("m1"), Some("c1"), 1000));

        // Dọn sạch thùng rác: chỉ xoá m3 (trashed = 1), giữ nguyên m1 (hidden) và m4 (bình thường)
        assert_eq!(db.clear_all_trashed_messages().unwrap(), 1);
        assert!(db.is_message_deleted("t1", Some("m3"), Some("c3"), 3000));
        assert!(!db.is_message_deleted("t1", Some("m1"), Some("c1"), 1000));
        assert!(!db.is_message_deleted("t1", Some("m4"), Some("c4"), 4000));

        let remaining = db.list_hidden_or_trashed_messages(20);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0]["msg_id"], "m1");
    }

    #[test]
    fn recall_messages_by_ids_and_cleanup_recalled_notices() {
        let dir = TempDir::new("recall-undo");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("t1", "them", "An", "Tin gốc cần thu hồi", 1000, Some("777001"), Some("c777"), "webchat", "");
        // Giả lập dòng notice `chat.undo` cũ còn tồn đọng trong DB trước khi cleanup.
        db.cache_message(
            "t1",
            "them",
            "An",
            "[Tin nhắn]",
            2000,
            Some("777002"),
            Some("c778"),
            "chat.undo",
            r#"{"content":{"globalMsgId":777001,"cliMsgId":0,"deleteMsg":0}}"#,
        );
        // Mở lại DB để kích hoạt `cleanup_recalled_notices`.
        drop(db);
        let db = Db::open(&dir.0).expect("reopen db");
        let hist = db.history("t1", None, None, 10).unwrap();
        assert_eq!(hist.len(), 1, "dòng notice chat.undo phải bị dọn sạch");
        assert_eq!(hist[0]["msgId"], "777001");
        assert_eq!(hist[0]["msg_type"], "chat.undo");
        assert_eq!(hist[0]["text"], "Tin nhắn đã được thu hồi");

        // Kiểm tra trực tiếp `recall_messages_by_ids` trên 1 tin khác.
        db.cache_message("t1", "me", "", "Tin thứ hai", 3000, Some("888001"), Some("c888"), "webchat", "");
        assert_eq!(db.recall_messages_by_ids(&["888001".to_string()]), 1);
        let hist2 = db.history("t1", None, None, 10).unwrap();
        let m2 = hist2.iter().find(|r| r["msgId"] == "888001").unwrap();
        assert_eq!(m2["msg_type"], "chat.undo");
        assert_eq!(m2["text"], "Tin nhắn đã được thu hồi");
    }

    #[test]
    fn filter_messages_global_finds_mentions_and_reactions() {
        let dir = TempDir::new("filter-global");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("g1", "peer", "An", "Chào @Tuấn vào họp nhé", 1000, Some("m1"), None, "webchat", "");
        db.cache_message("g2", "peer", "Bình", "Thông báo @All gấp", 2000, Some("m2"), None, "webchat", "");
        db.cache_message("t1", "peer", "Chi", "Tin thường có tim", 3000, Some("m3"), None, "webchat", "");
        assert!(db.apply_reaction("m3", "❤️", "u1", false));

        let mentions = db.filter_messages_global("mentions", "999", "Tuấn", 20).expect("mentions");
        assert_eq!(mentions.len(), 2);
        assert_eq!(mentions[0]["msgId"], "m2");
        assert_eq!(mentions[1]["msgId"], "m1");

        let reacts = db.filter_messages_global("reactions", "999", "Tuấn", 20).expect("reactions");
        assert_eq!(reacts.len(), 1);
        assert_eq!(reacts[0]["msgId"], "m3");
    }

    #[test]
    fn recent_activity_events_khong_deadlock_va_gom_du_su_kien() {
        let dir = TempDir::new("recent-activity");
        let db = Db::open(&dir.0).expect("open db");
        let _ = db.todo_insert_local("Họp sprint chiều nay", 1_765_000_000_000, "g1");
        db.cache_message(
            "u2",
            "them",
            "An",
            "",
            1_765_000_001_000,
            Some("c1"),
            None,
            "chat.recommended",
            r#"{"action":"recommened.calltime","params":"{\"duration\":0,\"callType\":1}"}"#,
        );
        db.cache_message(
            "g1",
            "them",
            "Bình",
            "Chào @Dô La nhé",
            1_765_000_002_000,
            Some("m2"),
            None,
            "webchat",
            "",
        );
        let events = db.recent_activity_events("Dô La", 20);
        assert!(events.iter().any(|e| e["kind"] == "reminder"), "thiếu nhắc hẹn");
        assert!(events.iter().any(|e| e["kind"] == "call" && e["missed"] == true), "thiếu cuộc gọi nhỡ");
        assert!(events.iter().any(|e| e["kind"] == "activity"), "thiếu @mention");
    }

    #[test]
    fn call_log_dedupes_by_call_id_and_preserves_duration() {
        let dir = TempDir::new("call-dedupe");
        let db = Db::open(&dir.0).expect("open db");
        let local_content = r#"{"action":"recommened.groupcall","title":"sendGroupCallMessage","description":"Cuộc gọi video nhóm","params":"{\"callId\":1448727589,\"groupId\":718482615,\"type\":1,\"duration\":45,\"isEnableCallback\":1}"}"#;
        assert!(db.cache_message(
            "559422071561687871",
            "me",
            "",
            "Cuộc gọi video nhóm",
            1_796_582_000_000,
            None,
            Some("grpcall-1448727589"),
            "chat.recommended",
            local_content,
        ));
        // Lần gọi lạc quan thứ 2 cùng callId phải bị dedupe.
        assert!(!db.cache_message(
            "559422071561687871",
            "me",
            "",
            "Cuộc gọi video nhóm",
            1_796_582_000_500,
            None,
            Some("grpcall-1448727589"),
            "chat.recommended",
            local_content,
        ));
        // Sau đó server đồng bộ về cùng callId (có msg_id nhưng không có duration) -> gộp 1 dòng, giữ duration=45.
        let server_content = r#"{"action":"recommened.groupcall","title":"sendGroupCallMessage","description":"Cuộc gọi nhóm","params":"{\"callId\":1448727589,\"type\":1}"}"#;
        assert!(!db.cache_message(
            "559422071561687871",
            "me",
            "",
            "sendGroupCallMessage",
            1_796_582_001_000,
            Some("78899001122"),
            Some("c-srv-1"),
            "chat.recommended",
            server_content,
        ));
        let hist = db.history("559422071561687871", None, None, 10).unwrap();
        assert_eq!(hist.len(), 1, "phải gộp thành 1 badge duy nhất theo callId");
        assert_eq!(hist[0]["msgId"], "78899001122");
        assert_eq!(
            Db::extract_call_duration(hist[0]["content"].as_str().unwrap_or("")),
            45,
            "phải bảo toàn duration đã đo cục bộ"
        );
    }

    #[test]
    fn delete_messages_by_ids_rolls_back_conversation_preview() {
        let dir = TempDir::new("del-preview");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("cloud1", "me", "", "Ảnh cũ", 1_000, Some("m1"), Some("c1"), "chat.photo", "");
        db.cache_message("cloud1", "me", "", "Ảnh mới xoá", 2_000, Some("m2"), Some("c2"), "chat.photo", "");
        db.update_conversation_last("cloud1", "cloud", "Ảnh mới xoá", "chat.photo", 2_000, "m2", "c2");

        assert_eq!(db.delete_messages_by_ids(&["m2".to_string()]), 1);
        let conv = db
            .conversations()
            .into_iter()
            .find(|c| c.id == "cloud1")
            .expect("cloud1 phải tồn tại");
        assert_eq!(conv.last_text, "Ảnh cũ");
        assert_eq!(conv.last_ts, 1_000);
    }

    #[test]
    fn switch_account_isolates_history_and_backs_up_untagged_legacy_db() {
        let dir = TempDir::new("acct-isolation");
        // Giả lập DB legacy chưa gắn account_uid (trộn dữ liệu cũ).
        {
            let legacy = Db::open(&dir.0).expect("open legacy");
            legacy.cache_message("old_t", "them", "Old", "Tin cũ", 1000, Some("m0"), None, "webchat", "");
            legacy.set_setting("sync_ik", "old-ik");
        }
        let db = Db::open_for_account(&dir.0, "1001").expect("open acct 1001");
        assert_eq!(db.message_count(), 0, "DB tài khoản mới phải sạch hoàn toàn");
        assert!(db.setting("sync_ik").is_none(), "không được kế thừa sync_ik từ DB legacy");
        assert_eq!(db.setting("account_uid").as_deref(), Some("1001"));
        assert!(dir.0.join("zalo-lite.legacy.db.bak").exists(), "DB legacy phải được backup an toàn");

        // Ghi tin cho tài khoản 1001, sau đó chuyển sang 2002.
        db.cache_message("t_a", "me", "", "Xin chào A", 2000, Some("m1"), None, "webchat", "");
        db.remember_user("u_a", "Bạn A");
        db.switch_account(&dir.0, "2002").expect("switch to 2002");
        assert_eq!(db.message_count(), 0, "tài khoản 2002 không được thấy tin của 1001");
        assert!(db.user_names().is_empty());
        assert_eq!(db.setting("account_uid").as_deref(), Some("2002"));

        // Ghi tin cho 2002, đăng xuất -> switch_to_empty -> 0 tin.
        db.cache_message("t_b", "them", "B", "Tin B", 3000, Some("m2"), None, "webchat", "");
        db.switch_to_empty().expect("switch empty");
        assert_eq!(db.message_count(), 0);

        // Đăng nhập lại 1001 -> dữ liệu cũ của 1001 vẫn nguyên vẹn, không dính B.
        db.switch_account(&dir.0, "1001").expect("switch back 1001");
        assert_eq!(db.message_count(), 1);
        let h = db.history("t_a", None, None, 10).unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0]["text"], "Xin chào A");
        assert!(db.history("t_b", None, None, 10).unwrap().is_empty());
    }

    #[test]
    fn wipe_all_clears_user_names_and_local_todos_and_sync_pins() {
        let dir = TempDir::new("wipe-and-pins");
        let db = Db::open(&dir.0).expect("open");
        db.remember_user("u1", "An");
        db.remember_conversation("u1", "An", "", "user");
        db.remember_conversation("u2", "Bình", "", "user");
        db.set_conversation_flags("u1", None, None, Some(true), None);
        db.sync_pinned_flags(&["u2".to_string()]);
        let convs = db.conversations();
        assert!(!convs.iter().find(|c| c.id == "u1").unwrap().pinned);
        assert!(convs.iter().find(|c| c.id == "u2").unwrap().pinned);

        db.wipe_all().expect("wipe");
        assert!(db.user_names().is_empty());
        assert!(db.conversations().is_empty());
    }

    #[test]
    fn set_group_avatars_roundtrips_and_caps_at_four() {
        let dir = TempDir::new("group-avatars");
        let db = Db::open(&dir.0).expect("open");
        db.remember_group("g100", "Nhóm A", "", 6);
        db.set_group_avatars(
            "g100",
            &[
                "https://avt/1.jpg".into(),
                "https://avt/default".into(),
                "   ".into(),
                "https://avt/2.jpg".into(),
                "https://avt/1.jpg".into(),
                "https://avt/3.jpg".into(),
                "https://avt/4.jpg".into(),
                "https://avt/5.jpg".into(),
            ],
        );
        // Danh sách rỗng / toàn default không được xoá dữ liệu đã lưu.
        db.set_group_avatars("g100", &["https://avt/default".into(), "".into()]);

        let row = db
            .conversations()
            .into_iter()
            .find(|r| r.id == "g100")
            .expect("g100 phải tồn tại");
        assert_eq!(
            row.member_avatars,
            vec![
                "https://avt/1.jpg",
                "https://avt/2.jpg",
                "https://avt/3.jpg",
                "https://avt/4.jpg",
            ]
        );
    }

    #[test]
    fn prune_empty_synced_conversations_cleans_only_phantom_rows() {
        let dir = TempDir::new("prune-empty-convs");
        {
            let db = Db::open(&dir.0).expect("open");
            // 1) Hàng rỗng thuần từ sync cũ -> PHẢI bị dọn.
            db.remember_conversation("phantom_user", "Bạn chưa chat", "", "user");
            db.remember_group("phantom_group", "Nhóm trống", "", 5);
            // 2) Hội thoại có last_text -> GIỮ.
            db.remember_conversation("chatted_preview", "Có preview", "", "user");
            db.update_conversation_last("chatted_preview", "user", "Xin chào", "webchat", 1000, "m1", "c1");
            // 3) Hội thoại last_text rỗng nhưng có tin trong bảng messages -> GIỮ.
            db.remember_conversation("has_msg", "Có tin", "", "user");
            db.cache_message("has_msg", "them", "A", "Hello", 2000, Some("m2"), None, "webchat", "");
            // 4) Hội thoại ghim -> GIỮ.
            db.remember_conversation("pinned_empty", "Ghim", "", "user");
            db.set_conversation_flags("pinned_empty", None, None, Some(true), None);
            // 5) Hội thoại ẩn -> GIỮ.
            db.remember_conversation("hidden_empty", "Ẩn", "", "user");
            db.set_conversation_flags("hidden_empty", Some(true), None, None, None);
            // 6) Cloud của tôi -> GIỮ.
            db.remember_conversation("cloud_empty", "Cloud của tôi", "", "cloud");

            let removed = db.prune_empty_synced_conversations();
            assert_eq!(removed, 2, "chỉ dọn đúng 2 hàng phantom rỗng");
            let ids: std::collections::HashSet<String> =
                db.conversations().into_iter().map(|c| c.id).collect();
            assert!(!ids.contains("phantom_user"));
            assert!(!ids.contains("phantom_group"));
            assert!(ids.contains("chatted_preview"));
            assert!(ids.contains("has_msg"));
            assert!(ids.contains("pinned_empty"));
            assert!(ids.contains("hidden_empty"));
            assert!(ids.contains("cloud_empty"));

            // Chèn thêm 1 hàng phantom rồi reopen để kiểm tra init_schema tự dọn.
            db.remember_conversation("phantom_reopen", "Rỗng reopen", "", "user");
        }
        let db2 = Db::open(&dir.0).expect("reopen");
        let ids2: std::collections::HashSet<String> =
            db2.conversations().into_iter().map(|c| c.id).collect();
        assert!(!ids2.contains("phantom_reopen"), "init_schema phải tự dọn hàng rỗng");
        assert!(ids2.contains("chatted_preview"));
        assert!(ids2.contains("has_msg"));
        assert!(ids2.contains("pinned_empty"));
        assert!(ids2.contains("hidden_empty"));
        assert!(ids2.contains("cloud_empty"));
    }

    #[test]
    fn save_sync_partition_batch_inserts_dedupes_and_updates_conversation_fast() {
        let dir = TempDir::new("sync-batch-fast");
        let db = Db::open(&dir.0).expect("open db");
        let rows: Vec<SyncMsgRow> = (1..=2000)
            .map(|i| SyncMsgRow {
                direction: if i % 2 == 0 { "me".into() } else { "them".into() },
                sender: if i % 2 == 0 { String::new() } else { "An".into() },
                text: format!("Tin số {i}"),
                ts: 1_700_000_000_000 + i,
                msg_id: Some(format!("mid_{i}")),
                cli_msg_id: Some(format!("cid_{i}")),
                msg_type: "webchat".into(),
                content: String::new(),
                recall_ids: Vec::new(),
                ..Default::default()
            })
            .collect();
        let conv = SyncConvUpdate {
            conv_type: "user".into(),
            name: "An".into(),
            hint_oa: false,
            last_label: "Tin số 2000".into(),
            last_msg_type: "webchat".into(),
            last_ts: 1_700_000_002_000,
            last_msg_id: "mid_2000".into(),
            last_cli_msg_id: "cid_2000".into(),
        };
        let t0 = std::time::Instant::now();
        let n1 = db.save_sync_partition_batch("u_fast", &rows, Some(&conv));
        let elapsed = t0.elapsed();
        assert_eq!(n1, 2000);
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "2000 tin trong 1 transaction phải cực nhanh, thực tế {:?}",
            elapsed
        );
        // Chạy lại cùng batch -> dedupe hoàn toàn 0 tin mới.
        let n2 = db.save_sync_partition_batch("u_fast", &rows, Some(&conv));
        assert_eq!(n2, 0);
        let c = db
            .conversations()
            .into_iter()
            .find(|x| x.id == "u_fast")
            .expect("u_fast phải tồn tại");
        assert_eq!(c.last_text, "Tin số 2000");
        assert_eq!(c.last_ts, 1_700_000_002_000);
    }

    #[test]
    fn unresolved_senders_and_resolve_names_update_group_messages_and_backfill() {
        let dir = TempDir::new("resolve-senders");
        let db = Db::open(&dir.0).expect("open db");
        let gid1 = "26TNDJ1ISF3GGC0TDTE7B45Q9QNNP4O0";
        let gid2 = "2LFA3MOGNDT2K4G29KOID0BUK2EHDLG0";
        db.cache_message("g_res", "them", gid1, "Chào cả nhà", 1000, Some("m1"), None, "webchat", "");
        db.cache_message("g_res", "them", gid2, "Có ai ở sảnh không?", 2000, Some("m2"), None, "webchat", "");
        db.cache_message("g_res", "them", "Bạn Quen", "Có mình", 3000, Some("m3"), None, "webchat", "");

        let unresolved = db.unresolved_sender_ids(Some("g_res"), 50);
        assert_eq!(unresolved.len(), 2);
        assert!(unresolved.contains(&gid1.to_string()));
        assert!(unresolved.contains(&gid2.to_string()));

        let n = db.resolve_sender_names(&[
            (gid1.to_string(), "Thái Trang".to_string()),
            (gid2.to_string(), "Anh Minh B12".to_string()),
        ]);
        assert_eq!(n, 2);
        assert!(db.unresolved_sender_ids(Some("g_res"), 50).is_empty());

        let hist = db.history("g_res", None, None, 10).unwrap();
        let senders: Vec<&str> = hist.iter().filter_map(|v| v["sender"].as_str()).collect();
        assert_eq!(senders, vec!["Thái Trang", "Anh Minh B12", "Bạn Quen"]);

        // Tin mới đến mang lại gid1 -> backfill cập nhật ngay từ user_names.
        db.cache_message("g_res", "them", gid1, "Tin mới", 4000, Some("m4"), None, "webchat", "");
        assert_eq!(db.backfill_cached_sender_names(), 1);
        let hist2 = db.history("g_res", None, None, 10).unwrap();
        assert_eq!(hist2.last().unwrap()["sender"], "Thái Trang");
    }

    #[test]
    fn repair_synced_message_labels_fixes_video_doodle_link_and_contact() {
        let dir = TempDir::new("repair-labels");
        let db = Db::open(&dir.0).expect("open db");
        db.cache_message("t1", "them", "An", "[Tin nhắn]", 1000, Some("m1"), None, "chat.video.msg", "{}");
        db.cache_message("t1", "them", "An", "[Tin nhắn]", 2000, Some("m2"), None, "chat.doodle", "{}");
        db.cache_message(
            "t1",
            "them",
            "An",
            "[Cuộc gọi]",
            3000,
            Some("m3"),
            None,
            "chat.recommended",
            r#"{"action":"recommened.link","href":"https://example.com"}"#,
        );
        db.cache_message(
            "t1",
            "them",
            "An",
            "[Cuộc gọi]",
            4000,
            Some("m4"),
            None,
            "chat.recommended",
            r#"{"action":"recommened.user","params":"123"}"#,
        );
        db.cache_message(
            "t1",
            "them",
            "An",
            "[Cuộc gọi]",
            5000,
            Some("m5"),
            None,
            "chat.recommended",
            r#"{"action":"recommened.misscall"}"#,
        );

        let fixed = db.repair_synced_message_labels();
        assert_eq!(fixed, 4);

        let hist = db.history("t1", None, None, 10).unwrap();
        let texts: Vec<&str> = hist.iter().filter_map(|v| v["text"].as_str()).collect();
        assert_eq!(
            texts,
            vec!["[Video]", "[Hình vẽ]", "[Liên kết]", "[Danh thiếp]", "[Cuộc gọi]"]
        );
    }

    #[test]
    fn cache_message_dedupes_by_cli_msg_id_and_exact_ts_across_sources() {
        let dir = TempDir::new("dedupe-climid");
        let db = Db::open(&dir.0).expect("open db");

        // 1) Optimistic local message (chưa có msg_id) rồi WS/sync trả về cùng cli_msg_id có msg_id + mentions.
        assert!(db.cache_message(
            "t1",
            "me",
            "",
            "Chào @An",
            10_000,
            None,
            Some("cli_100"),
            "webchat",
            r#"{"text":"Chào @An","quote":{"msg":"hi"}}"#,
        ));
        assert!(!db.cache_message(
            "t1",
            "me",
            "",
            "Chào @An",
            10_200,
            Some("mid_100"),
            Some("cli_100"),
            "webchat",
            r#"{"text":"Chào @An","mentions":[{"uid":"u2","pos":5,"len":3,"type":0}]}"#,
        ));
        // Bản khác cùng cli_msg_id dù khác msg_id (vd. sync vs history) cũng KHÔNG được nhân đôi.
        assert!(!db.cache_message(
            "t1",
            "me",
            "",
            "Chào @An",
            10_250,
            Some("mid_100_alt"),
            Some("cli_100"),
            "webchat",
            "{}",
        ));
        // Trùng chính xác (thread_id, direction, ts, msg_type, text) với msg_id/cli_msg_id khác nguồn -> không nhân đôi.
        assert!(db.cache_message(
            "t1",
            "them",
            "An",
            "Hẹn 8h nhé",
            20_000,
            Some("mid_200a"),
            Some("cli_200a"),
            "webchat",
            "",
        ));
        assert!(!db.cache_message(
            "t1",
            "them",
            "An",
            "Hẹn 8h nhé",
            20_000,
            Some("mid_200b"),
            Some("cli_200b"),
            "webchat",
            "",
        ));

        let hist = db.history("t1", None, None, 20).expect("history");
        assert_eq!(hist.len(), 2, "không được tạo bản trùng theo cli_msg_id hoặc exact ts");
        assert_eq!(hist[0]["msgId"], "mid_100");
        let c0: Value = serde_json::from_str(hist[0]["content"].as_str().unwrap()).unwrap();
        assert!(c0.get("quote").is_some(), "phải giữ quote khi merge content");
        assert!(c0.get("mentions").is_some(), "phải giữ mentions khi merge content");
    }

    #[test]
    fn save_sync_partition_batch_dedupes_by_cli_msg_id_and_exact_signature() {
        let dir = TempDir::new("sync-dedupe-climid");
        let db = Db::open(&dir.0).expect("open db");

        // Tin đã có sẵn từ WS queue / preload với cli_msg_id = "c1" và msg_id khác / null.
        assert!(db.cache_message(
            "g1",
            "them",
            "Bình",
            "Báo cáo xong rồi",
            50_000,
            Some("mid_ws_1"),
            Some("c1"),
            "webchat",
            "",
        ));
        assert!(db.cache_message(
            "g1",
            "them",
            "Bình",
            "[Ảnh]",
            51_000,
            Some("mid_ws_2"),
            Some("c2"),
            "chat.photo",
            r#"{"href":"https://cdn.zalo/photo1.jpg"}"#,
        ));

        let rows = vec![
            // Cùng cli_msg_id = "c1" dù msg_id khác ("mid_sync_1") -> PHẢI bỏ qua!
            SyncMsgRow {
                direction: "them".into(),
                sender: "Bình".into(),
                text: "Báo cáo xong rồi".into(),
                ts: 50_005,
                msg_id: Some("mid_sync_1".into()),
                cli_msg_id: Some("c1".into()),
                msg_type: "webchat".into(),
                content: String::new(),
                recall_ids: Vec::new(),
                ..Default::default()
            },
            // Khác cả msg_id & cli_msg_id nhưng trùng chính xác (ts, direction, text) -> PHẢI bỏ qua!
            SyncMsgRow {
                direction: "them".into(),
                sender: "Bình".into(),
                text: "Báo cáo xong rồi".into(),
                ts: 50_000,
                msg_id: Some("mid_sync_1b".into()),
                cli_msg_id: Some("c1_alt".into()),
                msg_type: "webchat".into(),
                content: String::new(),
                recall_ids: Vec::new(),
                ..Default::default()
            },
            // Cùng (ts, msg_type, content_prefix) cho nhãn [Ảnh] -> PHẢI bỏ qua!
            SyncMsgRow {
                direction: "them".into(),
                sender: "Bình".into(),
                text: "[Ảnh]".into(),
                ts: 51_000,
                msg_id: Some("mid_sync_2".into()),
                cli_msg_id: Some("c2_alt".into()),
                msg_type: "chat.photo".into(),
                content: r#"{"href":"https://cdn.zalo/photo1.jpg"}"#.into(),
                recall_ids: Vec::new(),
                ..Default::default()
            },
            // Ảnh KHÁC trong cùng ms (content khác) -> PHẢI được chèn!
            SyncMsgRow {
                direction: "them".into(),
                sender: "Bình".into(),
                text: "[Ảnh]".into(),
                ts: 51_000,
                msg_id: Some("mid_sync_3".into()),
                cli_msg_id: Some("c3".into()),
                msg_type: "chat.photo".into(),
                content: r#"{"href":"https://cdn.zalo/photo2.jpg"}"#.into(),
                recall_ids: Vec::new(),
                ..Default::default()
            },
        ];

        let inserted = db.save_sync_partition_batch("g1", &rows, None);
        assert_eq!(inserted, 1, "chỉ được chèn duy nhất ảnh thứ 2 khác content");
        let hist = db.history("g1", None, None, 20).expect("history");
        assert_eq!(hist.len(), 3);
    }

    #[test]
    fn cleanup_duplicate_messages_merges_duplicate_cli_msg_id_rows() {
        let dir = TempDir::new("cleanup-climid");
        {
            let db = Db::open(&dir.0).expect("open db");
            let conn = db.lock().expect("lock");
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, cli_msg_id, msg_type, content, reactions)
                 VALUES ('t1','me','','[Tin nhắn]',1000,NULL,'c99','webchat','{\"quote\":{\"msg\":\"q\"}}','{\"/-heart\":[\"u2\"]}')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, cli_msg_id, msg_type, content, reactions)
                 VALUES ('t1','me','','Tin đầy đủ hơn',1005,'m99','c99','webchat','{\"text\":\"Tin đầy đủ hơn\"}',NULL)",
                [],
            )
            .unwrap();
            // cli_msg_id = '0' hoặc rỗng KHÔNG được bị gộp nhầm.
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, cli_msg_id, msg_type, content)
                 VALUES ('t1','them','An','Tin A',2000,'m_a','0','webchat','')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, cli_msg_id, msg_type, content)
                 VALUES ('t1','them','An','Tin B',2001,'m_b','0','webchat','')",
                [],
            )
            .unwrap();
        }
        let db = Db::open(&dir.0).expect("reopen db");
        let hist = db.history("t1", None, None, 20).expect("history");
        assert_eq!(hist.len(), 3, "phải gộp 2 dòng cùng cli_msg_id='c99', giữ nguyên 2 dòng cli='0'");
        assert_eq!(hist[0]["msgId"], "m99");
        assert_eq!(hist[0]["text"], "Tin đầy đủ hơn");
        assert_eq!(hist[0]["reactions"]["/-heart"][0], "u2");
        let c0: Value = serde_json::from_str(hist[0]["content"].as_str().unwrap()).unwrap();
        assert!(c0.get("quote").is_some(), "phải bảo toàn quote khi gộp cli_msg_id");
    }

    #[test]
    fn conversation_name_and_sync_muted_flags_behave_cleanly() {
        let dir = TempDir::new("conv-name-muted");
        let db = Db::open(&dir.0).expect("open db");

        db.remember_conversation("1000001", "Nguyễn An", "", "user");
        db.remember_conversation("1000002", "1000002", "", "user");
        db.remember_conversation("1000003", "26TNDJ1ISF3GGC0TDTE7B45Q9QNNP4O0", "", "user");
        db.remember_conversation("g_muted", "Nhóm Dev", "", "group");
        db.update_conversation_last("1000001", "user", "hi", "webchat", 1000, "m1", "c1");
        db.update_conversation_last("g_muted", "group", "yo", "webchat", 2000, "m2", "c2");

        assert_eq!(db.conversation_name("1000001").as_deref(), Some("Nguyễn An"));
        assert_eq!(db.conversation_name("1000002"), None);
        assert_eq!(db.conversation_name("1000003"), None);
        assert_eq!(db.conversation_name("missing"), None);

        // Đặt muted=1 cho 1000001 trước, rồi sync_muted_flags chỉ chứa g_muted và 1 ID chưa có trong DB ("g_unknown").
        db.set_conversation_flags("1000001", None, Some(true), None, None);
        db.sync_muted_flags(&["g_muted".to_string(), "g_unknown".to_string()]);

        let convs = db.conversations();
        assert!(!convs.iter().any(|c| c.id == "g_unknown"), "KHÔNG được tạo dòng ma trong conversations");
        assert!(!convs.iter().find(|c| c.id == "1000001").unwrap().muted, "1000001 phải được gỡ muted=0");
        assert!(convs.iter().find(|c| c.id == "g_muted").unwrap().muted, "g_muted phải được bật muted=1");

        let server_muted = db.server_muted_ids();
        assert!(server_muted.contains("g_muted"));
        assert!(server_muted.contains("g_unknown"));
        assert!(!server_muted.contains("1000001"));
    }

    #[test]
    fn sync_hidden_flags_unhides_on_server_and_clears_local_pin() {
        let dir = TempDir::new("hidden-unhide");
        let db = Db::open(&dir.0).expect("open db");
        db.remember_conversation("1002001", "An", "", "user");
        db.set_conversation_flags("1002001", Some(true), None, None, None);
        db.set_conversation_pin("1002001", Some("2580"));
        assert!(db.is_conversation_hidden("1002001").unwrap_or(false));
        assert!(db.conversation_pin_ids().iter().any(|id| id == "1002001"));

        // Bỏ ẩn trên điện thoại: server không còn trả thread này nữa.
        db.sync_hidden_flags(&[], None);

        assert!(!db.is_conversation_hidden("1002001").unwrap_or(true));
        let row = db
            .conversations()
            .into_iter()
            .find(|c| c.id == "1002001")
            .expect("row 1002001");
        assert!(!row.hidden);
        assert_eq!(db.verify_conversation_pin_status("1002001").unwrap(), None);
        assert!(!db.conversation_pin_ids().iter().any(|id| id == "1002001"));
    }

    #[test]
    fn sync_hidden_flags_assigns_server_md5_pin_and_tracks_pin_change() {
        let dir = TempDir::new("hidden-server-pin");
        let db = Db::open(&dir.0).expect("open db");
        db.remember_conversation("1002002", "Bình", "", "user");
        let md5_2580 = format!("{:x}", md5::compute(b"2580"));
        let md5_9999 = format!("{:x}", md5::compute(b"9999"));

        db.sync_hidden_flags(&["u1002002".to_string()], Some(&md5_2580));

        assert!(db.is_conversation_hidden("1002002").unwrap_or(false));
        assert!(db.conversation_pin_ids().iter().any(|id| id == "1002002"));
        assert_eq!(
            db.setting("server_hidden_pin_md5").as_deref(),
            Some(md5_2580.as_str())
        );
        let (salt, hash) = db
            .verify_conversation_pin_status("1002002")
            .unwrap()
            .expect("server MD5 pin");
        assert_eq!(salt, "");
        assert_eq!(hash, md5_2580);
        assert_eq!(crate::vault::verify_pin_hash(&salt, &hash, "2580"), (true, true));
        assert_eq!(crate::vault::verify_pin_hash(&salt, &hash, "0000"), (false, false));

        // Đổi PIN trên điện thoại: PIN mới có hiệu lực, PIN cũ bị từ chối.
        db.sync_hidden_flags(&["1002002".to_string()], Some(&md5_9999));
        let (salt, hash) = db
            .verify_conversation_pin_status("1002002")
            .unwrap()
            .expect("server MD5 pin mới");
        assert_eq!(crate::vault::verify_pin_hash(&salt, &hash, "9999"), (true, true));
        assert_eq!(crate::vault::verify_pin_hash(&salt, &hash, "2580"), (false, false));
    }

    #[test]
    fn upgrade_oa_conversations_from_messages_separates_oa_from_friends() {
        let dir = TempDir::new("upgrade-oa");
        let db = Db::open(&dir.0).expect("open db");

        // OA bị sync lưu nhầm là 'user' (Zalo, Zalo Video, ZA War)
        db.remember_conversation("oa_zalo", "Zalo", "", "user");
        db.update_conversation_last("oa_zalo", "user", "Đăng nhập thành công", "chat.list.action", 1000, "m1", "c1");

        db.remember_conversation("oa_game", "ZA War - Survival VN", "", "user");
        db.cache_message(
            "oa_game",
            "them",
            "ZA War",
            "Khuyến mãi",
            2000,
            Some("m2"),
            Some("c2"),
            "chat.webcontent",
            r#"{"params":"{\"item\":{\"zinstantdata_id\":\"templateId=15573\"}}"}"#,
        );

        // Bạn bè thật chia sẻ 1 link zinstant -> KHÔNG ĐƯỢC biến thành OA!
        db.remember_conversation("friend_1", "Nguyễn An", "", "user");
        db.cache_message(
            "friend_1",
            "them",
            "Nguyễn An",
            "Xem nè",
            3000,
            Some("m3"),
            Some("c3"),
            "chat.webcontent",
            r#"{"params":"{\"item\":{\"zinstantdata_id\":\"templateId=15573\"}}"}"#,
        );

        // Người lạ nhắn text thường -> giữ nguyên 'user' (vẫn là người lạ).
        db.remember_conversation("stranger_1", "Khách lạ", "", "user");
        db.cache_message("stranger_1", "them", "Khách lạ", "Xin chào", 4000, Some("m4"), Some("c4"), "webchat", "");

        let mut friends = std::collections::HashSet::new();
        friends.insert("friend_1".to_string());

        let upgraded = db.upgrade_oa_conversations_from_messages(&friends);
        assert_eq!(upgraded, 2);

        let convs = db.conversations();
        assert_eq!(convs.iter().find(|c| c.id == "oa_zalo").unwrap().conv_type, "oa");
        assert_eq!(convs.iter().find(|c| c.id == "oa_game").unwrap().conv_type, "oa");
        assert_eq!(convs.iter().find(|c| c.id == "friend_1").unwrap().conv_type, "user");
        assert_eq!(convs.iter().find(|c| c.id == "stranger_1").unwrap().conv_type, "user");
    }

    #[test]
    fn cleanup_recalled_notices_updates_conversation_last_text() {
        let dir = TempDir::new("cleanup-recalled-last-text");
        {
            let db = Db::open(&dir.0).expect("open db");
            db.remember_conversation("t_undo", "An", "", "user");
            db.update_conversation_last("t_undo", "user", "Nội dung gốc", "webchat", 1000, "991001", "c991");
            db.cache_message(
                "t_undo",
                "them",
                "An",
                "Nội dung gốc",
                1000,
                Some("991001"),
                Some("c991"),
                "webchat",
                "",
            );
            db.cache_message(
                "t_undo",
                "them",
                "An",
                "[Tin nhắn]",
                2000,
                Some("991002"),
                Some("c992"),
                "chat.undo",
                r#"{"content":{"globalMsgId":991001,"cliMsgId":0,"deleteMsg":0}}"#,
            );
        }
        // Mở lại DB để kích hoạt `cleanup_recalled_notices` và kiểm tra `conversations.last_text`.
        let db = Db::open(&dir.0).expect("reopen db");
        let conv = db
            .conversations()
            .into_iter()
            .find(|c| c.id == "t_undo")
            .expect("conversation t_undo");
        assert_eq!(conv.last_text, "Tin nhắn đã được thu hồi");
    }

    #[test]
    fn wipe_all_clears_sync_watermarks() {
        let dir = TempDir::new("wipe-watermarks");
        let db = Db::open(&dir.0).expect("open db");
        db.upsert_sync_watermark("oneone/ABC", "u1", 100, 200, true);
        assert_eq!(db.get_sync_watermarks().len(), 1);
        db.wipe_all().expect("wipe_all");
        assert!(
            db.get_sync_watermarks().is_empty(),
            "wipe_all phải xoá sạch bảng sync_watermarks"
        );
    }

    #[test]
    fn latest_sender_meta_batch_resolves_names_and_skips_deleted() {
        let dir = TempDir::new("sender-meta-batch");
        let db = Db::open(&dir.0).expect("open db");
        db.remember_user("u_an", "Nguyễn An");
        db.cache_message("g1", "them", "u_an", "Chào nhóm", 1000, Some("m1"), None, "webchat", "");
        db.cache_message("g1", "them", "u_other", "Tin sẽ xoá", 2000, Some("m2"), None, "webchat", "");
        db.cache_message(
            "g1",
            "them",
            "u_other",
            "",
            2100,
            Some("m3"),
            None,
            "chat.delete",
            r#"[{"globalDelMsgId": "m2"}]"#,
        );
        db.cache_message("g2", "me", "", "Mình gửi", 3000, Some("m4"), None, "webchat", "");

        let names = db.user_names();
        let tids = vec!["g1".to_string(), "g2".to_string(), "g_empty".to_string()];
        let batch = db.latest_sender_meta_batch(&tids, &names);
        assert_eq!(batch.get("g1"), Some(&(false, "Nguyễn An".to_string())));
        assert_eq!(batch.get("g2"), Some(&(true, String::new())));
        assert!(!batch.contains_key("g_empty"));
    }

    #[test]
    fn switch_account_same_path_short_circuits_and_indexes_updated() {
        let dir = TempDir::new("switch-same-path");
        let db = Db::open_for_account(&dir.0, "5555").expect("open acct 5555");
        // Kiểm tra index thừa đã bị gỡ và partial index mới đã được tạo + shrink_memory không lỗi.
        {
            let conn = db.lock().unwrap();
            let has_redundant: i64 = conn
                .query_row(
                    "SELECT COUNT(1) FROM sqlite_master WHERE type='index' AND name='idx_messages_thread'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(has_redundant, 0, "idx_messages_thread thừa phải được gỡ");
            let has_msgid: i64 = conn
                .query_row(
                    "SELECT COUNT(1) FROM sqlite_master WHERE type='index' AND name='idx_messages_msgid_only'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(has_msgid, 1);
            let has_climid: i64 = conn
                .query_row(
                    "SELECT COUNT(1) FROM sqlite_master WHERE type='index' AND name='idx_messages_climid_only'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(has_climid, 1);
            // Tạo TEMP TABLE chỉ tồn tại trên kết nối hiện tại để chứng minh switch cùng path không mở lại kết nối.
            conn.execute_batch("CREATE TEMP TABLE _same_conn_probe (v INTEGER); INSERT INTO _same_conn_probe VALUES (42);")
                .expect("create temp probe");
        }
        db.switch_account(&dir.0, "5555").expect("same-path short-circuit");
        {
            let conn = db.lock().unwrap();
            let v: i64 = conn
                .query_row("SELECT v FROM _same_conn_probe LIMIT 1", [], |r| r.get(0))
                .expect("temp table phải còn nguyên khi switch_account cùng path");
            assert_eq!(v, 42);
        }
        db.shrink_memory();
    }

    #[test]
    fn compact_message_content_strips_telemetry_keeps_mentions_decor_and_quote() {
        let telemetry = r#"{"propertyExt":{"ext":"{\"shouldParseLinkOrContact\":1}","type":1}}"#;
        assert_eq!(compact_message_content(telemetry), "");

        let with_quote =
            r#"{"propertyExt":{"ext":"{\"shouldParseLinkOrContact\":0}","type":1},"quote":{"msg":"hi"}}"#;
        let q = compact_message_content(with_quote);
        assert!(!q.contains("propertyExt"));
        assert!(q.contains("\"quote\""));

        let with_mentions = r#"{"propertyExt":{"mentions":"[{\"uid\":\"1\",\"pos\":0,\"len\":3}]"}}"#;
        assert_eq!(compact_message_content(with_mentions), with_mentions);

        let with_decor = r#"{"propertyExt":{"ext":"{\"decorInfo\":{\"style\":1}}"}}"#;
        assert_eq!(compact_message_content(with_decor), with_decor);
    }

    #[test]
    fn optimize_storage_if_needed_runs_once_and_preserves_messages() {
        let dir = TempDir::new("db-opt-v2");
        let db = Db::open(&dir.0.join("z.db")).unwrap();
        // Mô phỏng DB cũ nâng cấp (chưa có cờ `db_opt_v2`) và chèn trực tiếp 1 dòng có telemetry `propertyExt`.
        {
            let conn = db.lock().unwrap();
            conn.execute("DELETE FROM settings WHERE key = 'db_opt_v2'", [])
                .unwrap();
            conn.execute(
                "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, cli_msg_id, msg_type, content)
                 VALUES ('t1', 'in', 'A', 'hello', 1000, 'm1', 'c1', 'webchat', '{\"propertyExt\":{\"ext\":\"{\\\"shouldParseLinkOrContact\\\":1}\",\"type\":1}}')",
                [],
            )
            .unwrap();
        }
        assert!(db.optimize_storage_if_needed().is_some());
        // Lần 2 phải là no-op (`None`).
        assert!(db.optimize_storage_if_needed().is_none());
        let (cnt, content): (i64, String) = db
            .with_read(|c| {
                c.query_row(
                    "SELECT COUNT(*), COALESCE(MAX(content),'') FROM messages WHERE thread_id='t1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
            })
            .unwrap()
            .unwrap();
        assert_eq!(cnt, 1);
        assert_eq!(content, "");
    }

    #[test]
    fn local_msg_map_caps_recent_threads_and_byte_budget() {
        let dir = TempDir::new("db-lmm-cap");
        let db = Db::open(&dir.0.join("z.db")).unwrap();
        for i in 1..=120usize {
            let tid = format!("22361031018426{:04}", i);
            let mid = format!("7890123456{:04}", i);
            db.cache_message(
                &tid,
                "them",
                "U",
                "hi",
                (i as i64) * 1000,
                Some(&mid),
                None,
                "webchat",
                "",
            );
        }
        let (json, ts_map) = db.local_latest_ts_and_msg_map(
            Db::LOCAL_MSG_MAP_MAX_THREADS,
            Db::LOCAL_MSG_MAP_MAX_BYTES,
        );
        assert_eq!(ts_map.len(), 120, "bảng ts cục bộ phải giữ đủ toàn bộ 120 hội thoại");
        assert!(
            json.len() <= Db::LOCAL_MSG_MAP_MAX_BYTES,
            "JSON gửi GET query phải nằm trong ngân sách byte: len={}",
            json.len()
        );
        let parsed: serde_json::Map<String, Value> = serde_json::from_str(&json).unwrap();
        assert!(parsed.len() <= Db::LOCAL_MSG_MAP_MAX_THREADS);
        assert!(!parsed.is_empty());
        // Hội thoại mới nhất (#120) phải có mặt, hội thoại cũ nhất (#1) bị cắt bỏ.
        assert!(parsed.contains_key("223610310184260120"));
        assert!(!parsed.contains_key("223610310184260001"));
    }

    #[test]
    fn cache_message_backfills_empty_or_raw_uid_sender_on_duplicate_msg_id() {
        let dir = TempDir::new("db-backfill-sender");
        let db = Db::open(&dir.0.join("z.db")).unwrap();
        // Lần 1: tin nhóm vào DB bị trống sender.
        assert!(db.cache_message("g1", "them", "", "Chào nhóm", 1000, Some("m100"), None, "webchat", ""));
        // Lần 2: cùng msg_id nhưng có uidFrom -> phải tự bù uidFrom và trả true.
        assert!(db.cache_message("g1", "them", "223610310184261264", "Chào nhóm", 1000, Some("m100"), None, "webchat", ""));
        // Lần 3: cùng msg_id có tên hiển thị thật -> nâng cấp từ UID thô sang tên thật.
        assert!(db.cache_message("g1", "them", "Nguyễn Văn A", "Chào nhóm", 1000, Some("m100"), None, "webchat", ""));
        // Lần 4: gặp lại UID thô không được ghi đè mất tên thật.
        assert!(!db.cache_message("g1", "them", "223610310184261264", "Chào nhóm", 1000, Some("m100"), None, "webchat", ""));

        let hist = db.history("g1", None, None, 10).unwrap();
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0]["sender"], "Nguyễn Văn A");
    }

    #[test]
    fn deleted_message_tombstone_blocks_resurrection_across_reopen() {
        let dir = TempDir::new("db-delete-tombstone");
        {
            let db = Db::open(&dir.0).unwrap();
            assert!(db.cache_message("cloud1", "me", "", "file.txt", 1000, Some("m1"), Some("c1"), "share.file", ""));
            assert!(db.cache_message("cloud1", "me", "", "secret-del", 2000, Some("m2"), Some("c2"), "webchat", ""));
            assert_eq!(db.delete_messages_by_ids(&["m2".to_string()]), 1);
            assert!(db.is_message_deleted("cloud1", Some("m2"), None, 2000));
            assert!(db.is_message_deleted("cloud1", None, Some("c2"), 0));
            assert!(db.is_message_deleted("cloud1", None, None, 2000));
            // Hồi sinh lại bằng msg_id, cli_msg_id hoặc cặp (thread, ts) đều phải bị chặn.
            assert!(!db.cache_message("cloud1", "me", "", "secret-del", 2000, Some("m2"), Some("c2"), "webchat", ""));
            assert!(!db.cache_message("cloud1", "me", "", "secret-del", 2000, None, Some("c2"), "webchat", ""));
            assert!(!db.cache_message("cloud1", "me", "", "secret-del", 2000, None, None, "webchat", ""));
        }
        // Mở lại DB mới — tombstone trong settings vẫn phải có hiệu lực.
        let db2 = Db::open(&dir.0).unwrap();
        assert!(db2.is_message_deleted("cloud1", Some("m2"), None, 2000));
        assert!(db2.is_message_deleted("cloud1", None, Some("c2"), 0));
        assert!(db2.is_message_deleted("cloud1", None, None, 2000));
        assert!(!db2.cache_message("cloud1", "me", "", "secret-del", 2000, Some("m2"), Some("c2"), "webchat", ""));
        let hist = db2.history("cloud1", None, None, 10).unwrap();
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0]["text"], "file.txt");
    }

    #[test]
    fn sqlcipher_migrates_plaintext_db_and_encrypts_at_rest() {
        let dir = TempDir::new("db-sqlcipher-migrate");
        let db_file = dir.0.join("zalo-lite.db");
        let secret_msg = "Tin nhan bi mat phai ma hoa AES256 SQLCipher 998877";
        // 1) Tạo DB thường (plaintext) như phiên bản cũ.
        {
            let plain_db = Db::open(&dir.0).unwrap();
            assert!(plain_db.cache_message(
                "u1",
                "me",
                "Tuấn",
                secret_msg,
                1796800000000,
                Some("m_sec_1"),
                Some("c_sec_1"),
                "webchat",
                ""
            ));
            plain_db.set_conversation_pin("u1", Some("2468"));
        }
        assert!(
            is_plaintext_sqlite_file(&db_file),
            "DB ban đầu phải có header SQLite format 3"
        );

        // 2) Mở lại với khoá SQLCipher -> tự di trú nguyên tử sang DB mã hoá AES-256.
        let key_hex = crate::vault::derive_db_key_hex(&[0x55u8; 32], "u1");
        {
            let enc_db = Db::open_with_key(&dir.0, Some(&key_hex)).unwrap();
            let hist = enc_db.history("u1", None, None, 10).unwrap();
            assert_eq!(hist.len(), 1);
            assert_eq!(hist[0]["text"], secret_msg);
            // Xác minh kết nối đọc WAL cũng mở giải mã được.
            let previews = enc_db.latest_previews_batch(&["u1".to_string()]);
            assert_eq!(
                previews.get("u1").map(|p| p.1.as_str()),
                Some(secret_msg)
            );
            // Xác minh PIN đã lưu bằng Argon2id.
            let (salt, hash) = enc_db.conversation_pin("u1").expect("pin tồn tại");
            assert!(hash.starts_with("argon2id$"));
            assert_eq!(crate::vault::verify_pin_hash(&salt, &hash, "2468"), (true, false));
        }

        // 3) Kiểm tra file trên đĩa thực sự đã mã hoá (không còn header SQLite và không chứa chữ thường).
        assert!(
            !is_plaintext_sqlite_file(&db_file),
            "DB sau di trú không được còn header SQLite format 3"
        );
        let raw_bytes = std::fs::read(&db_file).unwrap();
        assert!(
            !raw_bytes
                .windows(secret_msg.len())
                .any(|w| w == secret_msg.as_bytes()),
            "nội dung tin nhắn không được xuất hiện dạng chữ thường trong file DB"
        );
        // Không thể mở DB mã hoá khi thiếu khoá (OS Keyring tắt).
        assert!(Db::open_with_key(&dir.0, None).is_err());

        // 4) Mở lại lần 2 với đúng khoá SQLCipher -> đọc bình thường không migrate lại.
        let enc_db2 = Db::open_with_key(&dir.0, Some(&key_hex)).unwrap();
        let hist2 = enc_db2.history("u1", None, None, 10).unwrap();
        assert_eq!(hist2.len(), 1);
        assert_eq!(hist2[0]["text"], secret_msg);
    }

    #[test]
    fn fts5_search_matches_vietnamese_with_and_without_diacritics_and_history_around_jumps_deep() {
        let dir = TempDir::new("db-fts5-and-around");
        let db = Db::open(&dir.0).unwrap();
        // Chèn 120 tin (mốc ts tăng dần 1000..=120000), trong đó tin #5 (rất xa hiện tại) chứa tiếng Việt có dấu.
        for i in 1..=120i64 {
            let txt = if i == 5 {
                "Báo cáo tài chính quý 4 cần gửi gấp cho sếp".to_string()
            } else {
                format!("Tin nhắn thường số {i}")
            };
            assert!(db.cache_message(
                "t_deep",
                "them",
                "An",
                &txt,
                i * 1000,
                Some(&format!("m{i}")),
                Some(&format!("c{i}")),
                "webchat",
                ""
            ));
        }
        // Thêm 1 hội thoại khác có chữ "Báo cáo" để chứng minh FTS5 v2 tách đúng `thread_id`.
        assert!(db.cache_message(
            "t_other_group",
            "them",
            "Bình",
            "Báo cáo khác ở nhóm khác @An",
            125_000,
            Some("m_other"),
            Some("c_other"),
            "webchat",
            ""
        ));

        // FTS5 tìm khớp cả không dấu lẫn có dấu.
        let hits_no_accent = db.search_messages(None, "bao cao tai chinh", 20).unwrap();
        assert_eq!(hits_no_accent.len(), 1);
        assert_eq!(hits_no_accent[0]["ts"], 5000);

        let hits_accent = db.search_messages(Some("t_deep"), "Báo cáo", 20).unwrap();
        assert_eq!(hits_accent.len(), 1);
        assert_eq!(hits_accent[0]["msgId"], "m5");

        // Kiểm chứng tìm kiếm cụm từ chính xác như "chị 2":
        // - Phải khớp "Gọi chị 2 đi ăn"
        // - KHÔNG được khớp tin rời rạc kiểu "Hôm nay chính thức mở bán ngày 20/12" hay "chỉ 2 người" (khi gõ có dấu).
        assert!(db.cache_message(
            "t_deep",
            "them",
            "An",
            "Gọi chị 2 đi ăn tối nha",
            130_000,
            Some("m_chi2"),
            Some("c_chi2"),
            "webchat",
            ""
        ));
        assert!(db.cache_message(
            "t_deep",
            "them",
            "An",
            "Hôm nay chính thức triển khai ngày 20/12/2026",
            131_000,
            Some("m_chinh20"),
            Some("c_chinh20"),
            "webchat",
            ""
        ));
        assert!(db.cache_message(
            "t_deep",
            "them",
            "An",
            "Chỉ 2 người đi thôi",
            132_000,
            Some("m_chi_hoi2"),
            Some("c_chi_hoi2"),
            "webchat",
            ""
        ));
        let exact_chi2 = db.search_messages(None, "chị 2", 20).unwrap();
        assert_eq!(exact_chi2.len(), 1, "gõ có dấu 'chị 2' chỉ khớp đúng cụm 'chị 2'");
        assert_eq!(exact_chi2[0]["msgId"], "m_chi2");

        let unaccented_chi2 = db.search_messages(None, "chi 2", 20).unwrap();
        assert_eq!(
            unaccented_chi2.len(),
            2,
            "gõ không dấu 'chi 2' khớp 'chị 2' & 'Chỉ 2', KHÔNG khớp 'chính ... 20/12'"
        );

        let hits_both = db.search_messages(None, "Báo cáo", 20).unwrap();
        assert_eq!(hits_both.len(), 2);
        assert_eq!(hits_both[0]["msgId"], "m_other", "phải sắp giảm dần theo ts");

        // Kiểm chứng list_hidden_or_trashed_messages, list_recalled_messages_page và filter_messages_global
        // hoạt động đúng + EXPLAIN QUERY PLAN dùng index (không full table SCAN messages).
        db.set_message_hidden("t_deep", "m10", "", 10_000, true).unwrap();
        let hidden_list = db.list_hidden_or_trashed_messages(50);
        assert_eq!(hidden_list.len(), 1);
        assert_eq!(hidden_list[0]["msg_id"], "m10");

        let mentions = db.filter_messages_global("mentions", "u1", "An", 20).unwrap();
        assert_eq!(mentions.len(), 1);
        assert_eq!(mentions[0]["msgId"], "m_other");

        let plan_summary = db
            .with_read(|conn| {
                let mut plans = Vec::new();
                for sql in [
                    "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE hidden = 1 ORDER BY ts DESC LIMIT 10",
                    "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE trashed = 1 ORDER BY ts DESC LIMIT 10",
                    "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE msg_type IN ('chat.undo', 'recall') ORDER BY ts DESC LIMIT 10",
                    "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE reactions IS NOT NULL AND length(reactions) > 2 ORDER BY ts DESC LIMIT 10",
                    "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE instr(text, '@') > 0 ORDER BY ts DESC LIMIT 10",
                ] {
                    let mut st = conn.prepare(sql).unwrap();
                    let detail: Vec<String> = st
                        .query_map([], |r| r.get::<_, String>(3))
                        .unwrap()
                        .flatten()
                        .collect();
                    plans.push(detail.join(" | "));
                }
                plans
            })
            .unwrap();
        for p in &plan_summary {
            assert!(
                p.contains("USING") || p.contains("SEARCH"),
                "truy vấn phải đi qua partial index thay vì full table scan: {p}"
            );
        }

        // history_around nhảy trực tiếp tới mốc ts=5000 (cách hiện tại 115 tin) chỉ trong 1 lượt đọc!
        let (win, has_older, has_newer) = db.history_around("t_deep", 5000, 3, 4).unwrap();
        assert!(has_older, "phải còn tin cũ hơn (1..=2)");
        assert!(has_newer, "phải còn tin mới hơn (10..=120)");
        assert_eq!(win.len(), 7, "3 tin <=5000 (3000,4000,5000) + 4 tin >5000 (6000..=9000)");
        assert_eq!(win[0]["ts"], 3000);
        assert_eq!(win[2]["ts"], 5000);
        assert_eq!(win[6]["ts"], 9000);
    }

    #[test]
    fn crit_01_sqlite_busy_does_not_rename_or_wipe_db_while_not_a_database_rotates() {
        let dir = TempDir::new("crit01-busy-vs-notadb");
        let db_file = dir.0.join("zalo-lite.db");
        let key_a = crate::vault::derive_db_key_hex(&[0x11u8; 32], "u_crit01");
        let key_b = crate::vault::derive_db_key_hex(&[0x22u8; 32], "u_crit01");

        {
            let db = Db::open_with_key(&dir.0, Some(&key_a)).expect("open encrypted db");
            db.set_setting("account_uid", "u_crit01");
            assert!(db.cache_message(
                "t1",
                "me",
                "",
                "Tin quan trọng không được mất khi SQLITE_BUSY",
                1_000,
                Some("m_keep_1"),
                Some("c_keep_1"),
                "webchat",
                "",
            ));
        }

        let count_locked_baks = |p: &Path| -> usize {
            std::fs::read_dir(p)
                .unwrap()
                .flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.contains(".locked-") && n.ends_with(".bak")
                })
                .count()
        };

        // 1) Giữ khoá độc quyền (BEGIN EXCLUSIVE) trên kết nối khác để gây SQLITE_BUSY:
        //    PHẢI trả về Err và TUYỆT ĐỐI KHÔNG đổi tên DB sang .locked-*.bak hay xoá dữ liệu!
        {
            let blocker = rusqlite::Connection::open(&db_file).expect("open blocker");
            apply_sqlcipher_key(&blocker, &key_a).expect("key blocker");
            blocker
                .execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; INSERT INTO settings(key,value) VALUES ('_lock_probe','1') ON CONFLICT(key) DO UPDATE SET value='1';")
                .expect("acquire exclusive lock");

            let busy_res = open_connection_at_with_timeout(&db_file, Some(&key_a), 40);
            assert!(
                busy_res.is_err(),
                "SQLITE_BUSY phải trả về Err thay vì ghi đè DB trống"
            );
            assert_eq!(
                count_locked_baks(&dir.0),
                0,
                "SQLITE_BUSY không bao giờ được đổi tên DB thành .locked-*.bak"
            );
            // read_account_uid_from_db cũng phải trả None sạch sẽ khi DB đang bận mà không phá hỏng file.
            let _ = read_account_uid_from_db(&db_file, None);

            let _ = blocker.execute_batch("ROLLBACK; PRAGMA locking_mode=NORMAL;");
        }

        // Mở lại với key_a sau khi nhả lock -> toàn bộ tin nhắn còn nguyên 100%!
        {
            let db = Db::open_with_key(&dir.0, Some(&key_a)).expect("reopen after busy");
            let hist = db.history("t1", None, None, 10).expect("history");
            assert_eq!(hist.len(), 1);
            assert_eq!(
                hist[0]["text"],
                "Tin quan trọng không được mất khi SQLITE_BUSY"
            );
        }

        // 2) Mở bằng sai khoá SQLCipher (NotADatabase) -> lúc này mới xoay vòng sang .locked-*.bak an toàn.
        {
            let _fresh = open_connection_at_with_timeout(&db_file, Some(&key_b), 100)
                .expect("NotADatabase rotates to .locked-*.bak and opens fresh DB");
            assert!(
                count_locked_baks(&dir.0) >= 1,
                "NotADatabase phải sao lưu DB cũ sang .locked-*.bak"
            );
        }
    }

    #[test]
    fn crit_02_account_owner_uid_and_db_gen_advance_across_switches() {
        let dir = TempDir::new("crit02-owner-gen");
        let plain = Db::open(&dir.0.join("plain.db")).expect("open plain");
        assert_eq!(plain.current_owner_uid(), None);
        assert!(!plain.matches_owner("1001"));
        assert!(!plain.matches_owner(""));

        let db = Db::open_for_account(&dir.0, " 1001 ").expect("open acct 1001");
        assert_eq!(db.current_owner_uid().as_deref(), Some("1001"));
        assert!(db.matches_owner("1001"));
        assert!(db.matches_owner(" 1001 "));
        assert!(!db.matches_owner("2002"));
        let g1 = db.current_db_gen();

        db.switch_account(&dir.0, "2002").expect("switch 2002");
        let g2 = db.current_db_gen();
        assert!(g2 > g1, "switch_account sang tài khoản mới phải tăng db_gen");
        assert_eq!(db.current_owner_uid().as_deref(), Some("2002"));
        assert!(db.matches_owner("2002"));
        assert!(!db.matches_owner("1001"));

        db.switch_to_empty().expect("switch_to_empty");
        let g3 = db.current_db_gen();
        assert!(g3 > g2, "switch_to_empty phải tăng db_gen");
        assert_eq!(db.current_owner_uid(), None);
        assert!(!db.matches_owner("2002"));
    }

    #[test]
    fn crit_03_fts5_large_db_backfill_zero_trigger_overlap_and_survives_restart_cursor() {
        let dir = TempDir::new("crit03-fts5-no-corrupt-vtab");
        let db = Db::open(&dir.0).expect("open db");

        // Nạp nhanh 5.200 dòng (> ngưỡng 5.000 dòng của DB lớn) rồi giả lập trạng thái cần backfill FTS5 v2.
        {
            let mut conn = db.lock().unwrap();
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .unwrap();
            {
                let mut ins = tx
                    .prepare(
                        "INSERT INTO messages (thread_id, direction, sender, text, ts, msg_id, cli_msg_id, msg_type)
                         VALUES ('t_big', 'them', 'An', ?1, ?2, ?3, ?4, 'webchat')",
                    )
                    .unwrap();
                for i in 1..=5200i64 {
                    ins.execute(rusqlite::params![
                        format!("Nội dung kiểm thử FTS5 dòng số {i}"),
                        i * 100,
                        format!("mb_{i}"),
                        format!("cb_{i}"),
                    ])
                    .unwrap();
                }
            }
            tx.execute(
                "INSERT INTO settings(key, value) VALUES ('fts5_ready_v2', '0')
                 ON CONFLICT(key) DO UPDATE SET value = '0'",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO settings(key, value) VALUES ('fts5_cursor_id', '0')
                 ON CONFLICT(key) DO UPDATE SET value = '0'",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
            init_schema(&conn).expect("init_schema large db");

            // Khi fts5_ready_v2 != '1' và DB > 5000 dòng, init_schema PHẢI gỡ sạch messages_ai/ad/au!
            let main_trig_cnt: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='trigger' AND name IN ('messages_ai','messages_ad','messages_au')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                main_trig_cnt, 0,
                "messages_ai/ad/au phải bị gỡ khi đang chờ backfill nền để 0% nhân đôi rowid"
            );
        }
        db.fts_ready
            .store(false, std::sync::atomic::Ordering::Release);

        // Bước 1: backfill 2.000 dòng đầu (cur = 0 -> 2000).
        assert_eq!(db.run_fts5_backfill_step(2000).unwrap(), false);
        assert_eq!(db.setting("fts5_cursor_id").as_deref(), Some("2000"));

        // Ghi xen kẽ khi cur = 2000:
        // - Chèn tin mới (id > 5200, chưa tới lượt backfill -> KHÔNG được bắn trigger chèn sớm!)
        assert!(db.cache_message(
            "t_big",
            "them",
            "An",
            "Tin mới chèn lúc đang backfill dở dang",
            999_000,
            Some("mb_new_during"),
            Some("cb_new_during"),
            "webchat",
            "",
        ));
        // - Cập nhật 1 tin đã backfill (id <= 2000) và 1 tin chưa backfill (id > 2000).
        {
            let conn = db.lock().unwrap();
            conn.execute(
                "UPDATE messages SET text = 'Đã sửa dòng 150 đã qua cursor' WHERE msg_id = 'mb_150'",
                [],
            )
            .unwrap();
            conn.execute(
                "UPDATE messages SET text = 'Đã sửa dòng 3500 chưa qua cursor' WHERE msg_id = 'mb_3500'",
                [],
            )
            .unwrap();
        }
        // - Xoá 1 tin đã backfill (id <= 2000) và 1 tin chưa backfill (id > 2000).
        assert_eq!(
            db.delete_messages_by_ids(&["mb_250".to_string(), "mb_3600".to_string()]),
            2
        );

        // Giả lập app restart giữa chừng tại cur = 2000 -> chạy lại init_schema rồi hoàn tất các bước còn lại.
        {
            let conn = db.lock().unwrap();
            init_schema(&conn).expect("re-init at cur=2000");
        }
        assert_eq!(db.run_fts5_backfill_step(2000).unwrap(), false);
        assert_eq!(db.run_fts5_backfill_step(2000).unwrap(), true);
        assert_eq!(db.setting("fts5_ready_v2").as_deref(), Some("1"));
        assert_eq!(db.setting("fts5_cursor_id").as_deref(), Some("0"));

        // Hậu backfill: trigger chính đã khôi phục, thử UPDATE + DELETE + INSERT trực tiếp và chạy FTS5 integrity-check!
        assert!(db.cache_message(
            "t_big",
            "me",
            "",
            "Tin chèn sau khi hoàn tất backfill",
            1_000_000,
            Some("mb_after"),
            Some("cb_after"),
            "webchat",
            "",
        ));
        assert_eq!(db.recall_messages_by_ids(&["mb_500".to_string()]), 1);
        assert_eq!(db.delete_messages_by_ids(&["mb_501".to_string()]), 1);

        {
            let conn = db.lock().unwrap();
            conn.execute(
                "INSERT INTO messages_fts(messages_fts) VALUES('integrity-check')",
                [],
            )
            .expect("FTS5 integrity-check phải PASS tuyệt đối (0% SQLITE_CORRUPT_VTAB)");
        }

        let hit1 = db.search_messages(Some("t_big"), "dòng 150 đã qua cursor", 10).unwrap();
        assert_eq!(hit1.len(), 1);
        let hit2 = db.search_messages(Some("t_big"), "dòng 3500 chưa qua cursor", 10).unwrap();
        assert_eq!(hit2.len(), 1);
        let hit3 = db.search_messages(Some("t_big"), "bắt đầu", 10).unwrap();
        assert!(hit3.is_empty());
        let hit_during = db.search_messages(Some("t_big"), "đang backfill dở dang", 10).unwrap();
        assert_eq!(hit_during.len(), 1);
        let hit_after = db.search_messages(Some("t_big"), "hoàn tất backfill", 10).unwrap();
        assert_eq!(hit_after.len(), 1);
    }

    #[test]
    fn crit_04_query_plans_use_indexes_without_table_scan_and_history_repairs_reactions_on_writer() {
        let dir = TempDir::new("crit04-eqp-and-reactions-repair");
        let db = Db::open(&dir.0).expect("open db");
        db.run_pragma_optimize();

        let plans = db
            .with_read(|conn| {
                let queries = [
                    "EXPLAIN QUERY PLAN SELECT content FROM messages WHERE thread_id = ?1 AND msg_type = 'chat.delete'",
                    "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE msg_id = ?1",
                    "EXPLAIN QUERY PLAN SELECT id FROM messages WHERE cli_msg_id = ?1",
                    "EXPLAIN QUERY PLAN SELECT rowid, action_id FROM reaction_actions WHERE msg_id = ?1",
                    "EXPLAIN QUERY PLAN SELECT rowid, action_id FROM reaction_actions WHERE cli_msg_id = ?1",
                ];
                let mut out = Vec::new();
                for sql in queries {
                    let mut st = conn.prepare(sql).unwrap();
                    let detail: Vec<String> = st
                        .query_map(rusqlite::params!["probe_id"], |r| r.get::<_, String>(3))
                        .unwrap()
                        .flatten()
                        .collect();
                    out.push((sql.to_string(), detail.join(" | ")));
                }
                out
            })
            .unwrap();

        for (sql, plan) in &plans {
            assert!(
                !plan.contains("SCAN messages") && !plan.contains("SCAN reaction_actions"),
                "Truy vấn bị full table scan: {sql} => {plan}"
            );
            assert!(
                plan.contains("SEARCH") && plan.contains("USING"),
                "Truy vấn phải dùng index O(log N): {sql} => {plan}"
            );
        }

        // Reaction đến TRƯỚC khi tin nhắn đồng bộ về DB -> lưu trong sổ cái `reaction_actions`.
        assert!(db.apply_reaction_ids_action(
            "m_early_react",
            "c_early_react",
            "9001",
            "/-heart",
            "u_friend",
            false,
        ));
        // Tin nhắn sync về sau với `reactions = NULL`.
        let sync_rows = vec![SyncMsgRow {
            direction: "them".into(),
            sender: "Bạn".into(),
            sender_uid: "u_friend".into(),
            text: "Tin nhận tim sớm".into(),
            ts: 55_000,
            msg_id: Some("m_early_react".into()),
            cli_msg_id: Some("c_early_react".into()),
            msg_type: "webchat".into(),
            ..Default::default()
        }];
        assert_eq!(db.save_sync_partition_batch("t_react", &sync_rows, None), 1);

        // `history()` chạy trên `read_conn` (`query_only = ON`) nhưng tự gom và ghi sửa `messages.reactions`
        // qua writer `self.lock()` sau khi nhả `read_conn` -> không bị lỗi SQLITE_READONLY!
        let hist = db.history("t_react", None, None, 10).expect("history");
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0]["reactions"]["/-heart"], serde_json::json!(["u_friend"]));

        // Xác nhận cột `messages.reactions` trên đĩa đã thực sự được writer cập nhật bền vững.
        let global_reacts = db
            .filter_messages_global("reactions", "me_uid", "Tôi", 10)
            .expect("filter reactions");
        assert_eq!(global_reacts.len(), 1);
        assert_eq!(global_reacts[0]["msgId"], "m_early_react");
    }

    #[test]
    fn crit_05_hidden_pin_conversations_never_leak_in_global_queries_and_fail_closed_pin_check() {
        let dir = TempDir::new("crit05-hidden-pin-isolation");
        let db = Db::open_for_account(&dir.0, "u_me").expect("open for account");

        // Tạo 1 hội thoại công khai và 1 hội thoại ẩn có khoá PIN.
        db.remember_conversation("t_pub", "Nhóm Công Khai", "", "group");
        db.remember_conversation("t_pin", "Hội Thoại Bí Mật", "", "user");
        db.set_conversation_flags("t_pin", Some(true), None, None, None);
        db.set_conversation_pin("t_pin", Some("2580"));

        assert_eq!(db.is_conversation_hidden("t_pin"), Ok(true));
        assert_eq!(db.is_conversation_hidden("t_pub"), Ok(false));
        assert!(db.verify_conversation_pin_status("t_pin").unwrap().is_some());
        assert!(db.verify_conversation_pin_status("t_pub").unwrap().is_none());

        let mention_json = r#"{"mentions":[{"uid":"u_me","pos":5,"len":4}]}"#;
        for (tid, pfx) in [("t_pub", "pub"), ("t_pin", "pin")] {
            // 1) Tin thu hồi có orig_text (Anti-Recall)
            db.cache_message(
                tid,
                "them",
                "An",
                "Khóa bí mật dự án Alpha",
                1_000,
                Some(&format!("{pfx}_rec")),
                None,
                "webchat",
                "",
            );
            db.recall_messages_by_ids(&[format!("{pfx}_rec")]);

            // 2) Tin ẩn cấp tin nhắn
            db.cache_message(
                tid,
                "them",
                "An",
                "Tin ẩn lẻ",
                2_000,
                Some(&format!("{pfx}_hid")),
                None,
                "webchat",
                "",
            );
            db.set_message_hidden(tid, &format!("{pfx}_hid"), "", 2_000, true)
                .unwrap();

            // 3) Tin tìm kiếm + nhắc tên (cả qua mentions[].uid lẫn @All) + thả tim
            db.cache_message(
                tid,
                "them",
                "An",
                "Tài liệu mật mã học @NgườiDùng",
                3_000,
                Some(&format!("{pfx}_search")),
                None,
                "webchat",
                mention_json,
            );
            db.apply_reaction(&format!("{pfx}_search"), "/-heart", "u2", false);

            // 4) Nhắc việc gắn hội thoại
            let _ = db.todo_insert_local(&format!(" Việc cần làm {pfx}"), 9_000, tid);
        }

        let (recalled_items, recalled_total) = db.list_recalled_messages_page(None, 50);
        assert_eq!(recalled_total, 1, "không được đếm tin thu hồi của hội thoại ẩn PIN");
        assert_eq!(recalled_items.len(), 1);
        assert_eq!(recalled_items[0]["thread_id"], "t_pub");

        let hidden_items = db.list_hidden_or_trashed_messages(50);
        assert_eq!(hidden_items.len(), 1);
        assert_eq!(hidden_items[0]["thread_id"], "t_pub");

        let search_hits = db.search_messages(None, "mật mã học", 50).unwrap();
        assert_eq!(search_hits.len(), 1);
        assert_eq!(search_hits[0]["thread_id"], "t_pub");

        let mention_hits = db.filter_messages_global("mentions", "u_me", "KhácTên", 50).unwrap();
        assert_eq!(mention_hits.len(), 1);
        assert_eq!(mention_hits[0]["thread_id"], "t_pub");

        let react_hits = db.filter_messages_global("reactions", "u_me", "KhácTên", 50).unwrap();
        assert_eq!(react_hits.len(), 1);
        assert_eq!(react_hits[0]["thread_id"], "t_pub");

        // recent_activity_events cũng phải khớp mention theo UID `[MED-05]` và loại sạch `t_pin` `[CRIT-05]`.
        let events = db.recent_activity_events("TênKhôngKhớpText", 50);
        assert!(
            events.iter().all(|e| e["thread_id"] != "t_pin"),
            "recent_activity_events rò rỉ hội thoại khoá PIN: {events:?}"
        );
        assert!(
            events.iter().any(|e| e["kind"] == "activity" && e["thread_id"] == "t_pub"),
            "recent_activity_events phải nhận diện mention qua mentions[].uid"
        );
    }

    #[test]
    fn crit_06_and_med_02_sync_respects_tombstones_preserves_antirecall_and_blocks_late_undo_overwrite() {
        let dir = TempDir::new("crit06-med02-sync-recall-delete");
        let db = Db::open(&dir.0).expect("open db");

        // 1) [MED-02]: Tin gửi lạc quan chỉ có `cli_msg_id` (`msg_id` rỗng/"0"), khi sync về cùng `cli_msg_id`
        //    PHẢI tự bù `msg_id` + `sender_uid` mà không nhân đôi dòng.
        assert!(db.cache_message_with_uid(
            "t1",
            true,
            "",
            "",
            "Tin gửi lạc quan",
            1_000,
            Some("0"),
            Some("cli_opt_1"),
            "webchat",
            "",
        ));
        let backfill_batch = vec![SyncMsgRow {
            direction: "me".into(),
            sender: String::new(),
            sender_uid: "999001".into(),
            text: "Tin gửi lạc quan".into(),
            ts: 1_005,
            msg_id: Some("srv_mid_opt_1".into()),
            cli_msg_id: Some("cli_opt_1".into()),
            msg_type: "webchat".into(),
            ..Default::default()
        }];
        assert_eq!(db.save_sync_partition_batch("t1", &backfill_batch, None), 0);
        let h1 = db.history("t1", None, None, 10).unwrap();
        assert_eq!(h1.len(), 1);
        assert_eq!(h1[0]["msgId"], "srv_mid_opt_1", "phải backfill msg_id từ sync");

        // 2) [CRIT-06]: Tin đã bị `chat.undo` TUYỆT ĐỐI KHÔNG bị gói tin thường > 31 byte đến trễ ghi đè ngược!
        assert!(db.cache_message(
            "t1",
            "them",
            "An",
            "Nội dung gốc dài hơn ba mươi mốt byte trước khi thu hồi",
            2_000,
            Some("m_undo_1"),
            Some("c_undo_1"),
            "webchat",
            "",
        ));
        assert_eq!(db.recall_messages_by_ids(&["m_undo_1".to_string()]), 1);
        assert!(!db.cache_message(
            "t1",
            "them",
            "An",
            "Nội dung gốc dài hơn ba mươi mốt byte đến trễ từ hàng đợi mạng WS",
            2_000,
            Some("m_undo_1"),
            Some("c_undo_1"),
            "webchat",
            "",
        ));
        let h2 = db.history("t1", None, None, 10).unwrap();
        let u1 = h2.iter().find(|r| r["msgId"] == "m_undo_1").unwrap();
        assert_eq!(u1["msg_type"], "chat.undo");
        assert_eq!(u1["text"], "Tin nhắn đã được thu hồi");
        assert!(u1["content"]
            .as_str()
            .unwrap_or("")
            .contains("trước khi thu hồi"));

        // 3) Out-of-order: lệnh `chat.undo` đến TRƯỚC tin gốc -> khi tin gốc > 31B đến trễ, giữ nguyên
        //    `chat.undo` nhưng thu nạp nội dung gốc vào `orig_text` cho Anti-Recall!
        assert!(db.cache_message(
            "t1",
            "them",
            "An",
            "Tin nhắn đã được thu hồi",
            3_000,
            Some("m_undo_first"),
            Some("c_undo_first"),
            "chat.undo",
            r#"{"recalled":true}"#,
        ));
        assert!(!db.cache_message(
            "t1",
            "them",
            "An",
            "Tin gốc bí mật dài hơn 31 byte đến sau gói thu hồi",
            3_000,
            Some("m_undo_first"),
            Some("c_undo_first"),
            "webchat",
            "",
        ));
        let h3 = db.history("t1", None, None, 10).unwrap();
        let u2 = h3.iter().find(|r| r["msgId"] == "m_undo_first").unwrap();
        assert_eq!(u2["msg_type"], "chat.undo");
        assert_eq!(u2["text"], "Tin nhắn đã được thu hồi");
        assert!(u2["content"]
            .as_str()
            .unwrap_or("")
            .contains("đến sau gói thu hồi"));

        // 4) Sync batch: tôn trọng tombstone đã xoá, thực thi `delete_ids`/`chat.delete` không chèn dòng rác,
        //    và bảo toàn `orig_text` Anti-Recall cho cả tin cũ trong DB lẫn tin cùng batch!
        assert!(db.cache_message(
            "t2",
            "them",
            "Bình",
            "Tin đã xoá cục bộ",
            1_000,
            Some("m_tomb"),
            Some("c_tomb"),
            "webchat",
            "",
        ));
        assert_eq!(db.delete_messages_by_ids(&["m_tomb".to_string()]), 1);

        assert!(db.cache_message(
            "t2",
            "them",
            "Bình",
            "Tin sẽ bị sync xoá",
            2_000,
            Some("m_to_del"),
            Some("c_to_del"),
            "webchat",
            "",
        ));
        assert!(db.cache_message(
            "t2",
            "them",
            "Bình",
            "Tin cũ trong DB sẽ bị sync thu hồi",
            3_000,
            Some("m_db_rec"),
            Some("c_db_rec"),
            "webchat",
            "",
        ));
        db.apply_reaction("m_db_rec", "/-heart", "u1", false);

        let batch = vec![
            // Đã có tombstone -> PHẢI bị chặn!
            SyncMsgRow {
                direction: "them".into(),
                sender: "Bình".into(),
                text: "Tin đã xoá cục bộ".into(),
                ts: 1_000,
                msg_id: Some("m_tomb".into()),
                cli_msg_id: Some("c_tomb".into()),
                msg_type: "webchat".into(),
                ..Default::default()
            },
            // Tin mới trong cùng batch bị thu hồi bởi lệnh recall phía dưới -> lưu orig_text!
            SyncMsgRow {
                direction: "them".into(),
                sender: "Bình".into(),
                text: "Tin cùng batch bị thu hồi".into(),
                ts: 4_000,
                msg_id: Some("m_batch_rec".into()),
                cli_msg_id: Some("c_batch_rec".into()),
                msg_type: "webchat".into(),
                ..Default::default()
            },
            // Lệnh thu hồi nhắm tới cả `m_db_rec` và `m_batch_rec`
            SyncMsgRow {
                direction: "them".into(),
                sender: "Bình".into(),
                text: "Tin nhắn đã được thu hồi".into(),
                ts: 4_500,
                msg_id: Some("m_undo_notice".into()),
                msg_type: "chat.undo".into(),
                recall_ids: vec!["m_db_rec".into(), "m_batch_rec".into()],
                ..Default::default()
            },
            // Lệnh xoá từ sync nhắm tới `m_to_del`
            SyncMsgRow {
                direction: "them".into(),
                sender: "Bình".into(),
                text: String::new(),
                ts: 5_000,
                msg_id: Some("m_del_notice".into()),
                msg_type: "chat.delete".into(),
                delete_ids: vec!["m_to_del".into()],
                ..Default::default()
            },
        ];
        db.save_sync_partition_batch("t2", &batch, None);

        let h_t2 = db.history("t2", None, None, 20).unwrap();
        assert_eq!(h_t2.len(), 2, "chỉ còn đúng 2 tin đã thu hồi, không có tin xoá hay notice thừa");
        for item in &h_t2 {
            assert_eq!(item["msg_type"], "chat.undo");
            assert_eq!(item["text"], "Tin nhắn đã được thu hồi");
            assert_eq!(
                item["reactions"],
                serde_json::json!({}),
                "thu hồi phải xoá reactions"
            );
            assert!(
                item["content"].as_str().unwrap_or("").contains("\"orig_text\""),
                "phải bảo toàn orig_text cho Anti-Recall: {item:?}"
            );
        }
        let non_null_reactions: i64 = db
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE thread_id = 't2' AND reactions IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(non_null_reactions, 0, "cột SQLite reactions phải về NULL khi thu hồi");
        assert!(db.is_message_deleted("t2", Some("m_to_del"), None, 2_000));
    }

    #[test]
    fn high_05_and_med_04_sender_uid_survives_name_resolution_and_history_keeps_same_ms_album() {
        let dir = TempDir::new("high05-med04-sender-uid-and-album");
        let db = Db::open(&dir.0).expect("open db");
        let gid_alice = "26TNDJ1ISF3GGC0TDTE7B45Q9QNNP4O0";

        assert!(db.cache_message_with_uid(
            "g_team",
            false,
            gid_alice,
            gid_alice,
            "Chào nhóm nhé",
            1_000,
            Some("m_alice_1"),
            Some("c_alice_1"),
            "webchat",
            "",
        ));

        // 1) Phân giải tên hiển thị -> `sender` đổi sang tên người, nhưng `sender_uid` giữ nguyên ID!
        assert_eq!(
            db.resolve_sender_names(&[(gid_alice.to_string(), "Alice Nguyễn".to_string())]),
            1
        );
        let h1 = db.history("g_team", None, None, 10).unwrap();
        assert_eq!(h1[0]["sender"], "Alice Nguyễn");
        assert_eq!(h1[0]["senderUid"], gid_alice);

        // 2) Di trú `globalId -> uid` số -> `sender_uid` nâng cấp sang UID số, `sender` vẫn là `"Alice Nguyễn"`.
        db.migrate_global_ids(
            &[(
                gid_alice.to_string(),
                "223610310184269999".to_string(),
                "Alice Nguyễn".to_string(),
            )],
            "",
        );
        let h2 = db.history("g_team", None, None, 10).unwrap();
        assert_eq!(h2[0]["sender"], "Alice Nguyễn");
        assert_eq!(h2[0]["senderUid"], "223610310184269999");

        // 3) [MED-04]: Album 4 ảnh cùng mili-giây `ts = 5000` + 2 tin mới hơn `ts = 6000, 7000`.
        //    Khi gọi `history(limit = 4)` cắt trúng mốc `ts = 5000`, DB phải tự kéo đủ cả 4 ảnh anh em
        //    ở `ts = 5000` để trang kế tiếp `before_ts = Some(5000)` không bao giờ làm rơi ảnh album!
        for idx in 1..=4 {
            assert!(db.cache_message_with_uid(
                "g_album",
                false,
                "Alice Nguyễn",
                "223610310184269999",
                "[Ảnh]",
                5_000,
                Some(&format!("alb_{idx}")),
                Some(&format!("calb_{idx}")),
                "chat.photo",
                &format!(r#"{{"href":"https://cdn.zalo/alb_{idx}.jpg"}}"#),
            ));
        }
        for (ts, mid) in [(2_000i64, "older_1"), (6_000, "newer_1"), (7_000, "newer_2")] {
            assert!(db.cache_message("g_album", "me", "", mid, ts, Some(mid), None, "webchat", ""));
        }

        let page1 = db.history("g_album", None, None, 4).unwrap();
        assert_eq!(
            page1.len(),
            6,
            "2 tin mới (7000, 6000) + đủ trọn bộ 4 ảnh cùng mốc ts=5000"
        );
        let oldest_ts = page1[0]["ts"].as_i64().unwrap();
        assert_eq!(oldest_ts, 5_000);
        let page2 = db.history("g_album", Some(oldest_ts), None, 4).unwrap();
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0]["msgId"], "older_1");
    }

    #[test]
    fn high_08_deleted_tombstones_retain_recent_short_ids_above_2000_and_wipe_all_cleans_everything() {
        let dir = TempDir::new("high08-tombstones-and-wipe");
        {
            let db = Db::open(&dir.0).expect("open db");
            // Chèn và xoá 850 tin -> tạo 850 * 3 = 2.550 khoá tombstone (> ngưỡng cũ 2.000).
            // Trước đây sort theo độ dài `b.len().cmp(&a.len())` khiến các `msg_id` ngắn mới nhất bị đuổi!
            let rows: Vec<SyncMsgRow> = (1..=850i64)
                .map(|i| SyncMsgRow {
                    direction: "them".into(),
                    sender: "An".into(),
                    text: format!("Tin {i}"),
                    ts: 1_700_000_000_000 + i * 1000,
                    msg_id: Some(format!("m{i}")),
                    cli_msg_id: Some(format!("c{i}")),
                    msg_type: "webchat".into(),
                    ..Default::default()
                })
                .collect();
            assert_eq!(
                db.save_sync_partition_batch("t_very_long_thread_identifier_12345", &rows, None),
                850
            );
            let del_ids: Vec<String> = (1..=850).map(|i| format!("m{i}")).collect();
            assert_eq!(db.delete_messages_by_ids(&del_ids), 850);
            assert!(db.is_message_deleted(
                "t_very_long_thread_identifier_12345",
                Some("m850"),
                None,
                0
            ));
            assert!(db.is_message_deleted(
                "t_very_long_thread_identifier_12345",
                None,
                Some("c850"),
                0
            ));
        }

        // Mở lại DB và kiểm tra các `msg_id`/`cli_msg_id` ngắn vẫn còn hiệu lực chặn hồi sinh + wipe_all xoá sạch mọi bảng phụ.
        let db2 = Db::open(&dir.0).expect("reopen db");
        assert!(
            db2.is_message_deleted("t_very_long_thread_identifier_12345", Some("m850"), None, 0),
            "tombstone msg_id ngắn gần nhất phải sống sót qua reopen khi > 2000 mục"
        );
        assert!(
            db2.is_message_deleted("t_very_long_thread_identifier_12345", None, Some("c850"), 0),
            "tombstone cli_msg_id ngắn gần nhất phải sống sót qua reopen khi > 2000 mục"
        );

        db2.apply_reaction_ids_action("m_x", "c_x", "act_99", "/-heart", "u1", false);
        db2.upsert_local_file(&LocalFileRow {
            file_key: "fk_1".into(),
            thread_id: "t1".into(),
            msg_id: "m1".into(),
            kind: "image".into(),
            file_name: "a.jpg".into(),
            local_path: "/tmp/nonexistent.jpg".into(),
            size_bytes: 123,
            downloaded_at: 1000,
            last_accessed_at: 1000,
        });
        db2.upsert_msg_status("t1", "u1", 10, 10, 1000);
        db2.upsert_sync_watermark("p1", "t1", 1, 2, true);
        assert!(db2.cache_message("t1", "me", "", "hi", 5000, Some("m_hi"), None, "webchat", ""));
        db2.set_message_hidden("t1", "m_hi", "", 5000, true).unwrap();

        db2.wipe_all().expect("wipe_all");

        assert!(!db2.is_message_deleted(
            "t_very_long_thread_identifier_12345",
            Some("m850"),
            None,
            0
        ));
        assert!(db2.list_local_files().is_empty());
        assert!(db2.list_msg_status("t1").is_empty());
        assert!(db2.get_sync_watermarks().is_empty());
        let leftover: i64 = db2
            .with_read(|conn| {
                let a: i64 = conn
                    .query_row("SELECT COUNT(*) FROM reaction_actions", [], |r| r.get(0))
                    .unwrap();
                let b: i64 = conn
                    .query_row("SELECT COUNT(*) FROM deleted_tombstones", [], |r| r.get(0))
                    .unwrap();
                let c: i64 = conn
                    .query_row("SELECT COUNT(*) FROM messages_fts", [], |r| r.get(0))
                    .unwrap();
                a + b + c
            })
            .unwrap();
        assert_eq!(
            leftover, 0,
            "wipe_all phải dọn sạch reaction_actions, deleted_tombstones và messages_fts"
        );
    }

    #[test]
    fn user_conversation_updates_never_overwrite_group_or_cloud_name() {
        let dir = TempDir::new("guard_group_name");
        let db = Db::open(&dir.0).expect("open");
        db.remember_group(
            "777000111222",
            "Nhóm Cư Dân Phú Đông Premier",
            "https://avt/phudong.jpg",
            52,
        );
        db.remember_conversation("999000111", "Cloud của tôi", "", "cloud");

        // Giả lập va chạm ID số: hồ sơ cá nhân cố cập nhật cùng ID với nhóm hoặc Cloud.
        db.update_existing_user_conversation("777000111222", "User Lạ", "https://avt/stranger.jpg");
        db.confirm_user_conversation("777000111222", "User Lạ 2", "https://avt/stranger2.jpg");
        db.update_existing_user_conversation("999000111", "Tên Giả", "https://avt/fake.jpg");
        db.confirm_user_conversation("999000111", "Tên Giả 2", "https://avt/fake2.jpg");

        let rows = db.conversations();
        let grp = rows.iter().find(|r| r.id == "777000111222").expect("group row");
        assert_eq!(grp.name, "Nhóm Cư Dân Phú Đông Premier");
        assert_eq!(grp.avatar, "https://avt/phudong.jpg");
        assert_eq!(grp.conv_type, "group");

        let cld = rows.iter().find(|r| r.id == "999000111").expect("cloud row");
        assert_eq!(cld.name, "Cloud của tôi");
        assert_eq!(cld.conv_type, "cloud");
    }

    #[test]
    fn sync_dedupe_queries_always_use_msgid_indexes_without_analyze() {
        let dir = TempDir::new("sync_eqp_no_analyze");
        let db = Db::open(&dir.0).expect("open");
        // DB mới tinh (0 dòng, chưa hề chạy ANALYZE / sqlite_stat1 trống) — vẫn phải chọn
        // `idx_messages_msgid_only` và `idx_messages_climid_only`, TUYỆT ĐỐI không quét `thread_id`.
        let plans = db
            .with_read(|conn| {
                let mut out = Vec::new();
                for sql in [
                    "EXPLAIN QUERY PLAN SELECT id, COALESCE(msg_type,''), COALESCE(content,'') FROM messages WHERE msg_id = ?1 AND msg_id IS NOT NULL AND +thread_id = ?2 LIMIT 1",
                    "EXPLAIN QUERY PLAN SELECT id, COALESCE(msg_type,''), COALESCE(content,'') FROM messages WHERE cli_msg_id = ?1 AND cli_msg_id IS NOT NULL AND +thread_id = ?2 LIMIT 1",
                ] {
                    let mut st = conn.prepare(sql).expect("prep");
                    let rows: Vec<String> = st
                        .query_map(rusqlite::params!["12345", "t1"], |r| r.get::<_, String>(3))
                        .expect("map")
                        .flatten()
                        .collect();
                    out.push(rows.join(" | "));
                }
                out
            })
            .expect("plans");
        assert!(
            plans[0].contains("idx_messages_msgid_only") && !plans[0].contains("idx_messages_thread_ts_id"),
            "chk_mid phải dùng idx_messages_msgid_only kể cả khi sqlite_stat1 trống, nhận được: {}",
            plans[0]
        );
        assert!(
            plans[1].contains("idx_messages_climid_only") && !plans[1].contains("idx_messages_thread_ts_id"),
            "chk_cid phải dùng idx_messages_climid_only kể cả khi sqlite_stat1 trống, nhận được: {}",
            plans[1]
        );
    }

    #[test]
    fn pause_and_resume_fts5_for_bulk_sync_reindexes_cleanly() {
        let dir = TempDir::new("bulk_sync_fts_pause");
        let db = Db::open(&dir.0).expect("open");
        assert_eq!(db.setting("fts5_ready_v2").as_deref(), Some("1"));
        db.pause_fts5_for_bulk_sync();
        assert_eq!(db.setting("fts5_ready_v2").as_deref(), Some("0"));
        let batch = vec![SyncMsgRow {
            direction: "in".into(),
            sender: "An".into(),
            sender_uid: "u1".into(),
            text: "Tài liệu dự án ZaNeik tốc độ cao".into(),
            ts: 1_700_000_000_000,
            msg_id: Some("m-fts-1".into()),
            cli_msg_id: Some("c-fts-1".into()),
            msg_type: "webchat".into(),
            content: String::new(),
            recall_ids: Vec::new(),
            delete_ids: Vec::new(),
        }];
        assert_eq!(db.save_sync_partition_batch("t1", &batch, None), 1);
        assert!(db.run_fts5_backfill_step(100).expect("backfill step"));
        assert_eq!(db.setting("fts5_ready_v2").as_deref(), Some("1"));
        let hits = db.search_messages(Some("t1"), "ZaNeik", 10).expect("search");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn backfill_reactions_from_ledger_restores_reactions_arriving_before_sync() {
        let dir = TempDir::new("backfill_reactions_ledger");
        let db = Db::open(&dir.0).expect("open");

        // 1) Queue 610/611 về trước lúc sync ghi tin nhắn -> lưu vào sổ cái `reaction_actions`.
        assert!(db.apply_reaction_ids_action("m-rx-1", "c-rx-1", "9001", "/-heart", "u1", false));
        assert!(db.apply_reaction_ids_action("m-rx-1", "c-rx-1", "9002", "/-heart", "u2", false));
        assert!(db.apply_reaction_ids_action("m-rx-1", "c-rx-1", "9003", "/-strong", "u3", false));

        // 2) Sau đó `transfer-sync-v2` mới ghi tin nhắn với `reactions = NULL`.
        let batch = vec![SyncMsgRow {
            direction: "them".into(),
            sender: "An".into(),
            sender_uid: "u1".into(),
            text: "Tin cũ có 3 cảm xúc".into(),
            ts: 1_700_000_123_000,
            msg_id: Some("m-rx-1".into()),
            cli_msg_id: Some("c-rx-1".into()),
            msg_type: "webchat".into(),
            content: String::new(),
            recall_ids: Vec::new(),
            delete_ids: Vec::new(),
        }];
        assert_eq!(db.save_sync_partition_batch("g1", &batch, None), 1);

        // 3) Hậu kỳ sync gọi backfill -> phải ghép đủ 3 lượt thả cảm xúc vào `messages.reactions`.
        let fixed = db.backfill_reactions_from_ledger();
        assert_eq!(fixed, 1);

        let hist = db.history("g1", None, None, 10).expect("history");
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0]["reactions"]["/-heart"].as_array().unwrap().len(), 2);
        assert_eq!(hist[0]["reactions"]["/-strong"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn batched_sync_watermarks_and_remember_users_persist_in_single_tx() {
        let dir = TempDir::new("sync_batch_helpers");
        let db = Db::open(&dir.0).expect("open");
        db.remember_users_batch(&[
            ("u1".into(), "An".into()),
            ("u2".into(), "Bình".into()),
            ("".into(), "Skip".into()),
        ]);
        let names = db.user_names();
        assert_eq!(names.get("u1").map(String::as_str), Some("An"));
        assert_eq!(names.get("u2").map(String::as_str), Some("Bình"));

        db.upsert_sync_watermarks_batch(&[
            ("oneone/A".into(), "u1".into(), 100, 500, false),
            ("group/B".into(), "g1".into(), 200, 900, true),
        ]);
        db.upsert_sync_watermarks_batch(&[("oneone/A".into(), "".into(), 50, 600, true)]);
        let wms = db.get_sync_watermarks();
        assert_eq!(wms.get("oneone/A"), Some(&(50, 600, true)));
        assert_eq!(wms.get("group/B"), Some(&(200, 900, true)));
    }

    #[test]
    fn fresh_db_sets_maint_and_opt_flags_so_optimize_is_noop() {
        let dir = TempDir::new("fresh_db_flags");
        let db = Db::open(&dir.0).expect("open");
        assert_eq!(db.setting("db_maint_done_v1").as_deref(), Some("1"));
        assert_eq!(db.setting("db_opt_v2").as_deref(), Some("1"));
        // Không chạy lại `optimize_storage_if_needed` (không DROP/CREATE index hay VACUUM) trên DB mới.
        assert!(db.optimize_storage_if_needed().is_none());
    }

    #[test]
    fn bg_read_conn_does_not_block_ui_read_conn() {
        let dir = TempDir::new("bg_read_isolation");
        let db = Db::open(&dir.0).expect("open");
        db.cache_message("t1", "them", "An", "xin chào", 1000, Some("m1"), None, "webchat", "");

        let (tx_hold, rx_hold) = std::sync::mpsc::channel::<()>();
        let (tx_rel, rx_rel) = std::sync::mpsc::channel::<()>();
        let db_bg = db.clone();
        let handle = std::thread::spawn(move || {
            let _ = db_bg.with_bg_read(|conn| {
                let _ = tx_hold.send(());
                let _ = rx_rel.recv_timeout(std::time::Duration::from_secs(3));
                conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get::<_, i64>(0))
                    .unwrap_or(0)
            });
        });
        rx_hold
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("bg_read_conn acquired");

        // Khi `bg_read_conn` đang bị giữ chặt, `with_read` (UI) vẫn phải hoàn tất tức thì (< 500ms).
        let t0 = std::time::Instant::now();
        let hist = db.history("t1", None, None, 10).expect("ui history");
        assert_eq!(hist.len(), 1);
        assert!(
            t0.elapsed() < std::time::Duration::from_millis(500),
            "UI read bị chặn bởi bg_read_conn: {:?}",
            t0.elapsed()
        );

        let _ = tx_rel.send(());
        let _ = handle.join();
    }

    #[test]
    fn unresolved_sender_ids_global_uses_bounded_subquery_and_dedupes() {
        let dir = TempDir::new("unresolved_global_plan");
        let db = Db::open(&dir.0).expect("open");
        for i in 0..5 {
            db.cache_message(
                "g1",
                "them",
                "1234567890",
                "msg",
                1000 + i,
                Some(&format!("m{i}")),
                None,
                "webchat",
                "",
            );
        }
        let ids = db.unresolved_sender_ids(None, 50);
        assert_eq!(ids, vec!["1234567890".to_string()]);

        let plan: String = db
            .with_bg_read(|conn| {
                let mut st = conn
                    .prepare(
                        "EXPLAIN QUERY PLAN
                         SELECT DISTINCT cand FROM (
                             SELECT CASE WHEN sender IS NOT NULL AND sender != '' THEN sender ELSE sender_uid END AS cand
                             FROM messages
                             WHERE direction = 'them'
                               AND ((sender IS NOT NULL AND sender != '') OR sender_uid != '')
                             ORDER BY ts DESC, id DESC LIMIT 4000
                         )",
                    )
                    .unwrap();
                st.query_map([], |r| r.get::<_, String>(3))
                    .unwrap()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap();
        assert!(
            plan.contains("idx_messages_ts"),
            "truy vấn global phải đi qua idx_messages_ts thay vì full scan: {plan}"
        );
    }

    #[test]
    fn save_sync_partition_batch_cancellable_stops_immediately() {
        let dir = TempDir::new("sync_cancel_batch");
        let db = Db::open(&dir.0).expect("open");
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let rows = vec![SyncMsgRow {
            direction: "them".into(),
            sender: "An".into(),
            sender_uid: "u1".into(),
            text: "không được chèn khi đã huỷ".into(),
            ts: 2000,
            msg_id: Some("mc1".into()),
            cli_msg_id: None,
            msg_type: "webchat".into(),
            content: String::new(),
            recall_ids: Vec::new(),
            delete_ids: Vec::new(),
        }];
        let inserted = db.save_sync_partition_batch_cancellable("t1", &rows, None, Some(&cancel));
        assert_eq!(inserted, 0);
        assert_eq!(db.count_messages("t1"), 0);
    }

    #[test]
    fn interrupt_all_and_switch_to_empty_allows_immediate_dir_delete() {
        let dir = TempDir::new("logout_wipe_handles");
        let db = Db::open_for_account(&dir.0, "998877").expect("open account");
        db.cache_message("t1", "me", "Me", "bye", 3000, Some("mb1"), None, "webchat", "");
        db.interrupt_all();
        db.switch_to_empty().expect("switch_to_empty");
        let acct_dir = dir.0.join("accounts").join("998877");
        std::fs::remove_dir_all(&acct_dir).expect("xoá sạch thư mục tài khoản sau khi đóng handle");
        assert!(!acct_dir.exists());
    }

    #[test]
    fn latest_preview_and_sender_batch_matches_legacy_methods() {
        let dir = TempDir::new("merged_preview_sender");
        let db = Db::open(&dir.0).expect("open");
        db.remember_user("111222333", "Lan Anh");
        db.cache_message(
            "g9",
            "them",
            "111222333",
            "chào cả nhóm",
            5000,
            Some("mg9"),
            None,
            "webchat",
            "",
        );
        let names = db.user_names();
        let tids = vec!["g9".to_string()];
        let (previews, senders) = db.latest_preview_and_sender_batch(&tids, &names);
        assert_eq!(previews.get("g9").map(|p| p.1.as_str()), Some("chào cả nhóm"));
        assert_eq!(
            senders.get("g9"),
            Some(&(false, "Lan Anh".to_string()))
        );
    }

    #[test]
    fn threads_with_my_messages_uses_partial_covering_index() {
        let dir = TempDir::new("me_active_thread_idx");
        let db = Db::open(&dir.0).expect("open");
        db.cache_message("t_me", "me", "Me", "hi", 1000, Some("m1"), None, "webchat", "");
        db.cache_message("t_them", "them", "Other", "yo", 1001, Some("m2"), None, "webchat", "");
        let mine = db.threads_with_my_messages();
        assert!(mine.contains("t_me"));
        assert!(!mine.contains("t_them"));

        let plan: Vec<String> = db
            .with_read(|conn| {
                let mut st = conn
                    .prepare(
                        "EXPLAIN QUERY PLAN SELECT DISTINCT thread_id FROM messages WHERE direction = 'me' AND COALESCE(trashed, 0) = 0",
                    )
                    .expect("prepare");
                let rows = st.query_map([], |r| r.get::<_, String>(3)).expect("query");
                rows.flatten().collect()
            })
            .expect("explain");
        assert!(
            plan.iter().any(|line| line.contains("idx_messages_me_active_thread")),
            "truy vấn threads_with_my_messages phải dùng partial covering index idx_messages_me_active_thread, nhận được: {plan:?}"
        );
    }

    #[test]
    fn conversation_type_and_delete_with_threads_return_exact_affected_threads() {
        let dir = TempDir::new("conv_type_and_del_threads");
        let db = Db::open(&dir.0).expect("open");
        db.update_conversation_last("777888999", "group", "hello", "webchat", 1000, "gm1", "gc1");
        assert_eq!(db.conversation_type("777888999").as_deref(), Some("group"));

        db.cache_message("777888999", "me", "Me", "hello", 1000, Some("gm1"), Some("gc1"), "webchat", "");
        let (removed, touched) = db.delete_messages_by_ids_with_threads(&["gm1".to_string()]);
        assert_eq!(removed, 1);
        assert_eq!(touched, vec!["777888999".to_string()]);
    }

    #[test]
    fn delete_messages_by_ids_preserves_trashed_copy_on_server_echo() {
        let dir = TempDir::new("preserve_trashed_on_echo");
        let db = Db::open(&dir.0).expect("open");
        db.cache_message(
            "t_trash",
            "me",
            "Me",
            "tin cần giữ trong thùng rác",
            2000,
            Some("m_keep"),
            Some("c_keep"),
            "webchat",
            "",
        );
        // Người dùng bấm "Xoá chỉ ở phía tôi" -> đánh dấu `trashed = 1` trước khi gọi server.
        let marked = db
            .set_message_trashed("t_trash", "m_keep", "c_keep", 0, true)
            .expect("set_message_trashed");
        assert_eq!(marked, 1);
        assert!(db.history("t_trash", None, None, 50).expect("history").is_empty());

        // Server Zalo đẩy echo `chat.delete` -> `delete_messages_by_ids_with_threads`
        // PHẢI bảo toàn bản sao `trashed = 1` thay vì xoá cứng khỏi SQLite.
        let (removed, touched) = db.delete_messages_by_ids_with_threads(&["m_keep".to_string()]);
        assert_eq!(removed, 0);
        assert_eq!(touched, vec!["t_trash".to_string()]);
        let trash_items = db.list_hidden_or_trashed_messages(50);
        assert!(
            trash_items
                .iter()
                .any(|x| x["msg_id"] == "m_keep" && x["trashed"] == true),
            "bản sao Thùng rác phải còn nguyên sau echo chat.delete"
        );

        // Khôi phục từ Thùng rác đưa tin nhắn trở lại hội thoại gốc.
        let restored = db
            .set_message_trashed("t_trash", "m_keep", "c_keep", 0, false)
            .expect("restore");
        assert_eq!(restored, 1);
        let msgs = db.history("t_trash", None, None, 50).expect("history");
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["text"], "tin cần giữ trong thùng rác");
    }

    #[test]
    fn permanently_delete_handles_zero_id_and_clear_trash_preserves_hidden_messages() {
        let dir = TempDir::new("perm_del_and_clear_trash");
        let db = Db::open(&dir.0).expect("open");

        // Tin chỉ có msg_id="0" -> xoá hẳn bằng fallback (thread_id, ts).
        db.cache_message("t1", "me", "Me", "zero id msg", 5001, Some("0"), None, "webchat", "");
        db.set_message_trashed("t1", "0", "", 5001, true).expect("trash zero id");
        let deleted = db
            .permanently_delete_trashed_message("t1", "0", "", 5001)
            .expect("perm delete zero id");
        assert_eq!(deleted, 1);
        assert!(db.list_hidden_or_trashed_messages(50).is_empty());

        // Tin bình thường trong thùng rác + tin vừa ẩn vừa thùng rác (hidden=1, trashed=1).
        db.cache_message("t1", "me", "Me", "trash only", 6001, Some("m_tr"), None, "webchat", "");
        db.cache_message("t1", "me", "Me", "hidden+trash", 6002, Some("m_ht"), None, "webchat", "");
        db.set_message_trashed("t1", "m_tr", "", 0, true).expect("trash m_tr");
        db.set_message_hidden("t1", "m_ht", "", 0, true).expect("hide m_ht");
        db.set_message_trashed("t1", "m_ht", "", 0, true).expect("trash m_ht");

        // clear_all_trashed_messages chỉ xoá m_tr, KHÔNG xoá m_ht (có hidden=1).
        let cleared = db
            .clear_all_trashed_messages()
            .expect("clear_all_trashed_messages");
        assert_eq!(cleared, 1);
        let remaining = db.list_hidden_or_trashed_messages(50);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0]["msg_id"], "m_ht");
    }

    #[test]
    fn blocked_feed_uids_persists_across_reopen() {
        let dir = TempDir::new("blocked_feed_persist");
        {
            let db = Db::open(&dir.0).expect("open 1");
            assert!(db.blocked_feed_uids().is_empty());
            db.set_feed_blocked("1001", true);
            db.set_feed_blocked("1002", true);
            db.set_feed_blocked("  ", true);
            assert!(db.blocked_feed_uids().contains("1001"));
            assert!(db.blocked_feed_uids().contains("1002"));
            assert_eq!(db.blocked_feed_uids().len(), 2);
            db.set_feed_blocked("1001", false);
        }
        let db2 = Db::open(&dir.0).expect("open 2");
        let loaded = db2.blocked_feed_uids();
        assert!(!loaded.contains("1001"));
        assert!(loaded.contains("1002"));
        assert_eq!(loaded.len(), 1);
    }
