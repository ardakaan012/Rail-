@echo off
rem Builds, tests and lints the new editor, logs everything to check-log.txt, then starts it.
cd /d "%~dp0"
taskkill /im rail-editor.exe /f >nul 2>&1
taskkill /im rail-run.exe /f >nul 2>&1
rem Apply patch zips dropped into ..\patches (each holds rail\... paths), oldest first.
if exist ..\patches\*.zip (
  for /f "delims=" %%f in ('dir /b /od ..\patches\*.zip') do (
    tar -xf "..\patches\%%f" -C ..
    move /y "..\patches\%%f" "..\patches\applied_%%~nf.done" >nul
  )
)
echo === cargo build (workspace) === > check-log.txt
cargo build --workspace >> check-log.txt 2>&1
set BUILDERR=%ERRORLEVEL%
echo BUILD EXIT %BUILDERR% >> check-log.txt
echo === cargo test (rail-editor + model) === >> check-log.txt
cargo test -p rail-editor -p rail-editor-model >> check-log.txt 2>&1
echo TEST EXIT %ERRORLEVEL% >> check-log.txt
echo === cargo clippy (rail-editor + model) === >> check-log.txt
cargo clippy -p rail-editor -p rail-editor-model -p rail-run --all-targets -- -D warnings >> check-log.txt 2>&1
echo CLIPPY EXIT %ERRORLEVEL% >> check-log.txt
echo === DONE === >> check-log.txt
if "%BUILDERR%"=="0" start "" target\debug\rail-editor.exe
