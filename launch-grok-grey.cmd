@echo off
REM Launch the Grok Grey + Cursor (matfk) TUI fork from this repo.
REM Isolated from desktop Grok Grey: uses C:\t\gg-matfk, not C:\t\gg.
REM Desktop shortcut: runs the existing binary instantly (no rebuild).
REM Rebuild when needed: launch-grok-grey.cmd --rebuild
REM Refresh desktop icons: launch-grok-grey.cmd --install-shortcut
REM
REM UI: edge-hug chrome-free layout, borderless prompt, host scrollbar
REM hidden via Windows Terminal profile + conhost API in the binary.
REM In-app scrollbar overlays the last column only when content overflows.
setlocal EnableExtensions
cd /d "%~dp0"

REM Worker threads (not main) honor RUST_MIN_STACK. Main stack is set at link
REM time via build.rs (/STACK:16MB on MSVC).
set RUST_MIN_STACK=16777216

REM Always report the official installed Grok version (from ~/.grok/version.json),
REM not the internal crate version (0.2.x). Rebuilds also stamp GROK_VERSION.
set "GROK_MATCH_INSTALLED_VERSION=1"
call :resolve_official_version

set "EXE=C:\t\gg-matfk\debug\xai-grok-pager.exe"
set "REBUILD=0"
set "INSTALL_SHORTCUT=0"
set "APP_ARGS="
set "PROFILE_NAME=Grok Grey Cursor"
set "PROFILE_GUID={8d4e0b23-5c6e-4f70-9b01-2e3d4c5b6f70}"

:parse_args
if "%~1"=="" goto after_args
if /I "%~1"=="--rebuild" (
  set "REBUILD=1"
  shift
  goto parse_args
)
if /I "%~1"=="-rebuild" (
  set "REBUILD=1"
  shift
  goto parse_args
)
if /I "%~1"=="rebuild" (
  set "REBUILD=1"
  shift
  goto parse_args
)
if /I "%~1"=="--no-wt" (
  set "FORCE_DIRECT=1"
  shift
  goto parse_args
)
if /I "%~1"=="--install-shortcut" (
  set "INSTALL_SHORTCUT=1"
  shift
  goto parse_args
)
set "APP_ARGS=%APP_ARGS% %1"
shift
goto parse_args

:after_args
if "%REBUILD%"=="1" goto do_build
if exist "%EXE%" goto after_build
goto do_build

:do_build
where cargo >nul 2>&1
if errorlevel 1 (
  if exist "%EXE%" goto after_build
  if exist "target\release\xai-grok-pager.exe" (
    set "EXE=%cd%\target\release\xai-grok-pager.exe"
    goto after_build
  )
  if exist "target\debug\xai-grok-pager.exe" (
    set "EXE=%cd%\target\debug\xai-grok-pager.exe"
    goto after_build
  )
  echo cargo was not found on PATH. Install Rust from https://rustup.rs/
  pause
  exit /b 1
)

echo Building Grok Grey Cursor TUI...
if defined GROK_VERSION (
  echo Stamping version GROK_VERSION=%GROK_VERSION% from official install
) else (
  echo Warning: could not read official version from version.json; using crate version
)
set CARGO_TARGET_DIR=C:\t\gg-matfk
set RUSTFLAGS=-C debuginfo=0 -Clink-arg=/DEBUG:NONE
cargo build -p xai-grok-pager-bin
if errorlevel 1 (
  echo Build failed.
  pause
  exit /b 1
)

:after_build
if not exist "%EXE%" (
  echo Binary not found: %EXE%
  pause
  exit /b 1
)

call :ensure_wt_fragment

if "%INSTALL_SHORTCUT%"=="1" goto do_install_shortcut
goto after_install

:do_install_shortcut
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-grok-grey-shortcut.ps1" -RepoRoot "%cd%" -Exe "%EXE%" -ProfileName "%PROFILE_NAME%"
if errorlevel 1 (
  echo Failed to install desktop shortcut.
  exit /b 1
)
echo Desktop shortcut updated.
REM If install-only (no app args and no force/rebuild launch intent beyond install), stop.
if defined FORCE_DIRECT goto after_install
if not "%APP_ARGS%"=="" goto after_install
if "%REBUILD%"=="1" goto after_install
exit /b 0

:after_install
if defined FORCE_DIRECT goto direct_launch

where wt >nul 2>&1
if errorlevel 1 goto direct_launch

REM Already inside Windows Terminal — stay in this pane.
if defined WT_SESSION goto direct_launch

REM Detached new window with no-host-scrollbar profile.
REM Prefer GUID; fall back to name; then direct exe.
start "" wt -w new -p "%PROFILE_GUID%" -d "%cd%" -- "%EXE%"%APP_ARGS%
if errorlevel 1 goto wt_try_name
exit /b 0

:wt_try_name
start "" wt -w new -p "%PROFILE_NAME%" -d "%cd%" -- "%EXE%"%APP_ARGS%
if errorlevel 1 goto direct_launch
exit /b 0

:direct_launch
"%EXE%"%APP_ARGS%
exit /b %ERRORLEVEL%

:ensure_wt_fragment
set "FRAG_DIR=%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\GrokGreyCursor"
if not exist "%FRAG_DIR%" mkdir "%FRAG_DIR%" >nul 2>&1
set "FRAG_FILE=%FRAG_DIR%\grok-grey-cursor.json"
set "EXE_JSON=%EXE:\=\\%"
set "CWD_JSON=%cd:\=\\%"

> "%FRAG_FILE%" (
  echo {
  echo   "profiles": [
  echo     {
  echo       "guid": "%PROFILE_GUID%",
  echo       "name": "%PROFILE_NAME%",
  echo       "commandline": "%EXE_JSON%",
  echo       "startingDirectory": "%CWD_JSON%",
  echo       "scrollbarState": "hidden",
  echo       "padding": "0",
  echo       "closeOnExit": "always",
  echo       "icon": "%EXE_JSON%",
  echo       "environment": {
  echo         "RUST_MIN_STACK": "16777216",
  echo         "GROK_MATCH_INSTALLED_VERSION": "1"
  echo       }
  echo     }
  echo   ]
  echo }
)
exit /b 0

:resolve_official_version
REM Read version from %USERPROFILE%\.grok\version.json (or %GROK_HOME%\version.json).
set "GROK_VERSION="
set "VER_JSON="
if defined GROK_HOME if exist "%GROK_HOME%\version.json" set "VER_JSON=%GROK_HOME%\version.json"
if not defined VER_JSON if exist "%USERPROFILE%\.grok\version.json" set "VER_JSON=%USERPROFILE%\.grok\version.json"
if not defined VER_JSON exit /b 0
for /f "usebackq delims=" %%V in (`powershell -NoProfile -ExecutionPolicy Bypass -Command "try { (Get-Content -Raw '%VER_JSON%' | ConvertFrom-Json).version } catch { '' }"`) do set "GROK_VERSION=%%V"
if not defined GROK_VERSION (
  for /f "usebackq delims=" %%V in (`powershell -NoProfile -ExecutionPolicy Bypass -Command "try { (Get-Content -Raw '%VER_JSON%' | ConvertFrom-Json).stable_version } catch { '' }"`) do set "GROK_VERSION=%%V"
)
exit /b 0
