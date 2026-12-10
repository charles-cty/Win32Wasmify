typedef unsigned uint;
typedef __UINTPTR_TYPE__ word;
typedef unsigned short WCHAR;
typedef void (__cdecl* invalid_handler)(const WCHAR*, const WCHAR*, const WCHAR*, uint, word);
__declspec(dllimport) void __cdecl _set_app_type(int);
__declspec(dllimport) int __cdecl _set_new_mode(int);
__declspec(dllimport) int __cdecl _query_new_mode(void);
__declspec(dllimport) invalid_handler __cdecl _set_invalid_parameter_handler(invalid_handler);
__declspec(dllimport) int __cdecl _get_errno(int*);
__declspec(dllimport) uint __stdcall GetEnvironmentVariableW(const WCHAR*, WCHAR*, uint);
static uint calls, failed;
static void __cdecl invalid(const WCHAR* e, const WCHAR* f, const WCHAR* p, uint line, word reserved)
{
    if (e || f || p || line || reserved) failed = 1;
    ++calls;
}
int entry(void)
{
    WCHAR mode[2] = {0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_MODE_TEST", mode, 2);
    if (mode[0] == '1') { _set_new_mode(2); return 60; }
    const int app_types[] = {0, 1, 2, -1, 0x418013ff};
    for (uint i = 0; i < 5; ++i) _set_app_type(app_types[i]);
    _set_app_type(1);
    if (_query_new_mode() || _set_new_mode(1) || _query_new_mode() != 1) return 21;
    if (_set_new_mode(1) != 1 || _set_new_mode(0) != 1 || _query_new_mode()) return 22;
    if (_set_invalid_parameter_handler(invalid)) return 23;
    const int invalid_modes[] = {-1, 2, 0x418013ff};
    for (uint i = 0; i < 3; ++i) {
        int error = 0;
        if (_set_new_mode(1) != (i ? 1 : 0)) return 24;
        if (_set_new_mode(invalid_modes[i]) != -1 || _query_new_mode() != 1 ||
            _get_errno(&error) || error != 22 || calls != i + 1 || failed) return 25;
    }
    if (_set_new_mode(0) != 1 || _set_invalid_parameter_handler(0) != invalid) return 26;
    return 13;
}
