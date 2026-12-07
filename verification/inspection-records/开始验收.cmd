@echo off
setlocal
title Qi Windows acceptance 388
set "QI_KEEP_OPEN=1"
if /I "%~1"=="-NoPause" set "QI_KEEP_OPEN=0"
set "QI_SYSTEM_PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if defined PROCESSOR_ARCHITEW6432 set "QI_SYSTEM_PS=%SystemRoot%\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
set "PSModulePath="
"%QI_SYSTEM_PS%" -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0windows-acceptance-one-click.ps1" %*
set "QI_ACCEPTANCE_EXIT=%ERRORLEVEL%"
echo.
echo Qi acceptance exit %QI_ACCEPTANCE_EXIT%
if "%QI_KEEP_OPEN%"=="1" pause
exit /b %QI_ACCEPTANCE_EXIT%
