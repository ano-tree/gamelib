@echo off
chcp 65001 >nul
cd /d "%~dp0"
title 游戏库

rem 优先使用独立 exe（无需任何运行环境）
if exist "%~dp0游戏库.exe" (
    start "" "%~dp0游戏库.exe"
    exit /b 0
)

rem 回退：从 Rust 源码重新构建
where cargo >nul 2>nul
if not errorlevel 1 (
    echo 未找到游戏库.exe，正在从源码构建...
    pushd "%~dp0gamelib"
    cargo build --release
    if not errorlevel 1 (
        copy /y "target\release\gamelib.exe" "%~dp0游戏库.exe" >nul
        popd
        start "" "%~dp0游戏库.exe"
        exit /b 0
    )
    popd
)

echo.
echo 启动失败。请确认游戏库.exe 存在，或已安装 Rust 工具链。
echo.
pause
