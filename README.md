# 游戏库 · GameLib

用 **Rust + Direct2D** 写的 Windows 本地游戏库。扫描硬盘上的游戏目录，以封面墙的方式浏览、搜索和启动游戏。

不依赖 Electron、WebView、C++ 运行时：一个 740 KB 的 exe 就是全部程序。

---

## 特点

- **体积小**：单 exe 约 740 KB，内存占用低，启动即用
- **原生渲染**：Direct2D + DirectWrite 亚像素排版，支持任意 DPI 缩放
- **自动发现游戏**：逐个目录找出"含可执行文件"的文件夹，自动排除卸载器、运行库、破解补丁、说明文档等误报
- **多格式支持**：`exe / bat / cmd / lnk / jar / url`，以及模拟器 ROM（`nes / sfc / gba / nds / iso / wbfs / pbp` 等）
- **封面墙**：自动查找目录内封面图，也支持手动指定封面；缩略图 LRU 缓存
- **整理**：全部 / 最近游玩 / 我的收藏 / 按来源分组；网格与列表两种视图；按名称、最近、次数、添加时间排序
- **快捷键**：`Ctrl+F` 搜索、`Ctrl+R` 重新扫描、`Ctrl+Shift+L` 切换深浅色、`Enter` 启动、`Delete` 移除
- **零第三方序列化依赖**：配置用手写 JSON 读写，编译快、体积小
- **数据本地化**：配置只存 exe 同目录的 `.gamelibrary.json`，不上传任何数据

## 构建

需要 Rust 1.75+ 与 Windows 10/11 x64：

```bash
cd gamelib
cargo build --release
# 产物：gamelib/target/release/gamelib.exe
```

不想编译？直接下载 [Release](https://github.com/ano-tree/gamelib/releases/latest) 里的 `gamelib-3.0.0-win64.zip`，解压得到 `游戏库.exe`，双击即用（无需安装任何运行环境）。

## 使用

1. 双击 `启动游戏库.bat`（找不到 exe 会自动从源码构建），或直接运行 `游戏库.exe`
2. 第一次启动时点侧栏的 **+ 添加文件夹**，选中存放游戏的根目录
3. 扫描完成后即可浏览封面墙、双击启动游戏

封面不满意可以右键指定图片；游戏名可以重命名；常用游戏加收藏。

## 项目结构

```
gamelib/
├── Cargo.toml          # windows-rs、image，release 开 LTO + strip
└── src/
    ├── main.rs
    ├── core/
    │   ├── model.rs    # 数据模型、JSON 读写、封面缓存
    │   ├── scan.rs     # 游戏扫描与误报过滤
    │   └── tests.rs    # 单元测试
    └── ui/
        ├── window.rs   # Win32 窗口过程、消息、DPI、DWM
        ├── app.rs      # 应用状态、交互、对话框
        ├── render.rs   # Direct2D 绘制
        └── theme.rs    # 设计令牌与深浅主题
```

约 5500 行 Rust，无 C/C++ 依赖。

## 平台

仅 Windows（Direct2D 渲染、Win32 窗口）。Linux / macOS 需要换渲染后端，暂不支持。

## 已知限制

- 只能识别"一个目录一个游戏"的结构，多游戏共用一个目录时会靠评分猜主程序
- 封面自动匹配基于文件名启发式，冷门作品可能需要手动指定

---

`.gamelibrary.json`、构建产物与打包好的 exe 已加入 `.gitignore`，仓库里只有源码。
