# dev#12: launch a UWP app by AUMID through IApplicationActivationManager and record foreground changes (poll 25 ms). Prints pid.
param([string]$Aumid = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", [int]$Secs = 4)
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
[ComImport, Guid("2e941141-7f97-4756-ba1d-9decde894a3d"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IApplicationActivationManager { int ActivateApplication([MarshalAs(UnmanagedType.LPWStr)] string appUserModelId, [MarshalAs(UnmanagedType.LPWStr)] string arguments, int options, out uint pid);
 int ActivateForFile(string a, IntPtr b, string c, out uint d); int ActivateForProtocol(string a, IntPtr b, out uint d); }
[ComImport, Guid("45BA127D-10A8-46EA-8AB7-56EA9078943C")] public class ApplicationActivationManager { }
public static class Act { public static int Go(string a, out uint pid) { var m = (IApplicationActivationManager)new ApplicationActivationManager(); return m.ActivateApplication(a, null, 0x4, out pid); } }
public static class FgW { [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); }
"@
$fg0 = [FgW]::GetForegroundWindow()
[uint32]$pid0 = 0
$hr = [Act]::Go($Aumid, [ref]$pid0)   # AO_NOERRORUI
$changes = @(); $end = (Get-Date).AddSeconds($Secs); $last = $fg0
while ((Get-Date) -lt $end) { $c = [FgW]::GetForegroundWindow(); if ($c -ne $last) { $changes += [int64]$c; $last = $c }; Start-Sleep -Milliseconds 25 }
@{ hr = $hr; pid = $pid0; fg0 = [int64]$fg0; fg_changes = $changes } | ConvertTo-Json -Compress
