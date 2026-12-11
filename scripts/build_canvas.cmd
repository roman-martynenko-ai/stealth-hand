@echo off
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
"%CSC%" /nologo /target:winexe /out:%~dp0..\build\CanvasFixture.exe /r:System.Windows.Forms.dll /r:System.Drawing.dll %~dp0..\fixtures\canvas\CanvasFixture.cs
