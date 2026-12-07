# 游戏库 · GameLib

用 **Rust + Direct2D** 写的 Windows 本地游戏库。扫描硬盘上的游戏目录，以封面墙的方式浏览、搜索和启动游戏，顺便记录你玩了多久。

不依赖 Electron、WebView、C++ 运行时：一个 956 KB 的 exe 就是全部程序。

---

## 特点

- **体积小**：单 exe 约 956 KB，内存占用低，双击即用，不弹控制台窗
- **原生渲染**：Direct2D + DirectWrite 亚像素排版，支持任意 DPI 缩放
- **认引擎**：按 Unity / Unreal / RPG Maker / Ren'Py / Kirikiri / Wolf 的目录特征识别游戏根，再挑主程序；不会把 `UnityCrashHandler`、安装器、运行库当游戏，也不会钻进已识别游戏的内部子目录重复收录
- **多格式支持**：`exe / bat / cmd / lnk / jar / url`，以及模拟器 ROM（`nes / sfc / gba / nds / iso / wbfs / pbp` 等）；`.bin` 存档不会被误当 ROM
- **游玩时长**：启动时接管进程句柄，退出后把实际运行秒数累加到该游戏，详情面板显示总时长与最近游玩
- **回收站**：移除只是进回收站，可以还原或彻底删除；支持批量多选（全选 / 收藏 / 移入回收站）
- **封面墙**：自动查找目录内封面图，也支持手动指定；缩略图 LRU 缓存
- **视图**：全部 / 最近游玩 / 我的收藏 / 回收站 / 按来源分组；网格与列表；按名称、最近、次数、添加时间排序
- **快捷键**：`Ctrl+F` 搜索、`Ctrl+R` 重新扫描、`Ctrl+Shift+L` 切换深浅色、`Enter` 启动、`Delete` 移除
- **零第三方序列化依赖**：配置用手写 JSON 读写（读写前自动备份 `.gamelibrary.json.bak`）
- **图标内嵌**：`build.rs` 用纯 Rust 把 `.ico` 编译成 COFF 资源对象，不需要 `windres` / `llvm-rc`
- **数据本地化**：配置只存 exe 同目录的 `.gamelibrary.json`，不联网、不上传

## 构建

需要 Rust 1.75+ 与 Windows 10/11 x64：

```bash
cd gamelib
cargo build --release
# 产物：gamelib/target/release/gamelib.exe
```

不想编译？直接下载 [Release](https://github.com/ano-tree/gamelib/releases/latest) 里的 `gamelib-3.1.0-win64.zip`，解压得到 `游戏库.exe`，双击即用。

## 使用

1. 双击 `启动游戏库.bat`（找不到 exe 会自动从源码构建），或直接运行 `游戏库.exe`
2. 第一次启动时点侧栏的 **+ 添加文件夹**，选中存放游戏的根目录
3. 扫描完成后即可浏览封面墙、双击启动游戏

封面不满意可以右键指定图片；游戏名可以重命名；常用游戏加收藏；不要的移入回收站。

## 项目结构

```
gamelib/
├── Cargo.toml          # windows-rs、image，release 开 LTO + strip
├── build.rs            # 纯 Rust 资源编译器：.ico → .rsrc 段
└── src/
    ├── main.rs
    ├── core/
    │   ├── model.rs    # 数据模型、JSON 读写、回收站、扫描结果合并
    │   ├── scan.rs     # 引擎识别、误报过滤、主程序评分、封面查找
    │   └── tests.rs    # 单元测试
    └── ui/
        ├── window.rs   # Win32 窗口过程、消息、DPI、DWM、启动与计时
        ├── app.rs      # 应用状态、筛选排序、批量操作、对话框
        ├── render.rs   # Direct2D 绘制
        └── theme.rs    # 设计令牌与深浅主题
```

约 7,500 行 Rust，无 C/C++ 依赖。

## 平台

仅 Windows（Direct2D 渲染、Win32 窗口）。Linux / macOS 需要换渲染后端，暂不支持。

## 已知限制

- 一个目录放多个游戏时靠评分挑主程序，猜错只能手动改
- 封面自动匹配基于文件名启发式，冷门作品需要手动指定
- 启动器套启动器的游戏（如某些 .bat 转发）计时只覆盖被直接启动的那个进程

## 许可证

[MIT](LICENSE)
