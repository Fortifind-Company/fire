@echo off
rem Starts Campfire and opens it in your browser.
title Campfire
cd /d "%~dp0"
if not exist "..\..\bin\fire.exe" (
    echo Fire is missing. Put fire.exe in the "bin" folder of the Fire project.
    echo You can build it with build.ps1, or take it from the release on GitHub.
    pause
    exit /b 1
)
start "" /b cmd /c "ping -n 2 127.0.0.1 >nul & start http://localhost:8080"
"..\..\bin\fire.exe" run main.fire
pause
