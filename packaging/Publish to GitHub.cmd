@echo off
rem Double-click to upload Disc Harbor to your GitHub project "disc-harbor".
rem The first time it creates the project (private), then it sends the
rem saved changes. GitHub then builds the Windows, Mac and Linux versions:
rem watch them on the project's Actions page (this script opens it).
cd /d "%~dp0.."
where gh >nul 2>nul || (echo The GitHub command-line tool "gh" isn't installed: https://cli.github.com & pause & exit /b 1)
gh auth status >nul 2>nul || (echo Not signed in to GitHub yet. Run:  gh auth login & pause & exit /b 1)
git remote get-url origin >nul 2>nul
if errorlevel 1 (
    echo Creating the private GitHub project "disc-harbor" and uploading...
    gh repo create disc-harbor --private --description "Disc Harbor: a MiniDisc music manager" --source . --remote origin --push
) else (
    echo Uploading the saved changes...
    git push --follow-tags origin main
)
if errorlevel 1 (echo. & echo The upload didn't work - see the message above. & pause & exit /b 1)
echo.
echo Done. Opening the builds page...
for /f "delims=" %%u in ('gh repo view --json url -q .url') do start "" "%%u/actions"
pause
