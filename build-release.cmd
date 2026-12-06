@echo off
rem rs_dash release 编译脚本
rem 用法：双击运行，或在任意命令行执行 build-release.cmd
rem 产物：target\x86_64-pc-windows-msvc\release\rs_dash.exe（GUI 子系统、静态 CRT、无黑框）

setlocal
cd /d "%~dp0"
rem 脚本是 UTF-8 编码，切换控制台代码页以正常显示中文
chcp 65001 >nul

echo [1/2] cargo build --release ...
cargo build --release
if errorlevel 1 (
    echo.
    echo [失败] 编译出错，见上方输出。
    pause
    exit /b 1
)

echo.
echo [2/2] 产物检查 ...
set EXE=target\x86_64-pc-windows-msvc\release\rs_dash.exe
if not exist "%EXE%" (
    echo [失败] 未找到 %EXE%
    pause
    exit /b 1
)

for %%F in ("%EXE%") do echo 产物: %%~fF ^(%%~zF 字节, %%~tF^)

rem 打包到 dist\（可直接拷去现场）
if not exist dist mkdir dist
copy /y "%EXE%" dist\rs_dash.exe >nul
echo 已复制到 dist\rs_dash.exe

echo.
echo [完成] 编译成功。
pause
