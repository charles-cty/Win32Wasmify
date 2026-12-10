typedef __UINTPTR_TYPE__ word;
typedef unsigned uint;
typedef unsigned short WCHAR;
typedef void (__cdecl* handler)(const WCHAR*, const WCHAR*, const WCHAR*, uint, word);
__declspec(dllimport) void __cdecl _invalid_parameter_noinfo(void);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl _invalid_parameter_noinfo_noreturn(void);
__declspec(dllimport) handler __cdecl _set_invalid_parameter_handler(handler);
__declspec(dllimport) handler __cdecl _get_invalid_parameter_handler(void);
__declspec(dllimport) handler __cdecl _set_thread_local_invalid_parameter_handler(handler);
__declspec(dllimport) handler __cdecl _get_thread_local_invalid_parameter_handler(void);
__declspec(dllimport) int __cdecl _read(int, void*, uint);
__declspec(dllimport) int __cdecl _get_errno(int*);
__declspec(dllimport) unsigned __stdcall GetEnvironmentVariableW(const WCHAR*, WCHAR*, unsigned);
static uint calls, failed, nested;

static void __cdecl global(const WCHAR* e, const WCHAR* f, const WCHAR* p, uint line, word reserved)
{
    if (e || f || p || line || reserved) failed = 1;
    calls = calls * 10 + 1;
    if (nested) {
        char byte;
        nested = 0;
        if (_read(-1, &byte, 1) != -1) failed = 2;
    }
}
static void __cdecl local(const WCHAR* e, const WCHAR* f, const WCHAR* p, uint line, word reserved)
{
    if (e || f || p || line || reserved) failed = 3;
    calls = calls * 10 + 2;
}
static void __cdecl noinfo(const WCHAR* e, const WCHAR* f, const WCHAR* p, uint line, word reserved)
{
    if (e || f || p || line || reserved) failed = 4;
    calls = calls * 10 + 3;
}

int entry(void)
{
#ifndef DIRECT_ONLY
    WCHAR mode[2] = {0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_INVALID_MODE", mode, 2);
    if (mode[0] == '1') { _invalid_parameter_noinfo(); return 21; }
    if (mode[0] == '2') {
        _set_invalid_parameter_handler(noinfo);
        _invalid_parameter_noinfo_noreturn();
    }
    if (mode[0] == '3') { char byte; _read(-1, &byte, 1); return 22; }
#endif
    if (_get_invalid_parameter_handler() || _get_thread_local_invalid_parameter_handler()) return 23;
    if (_set_invalid_parameter_handler(global) || _get_invalid_parameter_handler() != global) return 24;
    _invalid_parameter_noinfo();
    if (calls != 1 || failed) return 25;
    if (_set_thread_local_invalid_parameter_handler(local) || _get_thread_local_invalid_parameter_handler() != local)
        return 26;
    _invalid_parameter_noinfo();
    if (calls != 12 || failed) return 27;
    if (_set_thread_local_invalid_parameter_handler(noinfo) != local) return 28;
    _invalid_parameter_noinfo();
    if (calls != 123 || failed || _set_thread_local_invalid_parameter_handler(0) != noinfo) return 29;
    calls = 0;
#ifndef DIRECT_ONLY
    char byte = 'Z';
    int error = 0;
    nested = 1;
    if (_read(-1, &byte, 1) != -1 || byte != 'Z' || calls != 11 || failed ||
        _get_errno(&error) || error != 9) return 30;
    if (_read(-1, &byte, 1) != -1 || calls != 111 || failed || _get_errno(&error) || error != 9) return 31;
#endif
    if (_set_invalid_parameter_handler(0) != global || _get_invalid_parameter_handler() ||
        _get_thread_local_invalid_parameter_handler()) return 32;
    return 13;
}
