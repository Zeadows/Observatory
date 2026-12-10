@echo off
rem Checklist step 10.5. Runs steps.ps1 in this folder; see CHECKLIST.md.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0steps.ps1" -Step 10.5
echo.
pause
