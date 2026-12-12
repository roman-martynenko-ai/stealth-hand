@echo off
set FW=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319
"%FW%\csc.exe" /nologo /target:winexe /out:%~dp0..\build\RichFixture.exe /r:System.Windows.Forms.dll /r:System.Drawing.dll %~dp0..\fixtures\rich\RichFixture.cs
"%FW%\csc.exe" /nologo /target:winexe /out:%~dp0..\build\RichFixtureWpf.exe /r:"%FW%\WPF\PresentationFramework.dll" /r:"%FW%\WPF\PresentationCore.dll" /r:"%FW%\WPF\WindowsBase.dll" /r:System.Xaml.dll %~dp0..\fixtures\rich\RichFixtureWpf.cs
