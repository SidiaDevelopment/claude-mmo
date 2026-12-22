@echo off
rem Starts one game client. Builds it first if it does not exist yet.
cd /d "%~dp0"
if not exist target\release\mmo-client.exe cargo build --release -p client --bin mmo-client
if errorlevel 1 exit /b 1
target\release\mmo-client.exe %*
