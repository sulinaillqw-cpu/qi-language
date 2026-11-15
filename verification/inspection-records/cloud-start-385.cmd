@echo off
setlocal
title Qi cloud acceptance 385
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0cloud-bootstrap-385.ps1"
set "QI_BOOTSTRAP_EXIT=%ERRORLEVEL%"
echo.
echo Qi acceptance bootstrap exit %QI_BOOTSTRAP_EXIT%
echo Evidence file D:\qi-cloud-evidence-385.zip
pause
exit /b %QI_BOOTSTRAP_EXIT%
