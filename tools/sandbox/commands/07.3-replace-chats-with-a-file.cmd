@echo off
rem Checklist step 7.3. Runs steps.ps1 in this folder; see CHECKLIST.md.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0steps.ps1" -Step 7.3
echo.
pause
