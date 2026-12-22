@echo off
rem Starts one game client. Rebuilds it first if the source changed (a second or two when nothing changed).
cd /d "%~dp0"
cargo build --release -q -p client --bin mmo-client
if errorlevel 1 exit /b 1
target\release\mmo-client.exe %*
