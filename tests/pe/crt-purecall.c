typedef unsigned short WCHAR;
typedef void (__cdecl* handler)(void);
__declspec(dllimport) int __cdecl _purecall(void);
__declspec(dllimport) handler __cdecl _set_purecall_handler(handler);
__declspec(dllimport) handler __cdecl _get_purecall_handler(void);
__declspec(dllimport) unsigned __stdcall GetEnvironmentVariableW(const WCHAR*, WCHAR*, unsigned);
__declspec(dllimport) void* __stdcall GetStdHandle(unsigned);
__declspec(dllimport) int __stdcall WriteFile(void*, const void*, unsigned, unsigned*, void*);
__declspec(dllimport) void __stdcall ExitProcess(unsigned);

static void __cdecl returning(void)
{
#ifndef DIRECT_ONLY
    unsigned written;
    WriteFile(GetStdHandle((unsigned)-11), "H", 1, &written, 0);
#endif
}
static void __cdecl exiting(void)
{
#ifndef DIRECT_ONLY
    ExitProcess(17);
#endif
}

int entry(void)
{
#ifndef DIRECT_ONLY
    WCHAR mode[2] = {0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_PURECALL_MODE", mode, 2);
    if (mode[0] == '1') return _purecall();
    if (mode[0] == '2') { _set_purecall_handler(returning); return _purecall(); }
    if (mode[0] == '3') { _set_purecall_handler(exiting); return _purecall(); }
#endif
    if (_get_purecall_handler()) return 21;
    if (_set_purecall_handler(returning) || _get_purecall_handler() != returning) return 22;
    if (_set_purecall_handler(exiting) != returning || _get_purecall_handler() != exiting) return 23;
    if (_set_purecall_handler(0) != exiting || _get_purecall_handler()) return 24;
    return 13;
}
