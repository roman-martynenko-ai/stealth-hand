"""Launch a process with a LOWERED integrity token (Medium, S-1-16-8192) from a High session: the standard way to
get a UIPI-realistic Medium client when UAC filtering (EnableLUA=0) makes `runas /trustlevel` a no-op."""
import ctypes, ctypes.wintypes as W, subprocess, os
a = ctypes.WinDLL("advapi32", use_last_error=True); k = ctypes.WinDLL("kernel32", use_last_error=True)
TOKEN_ALL = 0xF01FF; SecurityImpersonation = 2; TokenPrimary = 1; TokenIntegrityLevel = 25; SE_GROUP_INTEGRITY = 0x20
class SID_AND_ATTR(ctypes.Structure): _fields_ = [("Sid", ctypes.c_void_p), ("Attributes", W.DWORD)]
class TML(ctypes.Structure): _fields_ = [("Label", SID_AND_ATTR)]
class SI(ctypes.Structure): _fields_ = [("cb", W.DWORD), ("a", W.LPWSTR), ("b", W.LPWSTR), ("c", W.LPWSTR), ("d", W.DWORD * 7), ("e", W.WORD), ("f", W.WORD), ("g", ctypes.c_void_p), ("h", W.HANDLE), ("i", W.HANDLE), ("j", W.HANDLE)]
class PI(ctypes.Structure): _fields_ = [("hProcess", W.HANDLE), ("hThread", W.HANDLE), ("pid", W.DWORD), ("tid", W.DWORD)]
a.OpenProcessToken.argtypes = [W.HANDLE, W.DWORD, ctypes.POINTER(W.HANDLE)]
k.GetCurrentProcess.restype = W.HANDLE
a.DuplicateTokenEx.argtypes = [W.HANDLE, W.DWORD, ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.POINTER(W.HANDLE)]
a.SetTokenInformation.argtypes = [W.HANDLE, ctypes.c_int, ctypes.c_void_p, W.DWORD]
a.ConvertStringSidToSidW.argtypes = [W.LPCWSTR, ctypes.POINTER(ctypes.c_void_p)]
a.CreateProcessAsUserW.argtypes = [W.HANDLE, W.LPCWSTR, W.LPWSTR, ctypes.c_void_p, ctypes.c_void_p, W.BOOL, W.DWORD, ctypes.c_void_p, W.LPCWSTR, ctypes.c_void_p, ctypes.c_void_p]
k.OpenProcess.restype = W.HANDLE
class MediumProc:
    def __init__(self, args, cwd=None, il="S-1-16-8192"):
        tok = W.HANDLE(); assert a.OpenProcessToken(k.GetCurrentProcess(), TOKEN_ALL, ctypes.byref(tok)), ctypes.get_last_error()
        dup = W.HANDLE(); assert a.DuplicateTokenEx(tok, TOKEN_ALL, None, SecurityImpersonation, TokenPrimary, ctypes.byref(dup)), ctypes.get_last_error()
        sid = ctypes.c_void_p(); assert a.ConvertStringSidToSidW(il, ctypes.byref(sid))
        t = TML(SID_AND_ATTR(sid, SE_GROUP_INTEGRITY))
        assert a.SetTokenInformation(dup, TokenIntegrityLevel, ctypes.byref(t), ctypes.sizeof(t)), ctypes.get_last_error()
        si = SI(); si.cb = ctypes.sizeof(si); pi = PI()
        cmd = subprocess.list2cmdline([str(x) for x in args])
        ok = a.CreateProcessAsUserW(dup, None, cmd, None, None, False, 0x08000000, None, cwd, ctypes.byref(si), ctypes.byref(pi))
        assert ok, ctypes.get_last_error()
        self.pid = pi.pid; self._h = pi.hProcess
    def kill(self): k.TerminateProcess(self._h, 1)
    def terminate(self): self.kill()
    def poll(self): return None if k.WaitForSingleObject(self._h, 0) == 0x102 else 0
    def wait(self, timeout=None): k.WaitForSingleObject(self._h, int((timeout or 30) * 1000)); return 0

def integrity_of(pid):
    """Integrity RID of a running process token (4096 low, 8192 medium, 12288 high)."""
    h = k.OpenProcess(0x1000, False, pid)
    if not h: return None
    tok = W.HANDLE()
    if not a.OpenProcessToken(h, 0x8, ctypes.byref(tok)): return None
    n = W.DWORD(0); a.GetTokenInformation(tok, TokenIntegrityLevel, None, 0, ctypes.byref(n))
    buf = ctypes.create_string_buffer(n.value); a.GetTokenInformation(tok, TokenIntegrityLevel, buf, n, ctypes.byref(n))
    sid = ctypes.c_void_p.from_buffer(buf).value
    a.GetSidSubAuthorityCount.restype = ctypes.POINTER(ctypes.c_ubyte); a.GetSidSubAuthority.restype = ctypes.POINTER(W.DWORD); a.GetSidSubAuthority.argtypes = [ctypes.c_void_p, W.DWORD]
    cnt = a.GetSidSubAuthorityCount(ctypes.c_void_p(sid)).contents.value
    return a.GetSidSubAuthority(ctypes.c_void_p(sid), cnt - 1).contents.value
a.GetTokenInformation.argtypes = [W.HANDLE, ctypes.c_int, ctypes.c_void_p, W.DWORD, ctypes.POINTER(W.DWORD)]
a.GetSidSubAuthorityCount.argtypes = [ctypes.c_void_p]
