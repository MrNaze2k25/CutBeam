@echo off
rem Publie une nouvelle version de CutBeam sur GitHub.
rem "publier.bat essai" fait tout, sauf l'envoi.
chcp 65001 >nul
cd /d "%~dp0"
title Publier CutBeam
echo.
echo   CutBeam - publication
echo   Rien ne part sans votre accord, a la fin.
echo.
where cargo >nul 2>nul
if errorlevel 1 (
  echo Rust est introuvable. Installez-le depuis https://rustup.rs puis relancez.
  pause
  exit /b 1
)
echo 1/4 Preparation, environ 30 secondes...
cargo run --release -p cb-deploy --bin publish -- %*
set RESULT=%errorlevel%
echo.
pause
exit /b %RESULT%
