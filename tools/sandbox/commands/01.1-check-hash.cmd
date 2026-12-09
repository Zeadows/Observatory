@echo off
rem Checklist step 1.1. Runs steps.ps1 in this folder; see CHECKLIST.md.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0steps.ps1" -Step 1.1
echo.
pause
