@echo off
setlocal
title Qi cloud acceptance recheck 385 fourth
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0cloud-recheck-385-4.ps1"
set "QI_RECHECK_EXIT=%ERRORLEVEL%"
echo.
echo Qi acceptance fourth recheck exit %QI_RECHECK_EXIT%
echo Evidence file D:\qi-cloud-evidence-385-recheck4.zip
pause
exit /b %QI_RECHECK_EXIT%
