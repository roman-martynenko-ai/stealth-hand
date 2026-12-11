@echo off
rem Release gates: fmt, clippy -D warnings, tests.
if not defined VCVARS64 set "VCVARS64=C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat"
call "%VCVARS64%" >nul
if not defined CARGO_BUILD_JOBS set CARGO_BUILD_JOBS=8
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%~dp0..\target"
cargo fmt --all -- --check || exit /b 1
cargo clippy --all-targets -- -D warnings || exit /b 1
cargo test || exit /b 1
