//! 数据层单元测试：精准扫描、封面筛选、持久化忽略、重扫合并、占位图生成。

#[cfg(test)]
mod tests {
    use crate::core::model::{
        backup_file_once, id_for, json_str, merge_scan_result, normalize_exe_path, Game, JsonValue,
        Store,
    };
    use crate::core::scan::{
        find_cover, placeholder_image, scan_all_with_ignore, scan_root,
    };
    use std::path::{Path, PathBuf};

    fn tmpdir(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("gamelib_test_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    fn touch(path: &Path, content: &str) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    /// 用 image crate 生成真实 PNG（不用文本假图片）
    fn png(path: &Path, w: u32, h: u32) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        image::RgbImage::new(w, h).save(path).unwrap();
    }

    // -----------------------------------------------------------------------
    // 基础扫描
    // -----------------------------------------------------------------------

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
    fn test_scan_plain_standalone_game() {
        let d = tmpdir("standalone");
        touch(&d.join("MyGame/MyGame.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1, "普通独立游戏不应漏识别");
        assert_eq!(games[0].name, "MyGame");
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
    fn test_scan_bat_launcher_fallback() {
        let d = tmpdir("bat");
        touch(&d.join("Game/start.bat"), "@echo off");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert!(games[0].exe.ends_with("start.bat"));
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
    fn test_scan_sibling_games() {
        let d = tmpdir("siblings");
        touch(&d.join("A/A.exe"), "x");
        touch(&d.join("B/B.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 2, "同级游戏都应扫描到");
        std::fs::remove_dir_all(&d).ok();
    }

    // -----------------------------------------------------------------------
    // 引擎结构
    // -----------------------------------------------------------------------

    #[test]
    fn test_unity_picks_main_not_crashhandler() {
        let d = tmpdir("unity");
        touch(&d.join("MyGame/MyGame.exe"), "x");
        touch(&d.join("MyGame/MyGame_Data/level0"), "x");
        touch(&d.join("MyGame/UnityCrashHandler64.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1, "Unity 主程序与 CrashHandler 只应选主程序");
        assert!(games[0].exe.ends_with("MyGame.exe"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_rpg_maker_recognized() {
        let d = tmpdir("rpgm");
        touch(&d.join("RPG/Game.exe"), "x");
        touch(&d.join("RPG/www/index.html"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert!(games[0].exe.ends_with("Game.exe"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_renpy_recognized() {
        let d = tmpdir("renpy");
        touch(&d.join("Novel/Novel.exe"), "x");
        touch(&d.join("Novel/renpy/lib.py"), "x");
        touch(&d.join("Novel/game/script.rpyc"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert!(games[0].exe.ends_with("Novel.exe"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_kirikiri_recognized() {
        let d = tmpdir("kirikiri");
        touch(&d.join("Visual/Game.exe"), "x");
        touch(&d.join("Visual/data.xp3"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert!(games[0].exe.ends_with("Game.exe"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_wolf_recognized() {
        let d = tmpdir("wolf");
        touch(&d.join("Wolf/Game.exe"), "x");
        touch(&d.join("Wolf/Data/scene.wolf"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert!(games[0].exe.ends_with("Game.exe"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_binaries_win64_uses_game_root() {
        let d = tmpdir("unreal");
        touch(&d.join("MyGame/Binaries/Win64/MyGame.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "MyGame", "显示名应取游戏根而不是 Win64");
        assert!(games[0].dir.ends_with("MyGame"));
        std::fs::remove_dir_all(&d).ok();
    }

    // -----------------------------------------------------------------------
    // 强排除与路径排除
    // -----------------------------------------------------------------------

    #[test]
    fn test_tools_and_noise_produce_zero() {
        let d = tmpdir("tools");
        touch(&d.join("MTool/Use me to open the Tool.bat"), "x");
        touch(&d.join("Tool/chromedriver.exe"), "x");
        touch(&d.join("loaders/editbin.exe"), "x");
        touch(&d.join("论坛.url"), "[InternetShortcut]");
        touch(&d.join("WinRAR_setup.exe"), "x");
        touch(&d.join("savedata/nukitashi2_save.bin"), "x");
        let games = scan_root(&d, 4);
        assert!(games.is_empty(), "工具/安装器/快捷方式/存档均不应入库");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_real_game_with_trainer_and_backup_keeps_only_game() {
        let d = tmpdir("trainer");
        touch(&d.join("Game/Game.exe"), "x");
        touch(&d.join("Game/修改器/thornsin_cheat.exe"), "x");
        touch(&d.join("Game/原版备份/Game.exe"), "x");
        touch(&d.join("Game/全存档/save.bin"), "x");
        let games = scan_root(&d, 4);
        assert_eq!(games.len(), 1, "真实游戏存在时只保留真实游戏");
        assert_eq!(games[0].dir, d.join("Game"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_no_recursion_into_game_internal_dirs() {
        let d = tmpdir("norecurse");
        touch(&d.join("Game/Game.exe"), "x");
        touch(&d.join("Game/Tool/helper.exe"), "x");
        touch(&d.join("Game/saves/save.exe"), "x");
        let games = scan_root(&d, 4);
        assert_eq!(games.len(), 1, "找到游戏后不应继续递归内部目录");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_rom_cue_bin_and_sfc() {
        let d = tmpdir("rom");
        touch(&d.join("Retro/Disc.cue"), "cue");
        touch(&d.join("Retro/Disc.bin"), "bin");
        touch(&d.join("Retro/save.bin"), "bin");
        touch(&d.join("Retro/level.sfc"), "rom");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 2, "cue+bin 只应生成一个 ROM，sfc 正常，存档 bin 不出现");
        assert!(games.iter().any(|g| g.exe.ends_with("Disc.bin")));
        assert!(games.iter().any(|g| g.exe.ends_with("level.sfc")));
        assert!(!games.iter().any(|g| g.exe.ends_with("save.bin")));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_lone_bin_is_not_rom() {
        let d = tmpdir("bin");
        touch(&d.join("Retro/data.bin"), "x");
        let games = scan_root(&d, 3);
        assert!(games.is_empty(), "没有同名 cue 的 bin 不应入库");
        std::fs::remove_dir_all(&d).ok();
    }

    // -----------------------------------------------------------------------
    // 封面
    // -----------------------------------------------------------------------

    #[test]
    fn test_find_cover_prefers_portrait_cover() {
        let d = tmpdir("cover");
        png(&d.join("cover.png"), 600, 900);
        png(&d.join("STAFF.png"), 1200, 1800);
        png(&d.join("logo.png"), 600, 900);
        png(&d.join("screenshot.png"), 1920, 1080);
        let c = find_cover(&d).unwrap();
        assert!(c.ends_with("cover.png"), "竖版 cover 应优先，实际 {:?}", c);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_find_cover_ignores_logo() {
        let d = tmpdir("logo");
        png(&d.join("logo.png"), 600, 900);
        assert!(find_cover(&d).is_none(), "logo 不应作为封面");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_find_cover_does_not_recurse_resource_dirs() {
        let d = tmpdir("deepcover");
        png(&d.join("images/cover.png"), 600, 900);
        assert!(find_cover(&d).is_none(), "不应递归游戏资源目录找封面");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_find_cover_in_cover_subdir() {
        let d = tmpdir("subcover");
        png(&d.join("cover/boxart.png"), 600, 900);
        let c = find_cover(&d).unwrap();
        assert!(c.ends_with("boxart.png"));
        std::fs::remove_dir_all(&d).ok();
    }

    // -----------------------------------------------------------------------
    // 持久化 / 忽略 / 重扫
    // -----------------------------------------------------------------------

    #[test]
    fn test_ignore_survives_rescan() {
        let d = tmpdir("ignore");
        touch(&d.join("Game/game.exe"), "x");
        let found = scan_root(&d, 3);
        assert_eq!(found.len(), 1);
        let mut store = Store::default();
        store.roots.push(d.clone());
        let id = found[0].id.clone();
        store.games.insert(id.clone(), found[0].clone());

        store.ignore_game(&id);
        assert!(store.games.is_empty());
        assert_eq!(store.ignored.len(), 1);
        let keys = store.ignored_keys();
        let again = scan_all_with_ignore(&[d.clone()], &keys);
        assert!(again.is_empty(), "移除后重扫不应回来");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_old_json_without_ignored_still_loads() {
        let old = r#"{"view":"all","theme":"dark","layout":"grid","roots":["D:\\Games"],"games":[]}"#;
        let s = Store::from_json(old);
        assert!(s.ignored.is_empty());
        assert_eq!(s.theme, "dark");
        assert_eq!(s.roots.len(), 1);

        let with_ignored = r#"{"ignored":["D:\\Games\\Tool\\a.exe"],"games":[]}"#;
        let s2 = Store::from_json(with_ignored);
        assert_eq!(s2.ignored.len(), 1);
    }

    #[test]
    fn test_merge_preserves_user_data_and_cleans_stale() {
        let d = tmpdir("merge");
        touch(&d.join("Game/game.exe"), "x");
        let found = scan_root(&d, 3);
        let id = found[0].id.clone();

        let mut store = Store::default();
        store.roots.push(d.clone());
        store.games.insert(id.clone(), found[0].clone());
        {
            let g = store.games.get_mut(&id).unwrap();
            g.name = "我的游戏".into();
            g.favorite = true;
            g.plays = 9;
            g.last_played = 123;
            g.play_seconds = 456;
            g.custom_cover = Some(PathBuf::from("custom.png"));
        }
        let mut bogus = Game::new(d.join("Tool/chromedriver.exe"));
        bogus.root = d.clone();
        store.games.insert(bogus.id.clone(), bogus);

        let mut rescanned = found.clone();
        rescanned[0].cover = Some(PathBuf::from("auto.png"));
        let result = merge_scan_result(&mut store, rescanned, false);

        assert_eq!(result.removed, 1, "旧误报应被清理");
        assert_eq!(store.games.len(), 1);
        let g = &store.games[&id];
        assert_eq!(g.name, "我的游戏");
        assert!(g.favorite);
        assert_eq!(g.plays, 9);
        assert_eq!(g.last_played, 123);
        assert_eq!(g.play_seconds, 456);
        assert_eq!(g.custom_cover, Some(PathBuf::from("custom.png")), "自定义封面不应被覆盖");
        assert_eq!(g.cover, Some(PathBuf::from("auto.png")), "自动封面可更新");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_backup_once() {
        let d = tmpdir("backup");
        let cfg = d.join(".gamelibrary.json");
        let bak = d.join(".gamelibrary.json.bak");
        touch(&cfg, "{}");
        assert!(backup_file_once(&cfg, &bak).unwrap());
        assert!(bak.exists());
        std::fs::write(&cfg, "{\"changed\":true}").unwrap();
        assert!(!backup_file_once(&cfg, &bak).unwrap(), "已备份过不应覆盖");
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), "{}");
        std::fs::remove_dir_all(&d).ok();
    }

    // -----------------------------------------------------------------------
    // JSON / 工具函数
    // -----------------------------------------------------------------------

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
        assert!(s.contains('\\'), "Windows 路径应使用反斜杠，实际 {:?}", s);
        assert!(!s.contains('/'), "不应包含正斜杠，实际 {:?}", s);
        assert!(!s.contains("\\\\"), "不应有连续反斜杠，实际 {:?}", s);
        assert_eq!(s, r"D:\游戏列表\测试");
    }

    #[test]
    fn test_config_roundtrip_preserves_path() {
        let original = "D:////游戏列表////测试游戏库";
        let encoded = json_str(original);
        let decoded = JsonValue::parse(&encoded).unwrap();
        assert_eq!(decoded.as_str().unwrap(), original);
        let p = PathBuf::from(original);
        let win = crate::core::model::win_path(&p);
        let encoded2 = json_str(&win);
        let decoded2 = JsonValue::parse(&encoded2).unwrap();
        assert_eq!(decoded2.as_str().unwrap(), win);
        assert!(!decoded2.as_str().unwrap().contains('/'));
    }

    #[test]
    fn test_normalize_exe_path() {
        let a = normalize_exe_path(Path::new(r"D://Games//My Game//Game.EXE"));
        let b = normalize_exe_path(Path::new(r"D:\Games\My Game\game.exe"));
        assert_eq!(a, b);
        assert!(!a.contains('/'));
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
    fn test_embedded_icon_loadable() {
        // 验证 build.rs 生成的 .rsrc 能被 Win32 正常加载（无外部 ICO 依赖）
        use windows::Win32::Foundation::HINSTANCE;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::LoadIconW;
        use windows::core::PCWSTR;
        unsafe {
            let module = GetModuleHandleW(None).unwrap();
            let icon = LoadIconW(HINSTANCE(module.0), PCWSTR(1usize as *const u16));
            assert!(icon.is_ok(), "内嵌图标资源应可被 LoadIconW 加载");
        }
    }

    #[test]
    fn test_game_name_with_sensitive_substring_not_excluded() {
        // 正常游戏名含 tool / patch / save / help 等敏感子串时不应被误排除
        let d = tmpdir("sensitive");
        touch(&d.join("TheToolbox/TheToolbox.exe"), "x");
        touch(&d.join("SaveTheWorld/SaveTheWorld.exe"), "x");
        touch(&d.join("Patchman/Patchman.exe"), "x");
        touch(&d.join("HelpMe/HelpMe.exe"), "x");
        let games = scan_root(&d, 3);
        let names: Vec<&str> = games.iter().map(|g| g.name.as_str()).collect();
        assert!(names.contains(&"TheToolbox"), "含 tool 的正常游戏不应被排除，实际 {:?}", names);
        assert!(names.contains(&"SaveTheWorld"), "含 save 的正常游戏不应被排除，实际 {:?}", names);
        assert!(names.contains(&"Patchman"), "含 patch 的正常游戏不应被排除，实际 {:?}", names);
        assert!(names.contains(&"HelpMe"), "含 help 的正常游戏不应被排除，实际 {:?}", names);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_corrupt_cover_does_not_panic() {
        // 损坏/无法解码的图片不应导致 panic，应被安全跳过
        let d = tmpdir("corrupt");
        // 写入一个不是合法图片的文件，但扩展名是 .png
        std::fs::write(d.join("cover.png"), b"not a real png at all").unwrap();
        // 再放一个合法封面确认仍能选中
        png(&d.join("folder.jpg"), 600, 900);
        let c = find_cover(&d);
        assert!(c.is_some(), "存在合法封面时应能选中");
        assert!(c.unwrap().ends_with("folder.jpg"), "应跳过损坏图片选中合法封面");
        // 纯损坏场景：只有损坏图片，应返回 None 而非 panic
        let d2 = tmpdir("corrupt2");
        std::fs::write(d2.join("cover.png"), b"garbage").unwrap();
        assert!(find_cover(&d2).is_none(), "只有损坏图片时应返回 None 而非 panic");
        std::fs::remove_dir_all(&d).ok();
        std::fs::remove_dir_all(&d2).ok();
    }

    #[test]
    fn test_ignored_old_config_migration_and_normalize() {
        // 旧配置无 ignored 字段：读取后 ignored 为空
        let old = r#"{"view":"all","theme":"light","roots":["D:\\Games"],"games":[{"id":"a","name":"x","exe":"D:\\Games\\g.exe","favorite":false,"plays":0,"lastPlayed":0,"playSeconds":0}]}"#;
        let s = Store::from_json(old);
        assert!(s.ignored.is_empty(), "旧配置 ignored 应为空");
        assert_eq!(s.games.len(), 1, "旧配置游戏应正常读入");
        assert_eq!(s.games.values().next().unwrap().name, "x");

        // ignored 路径规范化：大小写、正反斜杠、尾部反斜杠应归一
        let a = normalize_exe_path(Path::new(r"D:\\Games\\Tool\\A.EXE"));
        let b = normalize_exe_path(Path::new(r"d:/games/tool/a.exe"));
        assert_eq!(a, b, "ignored 路径应规范化一致");
        // is_ignored 应基于规范化比较
        let mut st = Store::default();
        st.ignored.push(PathBuf::from(r"D:\\Games\\Tool\\A.EXE"));
        assert!(st.is_ignored(Path::new(r"d:/games/tool/a.exe")), "is_ignored 应忽略大小写与分隔符差异");
    }

    #[test]
    fn test_merge_preserves_games_with_user_data() {
        // 重扫时"本次未扫到但有用户数据"的游戏不应被清理
        let d = tmpdir("userdata");
        let mut store = Store::default();
        store.roots.push(d.clone());

        let mut fav = Game::new(d.join("A/fav.exe"));
        fav.root = d.clone();
        fav.favorite = true;
        let mut played = Game::new(d.join("B/played.exe"));
        played.root = d.clone();
        played.plays = 3;
        played.play_seconds = 600;
        let mut custom = Game::new(d.join("C/custom.exe"));
        custom.root = d.clone();
        custom.custom_cover = Some(PathBuf::from("x.png"));
        let mut renamed = Game::new(d.join("D/renamed.exe"));
        renamed.root = d.clone();
        renamed.name = "我改的名字".into();
        let mut pure = Game::new(d.join("E/pure.exe"));
        pure.root = d.clone(); // 无任何用户数据

        for g in [&fav, &played, &custom, &renamed, &pure] {
            store.games.insert(g.id.clone(), g.clone());
        }

        // found 为空：本次什么都没扫到
        let result = merge_scan_result(&mut store, vec![], false);
        assert_eq!(result.removed, 1, "只应清理纯自动条目");
        assert!(store.games.contains_key(&fav.id), "收藏应保留");
        assert!(store.games.contains_key(&played.id), "游玩记录应保留");
        assert!(store.games.contains_key(&custom.id), "自定义封面应保留");
        assert!(store.games.contains_key(&renamed.id), "改名应保留");
        assert!(!store.games.contains_key(&pure.id), "纯自动条目应清理");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_add_and_remove_root() {
        // 规范化路径阻止重复添加
        let mut store = Store::default();
        assert!(store.add_root(PathBuf::from(r"D:\\Games\\My Games")));
        assert!(!store.add_root(PathBuf::from(r"d:/games/my games")), "同一目录不应重复添加");
        assert_eq!(store.roots.len(), 1);

        // 删除目录时移除其下游戏，但不碰其它目录的游戏
        let root = PathBuf::from(r"D:\\Games\\My Games");
        let mut g1 = Game::new(root.join("A/a.exe"));
        g1.root = root.clone();
        let mut g2 = Game::new(PathBuf::from(r"D:\\Games\\Other\\b.exe"));
        g2.root = PathBuf::from(r"D:\\Games\\Other");
        store.games.insert(g1.id.clone(), g1);
        store.games.insert(g2.id.clone(), g2);
        let removed = store.remove_root(0);
        assert_eq!(removed, 1, "应移除该目录下的 1 个游戏");
        assert!(store.roots.is_empty(), "目录应被移除");
        assert_eq!(store.games.len(), 1, "其它目录的游戏不受影响");
    }

    #[test]
    fn test_add_play_seconds() {
        let mut store = Store::default();
        let g = Game::new(PathBuf::from(r"D:\\Games\\G\\g.exe"));
        let id = g.id.clone();
        store.games.insert(id.clone(), g);
        assert!(store.add_play_seconds(&id, 120));
        assert!(store.add_play_seconds(&id, 60));
        assert_eq!(store.games[&id].play_seconds, 180, "时长应累加");
        assert!(store.games[&id].last_played > 0);
        assert!(!store.add_play_seconds("不存在的ID", 10));
    }

    #[test]
    fn test_binaries_beats_root_launcher() {
        // Unreal 布局：根目录有 launcher，_binaries/Win64 有真正主程序，应选中后者
        let d = tmpdir("binlauncher");
        touch(&d.join("MyGame/Launcher.exe"), "x");
        touch(&d.join("MyGame/Binaries/Win64/MyGame-Win64-Shipping.exe"), "x");
        let games = scan_root(&d, 3);
        assert_eq!(games.len(), 1, "应只识别 1 个游戏");
        assert!(
            games[0].exe.ends_with("MyGame-Win64-Shipping.exe"),
            "应选中 Binaries/Win64 的真实主程序而非根目录 launcher，实际 {:?}",
            games[0].exe
        );
        assert_eq!(games[0].name, "MyGame", "显示名应取游戏根");
        std::fs::remove_dir_all(&d).ok();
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
        store.ignored.push(PathBuf::from(r"D:\Trash\tool.exe"));
        store.save().unwrap();

        let loaded = Store::load();
        assert_eq!(loaded.roots.len(), 1);
        let back = loaded.games.get(&g.id).unwrap();
        assert!(back.favorite);
        assert_eq!(back.plays, 7);
        assert_eq!(back.last_played, 12345);
        assert_eq!(loaded.ignored.len(), 1);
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

    #[test]
    fn test_trash_restore_delete_forever() {
        let d = tmpdir("trash_flow");
        let exe = d.join("Game/game.exe");
        let mut g = Game::new(exe.clone());
        g.favorite = true;
        g.plays = 3;
        g.play_seconds = 120;
        let id = g.id.clone();
        let mut store = Store::default();
        store.games.insert(id.clone(), g);

        // 移入回收站：用户数据不丢，重扫不会复活
        assert!(store.trash_game(&id));
        assert!(store.games.is_empty());
        assert_eq!(store.trash.len(), 1);
        assert!(store.is_ignored(&exe));
        assert!(store.trash[&id].deleted_at > 0);
        assert_eq!(store.trash[&id].plays, 3);
        assert!(store.trash[&id].favorite);

        // 还原：忽略标记清掉，数据原样回来
        assert!(store.restore_game(&id));
        assert!(store.trash.is_empty());
        assert_eq!(store.games.len(), 1);
        assert!(!store.is_ignored(&exe));
        assert_eq!(store.games[&id].deleted_at, 0);
        assert_eq!(store.games[&id].play_seconds, 120);

        // 彻底删除：只删库记录，仍保持忽略
        assert!(store.trash_game(&id));
        assert!(store.delete_forever(&id));
        assert!(store.trash.is_empty());
        assert!(store.games.is_empty());
        assert!(store.is_ignored(&exe));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn test_old_json_without_trash_still_loads() {
        let old = r#"{"view":"all","theme":"dark","layout":"grid","roots":["D:\\Games"],"ignored":[],"games":[]}"#;
        let s = Store::from_json(old);
        assert!(s.trash.is_empty(), "旧配置没有 trash 字段应照常加载");
    }

    #[test]
    fn test_trash_json_round_trip() {
        let text = r#"{"roots":[],"ignored":[],"trash":[{"id":"abc123","name":"旧游戏","exe":"D:\\Games\\old.exe","root":"D:\\Games","deletedAt":12345,"plays":4,"favorite":true}],"games":[]}"#;
        let s = Store::from_json(text);
        assert_eq!(s.trash.len(), 1);
        let g = &s.trash["abc123"];
        assert_eq!(g.deleted_at, 12345);
        assert_eq!(g.plays, 4);
        assert!(g.favorite);

        let json = s.to_json();
        assert!(json.contains("\"trash\": ["), "写出的 JSON 应包含回收站数组");
        assert!(json.contains("\"deletedAt\": 12345"));
        let back = Store::from_json(&json);
        assert_eq!(back.trash.len(), 1);
        assert_eq!(back.trash["abc123"].name, "旧游戏");
    }

    #[test]
    fn test_remove_root_moves_games_to_trash() {
        let root = PathBuf::from(r"D:\Games\My Games");
        let mut store = Store::default();
        assert!(store.add_root(root.clone()));
        let mut g = Game::new(root.join("A/a.exe"));
        g.root = root.clone();
        g.favorite = true;
        let id = g.id.clone();
        store.games.insert(id.clone(), g);

        let moved = store.remove_root(0);
        assert_eq!(moved, 1);
        assert!(store.roots.is_empty());
        assert!(store.games.is_empty());
        assert_eq!(store.trash.len(), 1, "删目录时游戏应进回收站而不是直接消失");
        assert!(store.is_ignored(&root.join("A/a.exe")));

        assert!(store.restore_game(&id));
        assert_eq!(store.games.len(), 1, "从回收站还原后游戏应回到库里");
    }
}
