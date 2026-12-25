"""Run ripr with stdout on a classic console without VT, then read the screen."""
import ctypes, msvcrt, os, subprocess, sys
from ctypes import wintypes as w
k = ctypes.WinDLL("kernel32", use_last_error=True)
class COORD(ctypes.Structure): _fields_ = [("X", w.SHORT), ("Y", w.SHORT)]
class RECT(ctypes.Structure): _fields_ = [(n, w.SHORT) for n in ("l", "t", "r", "b")]
class INFO(ctypes.Structure): _fields_ = [("size", COORD), ("cur", COORD), ("attr", w.WORD), ("win", RECT), ("max", COORD)]
class SA(ctypes.Structure): _fields_ = [("n", w.DWORD), ("p", w.LPVOID), ("inherit", w.BOOL)]
k.CreateFileW.restype = w.HANDLE
k.CreateFileW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, w.LPVOID, w.DWORD, w.DWORD, w.HANDLE]
for f in (k.GetConsoleMode, k.SetConsoleMode, k.GetConsoleScreenBufferInfo): f.argtypes = [w.HANDLE, w.LPVOID] if f is not k.SetConsoleMode else [w.HANDLE, w.DWORD]
k.SetConsoleScreenBufferSize.argtypes = [w.HANDLE, COORD]
k.ReadConsoleOutputCharacterW.argtypes = [w.HANDLE, w.LPWSTR, w.DWORD, COORD, w.LPVOID]
k.ReadConsoleOutputAttribute.argtypes = [w.HANDLE, w.LPVOID, w.DWORD, COORD, w.LPVOID]
k.FreeConsole(); assert k.AllocConsole(), ctypes.get_last_error()
def run(name, args, cwd, env=None):
    sa = SA(ctypes.sizeof(SA), None, True)
    h = k.CreateFileW("CONOUT$", 0xC0000000, 3, ctypes.byref(sa), 3, 0, None)
    k.SetConsoleScreenBufferSize(h, COORD(120, 3000))
    assert k.SetConsoleMode(h, 3), ctypes.get_last_error()   # processed + wrap, no VT
    i = INFO(); k.GetConsoleScreenBufferInfo(h, ctypes.byref(i)); top = i.cur.Y
    fd = msvcrt.open_osfhandle(h, 0)
    p = subprocess.run(args, cwd=cwd, stdin=subprocess.DEVNULL, stdout=fd, stderr=subprocess.PIPE, env={**os.environ, **(env or {})})
    mode = w.DWORD(); k.GetConsoleMode(h, ctypes.byref(mode))
    k.GetConsoleScreenBufferInfo(h, ctypes.byref(i)); rows = i.cur.Y - top + 1
    lines, attrs, n = [], set(), w.DWORD()
    for y in range(top, top + rows):
        b = ctypes.create_unicode_buffer(121); k.ReadConsoleOutputCharacterW(h, b, 120, COORD(0, y), ctypes.byref(n)); lines.append(b[:120].rstrip())
        a = (w.WORD * 120)(); k.ReadConsoleOutputAttribute(h, a, 120, COORD(0, y), ctypes.byref(n)); attrs |= set(a)
    raw = [l for l in lines if "[0m" in l or "\x1b" in l]
    print(f"{name}: exit {p.returncode}, rows {rows}, rows with raw codes {len(raw)}, text attributes {sorted(attrs)}, mode after {mode.value:#x}")
    for l in raw[:4]: print("   ", ascii(l))
    if not raw:
        for l in [l for l in lines if l][:3]: print("   ", ascii(l))
    os.close(fd); sys.stdout.flush()
repo, *exes = sys.argv[1:]
for exe in exes:
    print("==", exe)
    run("check", [exe, "check"], repo); run("check NO_COLOR", [exe, "check"], repo, {"NO_COLOR": "1"}); run("doctor", [exe, "doctor"], repo)
