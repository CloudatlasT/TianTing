@echo off
chcp 65001 >nul
cd /d %~dp0..
set "PYTHON=python"
where python >nul 2>nul || set "PYTHON=py -3"
%PYTHON% tools\onboard_account.py
pause
