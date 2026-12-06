//! 数据层单元测试：扫描、评分、封面查找、配置序列化、占位图生成。

#[cfg(test)]
mod tests {
    use crate::core::model::{id_for, json_str, Game, JsonValue, Store};
    use crate::core::scan::{find_cover, placeholder_image, scan_root};
    use std::path::PathBuf;

    fn tmpdir(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("gamelib_test_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    fn touch(path: &PathBuf, content: &str) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn test_scan_finds_exe() {
        let d = tmpdir("exe");
        touch(&d.join("MyGame/game.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1, "应识别出 1 个游戏");
        assert_eq!(games[0].name, "MyGame");
        assert!(games[0].exe.ends_with("game.exe"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_scan_excludes_uninstaller() {
        let d = tmpdir("uninst");
        touch(&d.join("Game/unins000.exe"), "x");
        touch(&d.join("Game/uninstall.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 0, "卸载器不应被识别为游戏");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_scan_excludes_self() {
        let d = tmpdir("self");
        touch(&d.join("游戏库.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 0, "程序自身不应被识别为游戏");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_scan_picks_best_exe() {
        let d = tmpdir("best");
        touch(&d.join("Game/uninstall.exe"), "x");
        touch(&d.join("Game/Launcher.exe"), "x");
        touch(&d.join("Game/Game_x64.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert!(
            games[0].exe.ends_with("Game_x64.exe"),
            "应选中得分最高的 Game_x64.exe，实际 {:?}",
            games[0].exe
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_scan_bat_launcher() {
        let d = tmpdir("bat");
        touch(&d.join("Game/start.bat"), "@echo off");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert!(games[0].exe.ends_with("start.bat"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_scan_rom() {
        let d = tmpdir("rom");
        touch(&d.join("Retro/game.sfc"), "rom");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "game");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_scan_skips_noise_dirs() {
        let d = tmpdir("skip");
        touch(&d.join("Game/game.exe"), "x");
        touch(&d.join("Game/node_modules/pkg/index.js"), "x");
        touch(&d.join("Game/__pycache__/a.py"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1, "噪音目录不应产生额外条目");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_find_cover_prefers_cover() {
        let d = tmpdir("cover");
        touch(&d.join("cover.jpg"), "x");
        touch(&d.join("screenshot1.png"), "x");
        touch(&d.join("logo.png"), "x");
        let c = find_cover(&d).unwrap();
        assert!(c.ends_with("cover.jpg"), "应选中 cover.jpg，实际 {:?}", c);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_find_cover_ignores_logo() {
        let d = tmpdir("logo");
        touch(&d.join("logo.png"), "x");
        assert!(find_cover(&d).is_none(), "logo 不应作为封面");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_json_escape() {
        assert_eq!(json_str("a\"b"), "\"a\\\"b\"");
        assert_eq!(json_str("a\\b"), "\"a\\\\b\"");
        assert_eq!(json_str("中文"), "\"中文\"");
    }

    #[test]
    fn test_json_roundtrip() {
        let src = r#"{"view":"all","games":[{"id":"a1","name":"游戏 \"X\"","plays":3,"favorite":true,"exe":"D:\\g.exe"}]}"#;
        let v = JsonValue::parse(src).unwrap();
        assert_eq!(v.get("view").unwrap().as_str().unwrap(), "all");
        let games = match v.get("games").unwrap() {
            JsonValue::Array(a) => a.clone(),
            _ => panic!("games 应为数组"),
        };
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].get("name").unwrap().as_str().unwrap(), "游戏 \"X\"");
        assert_eq!(games[0].get("plays").unwrap().as_num().unwrap(), 3.0);
        assert!(games[0].get("favorite").unwrap().as_bool().unwrap());
    }

    #[test]
    fn test_json_parse_invalid() {
        assert!(JsonValue::parse("{not json").is_none());
        assert!(JsonValue::parse("").is_none());
    }

    #[test]
    fn test_clean_path_truncates_nul() {
        let mut dirty: Vec<u16> = "C:\\Users\\Lenovo".encode_utf16().collect();
        dirty.extend([0u16, 0u16, 0u16]);
        let s = String::from_utf16_lossy(&dirty);
        let clean = crate::core::model::clean_path(&s);
        assert_eq!(clean, "C:\\Users\\Lenovo");
        assert!(!clean.contains('\u{0}'));
    }

    #[test]
    fn test_win_path_uses_backslash() {
        let p = PathBuf::from(r"D://游戏列表//测试");
        let s = crate::core::model::win_path(&p);
        assert!(
            s.contains('\\'),
            "Windows 路径应使用反斜杠，实际 {:?}",
            s
        );
        assert!(!s.contains('/'), "不应包含正斜杠，实际 {:?}", s);
        assert!(
            !s.contains("\\\\"),
            "不应有连续反斜杠，实际 {:?}",
            s
        );
        assert_eq!(s, r"D:\游戏列表\测试");
    }

    #[test]
    fn test_config_roundtrip_preserves_path() {
        // 纯内存往返验证，不写磁盘（避免污染真实配置）
        let original = "D:////游戏列表////测试游戏库";
        let encoded = json_str(original);
        let decoded = JsonValue::parse(&encoded).unwrap();
        assert_eq!(decoded.as_str().unwrap(), original);
        // win_path 反斜杠化后仍能往返
        let p = PathBuf::from(original);
        let win = crate::core::model::win_path(&p);
        let encoded2 = json_str(&win);
        let decoded2 = JsonValue::parse(&encoded2).unwrap();
        assert_eq!(decoded2.as_str().unwrap(), win);
        assert!(!decoded2.as_str().unwrap().contains('/'));
    }

    #[test]
    fn test_id_stable() {
        let a = id_for(&PathBuf::from(r"D:\Games\Cyberpunk\cyberpunk.exe"));
        let b = id_for(&PathBuf::from(r"D:\Games\Cyberpunk\cyberpunk.exe"));
        let c = id_for(&PathBuf::from(r"D:\Games\Other\other.exe"));
        assert_eq!(a, b, "相同路径应产生相同 ID");
        assert_ne!(a, c, "不同路径应产生不同 ID");
    }

    #[test]
    fn test_placeholder_deterministic() {
        let a = placeholder_image("测试", 16, 16);
        let b = placeholder_image("测试", 16, 16);
        let c = placeholder_image("别的", 16, 16);
        assert_eq!(a, b, "同名应产生相同占位图");
        assert_ne!(a, c, "不同名应产生不同占位图");
        assert_eq!(a.len(), 16 * 16 * 4);
        assert_eq!(a[3], 255, "应为不透明像素");
    }

    #[test]
    fn test_store_save_load() {
        let d = tmpdir("store");
        let mut store = Store::default();
        store.roots.push(d.clone());
        let mut g = Game::new(d.join("Game/game.exe"));
        g.favorite = true;
        g.plays = 7;
        g.last_played = 12345;
        store.games.insert(g.id.clone(), g.clone());
        store.save().unwrap();

        let loaded = Store::load();
        assert_eq!(loaded.roots.len(), 1);
        let back = loaded.games.get(&g.id).unwrap();
        assert!(back.favorite);
        assert_eq!(back.plays, 7);
        assert_eq!(back.last_played, 12345);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_filter_views() {
        let d = tmpdir("filter");
        let mut store = Store::default();
        let mut a = Game::new(d.join("A/a.exe"));
        let mut b = Game::new(d.join("B/b.exe"));
        a.favorite = true;
        a.plays = 5;
        a.last_played = 999;
        b.plays = 1;
        store.games.insert(a.id.clone(), a);
        store.games.insert(b.id.clone(), b);

        let all: Vec<_> = store.games.values().collect();
        assert_eq!(all.len(), 2);

        let fav: Vec<_> = store.games.values().filter(|g| g.favorite).collect();
        assert_eq!(fav.len(), 1);

        let recent: Vec<_> = store.games.values().filter(|g| g.last_played > 0).collect();
        assert_eq!(recent.len(), 1);
        std::fs::remove_dir_all(&d).ok();
    }
}
