@echo off
setlocal
title Qi cloud acceptance recheck 385 third
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0cloud-recheck-385-3.ps1"
set "QI_RECHECK_EXIT=%ERRORLEVEL%"
echo.
echo Qi acceptance third recheck exit %QI_RECHECK_EXIT%
echo Evidence file D:\qi-cloud-evidence-385-recheck3.zip
pause
exit /b %QI_RECHECK_EXIT%
