@echo off
setlocal

rem Use the local development environment when present, otherwise use the
rem standard per-user Rust installation and an installed Visual Studio toolchain.
if not defined RUSTUP_HOME if exist "D:\DevEnv\Rust\rustup" set "RUSTUP_HOME=D:\DevEnv\Rust\rustup"
if not defined CARGO_HOME if exist "D:\DevEnv\Rust\cargo" set "CARGO_HOME=D:\DevEnv\Rust\cargo"
if not defined RUSTUP_HOME set "RUSTUP_HOME=%USERPROFILE%\.rustup"
if not defined CARGO_HOME set "CARGO_HOME=%USERPROFILE%\.cargo"

set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not defined VSCMD_VER if exist "D:\DevEnv\VSBuildTools\Common7\Tools\VsDevCmd.bat" call "D:\DevEnv\VSBuildTools\Common7\Tools\VsDevCmd.bat" -no_logo
if errorlevel 1 exit /b 1
if not defined VSCMD_VER if exist "%VSWHERE%" for /f "usebackq delims=" %%I in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do call "%%I\Common7\Tools\VsDevCmd.bat" -no_logo

set "TOOLCHAIN=%RUSTUP_HOME%\toolchains\stable-x86_64-pc-windows-msvc\bin"
if exist "%TOOLCHAIN%\rustc.exe" set "PATH=%TOOLCHAIN%;%PATH%"
if exist "%CARGO_HOME%\bin\cargo.exe" set "PATH=%CARGO_HOME%\bin;%PATH%"
where cargo >nul 2>nul || (echo Rust Cargo was not found. Install the stable MSVC Rust toolchain. & exit /b 1)
where rustc >nul 2>nul || (echo Rust compiler was not found. Install the stable MSVC Rust toolchain. & exit /b 1)

cd /d "%~dp0"
cargo build --release %*
exit /b %errorlevel%
