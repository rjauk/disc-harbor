@echo off
rem Double-click to make the copy of Disc Harbor for another computer (in the "dist" folder).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0packaging\package.ps1"
echo.
pause
