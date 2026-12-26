@echo off
setlocal
set net=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319
set out=%~1
if "%out%"=="" set out=%~dp0Notes.exe
"%net%\csc.exe" /nologo /target:winexe /platform:x64 /out:"%out%" /lib:"%net%\WPF" /r:PresentationFramework.dll /r:PresentationCore.dll /r:WindowsBase.dll /r:System.Xaml.dll /r:System.Windows.Forms.dll /r:System.Drawing.dll "%~dp0Notes.cs"
exit /b %errorlevel%
