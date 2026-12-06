@echo off
rem rs_dash release 编译脚本
rem 用法：双击运行，或在任意命令行执行 build-release.cmd
rem 产物：dist\ 生产部署包（exe + Config.ini 模板 + 部署说明）

setlocal
cd /d "%~dp0"
rem 脚本是 UTF-8 编码，切换控制台代码页以正常显示中文
chcp 65001 >nul

echo [1/3] cargo build --release ...
cargo build --release
if errorlevel 1 (
    echo.
    echo [失败] 编译出错，见上方输出。
    pause
    exit /b 1
)

echo.
echo [2/3] 产物检查 ...
set EXE=target\x86_64-pc-windows-msvc\release\rs_dash.exe
if not exist "%EXE%" (
    echo [失败] 未找到 %EXE%
    pause
    exit /b 1
)
for %%F in ("%EXE%") do echo 产物: %%~fF ^(%%~zF 字节, %%~tF^)

echo.
echo [3/3] 组装部署包 dist\ ...
rem 先清空重建，保证 dist 内容与当前构建完全一致
if exist dist rmdir /s /q dist
mkdir dist
copy /y "%EXE%" dist\rs_dash.exe >nul
copy /y "deploy\Config.ini" dist\Config.ini >nul
copy /y "deploy\部署说明.txt" dist\部署说明.txt >nul
if errorlevel 1 (
    echo [失败] 组装部署包失败。
    pause
    exit /b 1
)
dir /b dist

echo.
echo [完成] 部署包已就绪：整个 dist\ 目录可直接拷贝到现场。
pause
