@echo off
setlocal
set "DIR=%~dp0"
set "VER="
if exist "%DIR%bin\current" for /f "usebackq delims=" %%v in ("%DIR%bin\current") do set "VER=%%v"
if defined VER if exist "%DIR%bin\runenote-%VER%.exe" (
  start "" "%DIR%bin\runenote-%VER%.exe" --vault "%DIR%vault"
  exit /b
)
if exist "%DIR%runenote.exe" (
  start "" "%DIR%runenote.exe" --vault "%DIR%vault"
  exit /b
)
echo runenote binary not found: expected bin\runenote-<version>.exe or runenote.exe
exit /b 1
