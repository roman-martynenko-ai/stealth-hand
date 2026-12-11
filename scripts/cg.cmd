@echo off
rem Cargo wrapper: loads the MSVC environment, then runs cargo.
rem Override VCVARS64 if Visual Studio is installed elsewhere; CARGO_TARGET_DIR defaults to <repo>\target.
if not defined VCVARS64 set "VCVARS64=C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat"
call "%VCVARS64%" >nul
if not defined CARGO_BUILD_JOBS set CARGO_BUILD_JOBS=8
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%~dp0..\target"
cargo %*
