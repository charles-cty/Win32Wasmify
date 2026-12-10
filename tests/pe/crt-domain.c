typedef unsigned uint;
typedef __UINTPTR_TYPE__ word;
typedef unsigned short WCHAR;
typedef void (__cdecl* invalid_handler)(const WCHAR*, const WCHAR*, const WCHAR*, uint, word);
__declspec(dllimport) int* __cdecl _errno(void);
__declspec(dllimport) int* __cdecl _o__errno(void);
__declspec(dllimport) int __cdecl _set_errno(int);
__declspec(dllimport) int __cdecl _get_errno(int*);
__declspec(dllimport) int __cdecl _o__set_errno(int);
__declspec(dllimport) int __cdecl _set_new_mode(int);
__declspec(dllimport) int __cdecl _o__set_new_mode(int);
__declspec(dllimport) int __cdecl _query_new_mode(void);
__declspec(dllimport) invalid_handler __cdecl _set_invalid_parameter_handler(invalid_handler);
__declspec(dllimport) invalid_handler __cdecl _o__set_invalid_parameter_handler(invalid_handler);
__declspec(dllimport) invalid_handler __cdecl _get_invalid_parameter_handler(void);
__declspec(dllimport) invalid_handler __cdecl _o__get_invalid_parameter_handler(void);
__declspec(dllimport) void __cdecl _o_qsort(void*, word, word, int(__cdecl*)(const void*, const void*));
__declspec(dllimport) int __cdecl _configthreadlocale(int);
__declspec(dllimport) int __cdecl _o__configthreadlocale(int);
__declspec(dllimport) __attribute__((returns_twice)) int __cdecl _setjmp(void*, void*);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl longjmp(void*, int);
__declspec(dllimport) uint __stdcall GetEnvironmentVariableW(const WCHAR*, WCHAR*, uint);
static __attribute__((aligned(16))) unsigned long long jump[64];
static uint called, failed, escaping;
static int* application_errno;
static int* system_errno;
static void __cdecl app_invalid(const WCHAR* a, const WCHAR* b, const WCHAR* c, uint d, word e)
{
    failed = 1;
}
static void __cdecl os_invalid(const WCHAR* a, const WCHAR* b, const WCHAR* c, uint d, word e)
{
    ++called;
    if (a || b || c || d || e || _errno() != system_errno ||
        _get_invalid_parameter_handler() != os_invalid) failed = 2;
    if (_set_new_mode(1) != 0 || _query_new_mode() != 1) failed = 3;
    _set_errno(93);
    if (escaping) longjmp(jump, 17);
}
static int __cdecl compare(const void* a, const void* b)
{
    ++called;
    if (_errno() != application_errno || _get_invalid_parameter_handler() != app_invalid ||
        _query_new_mode() != 1) failed = 4;
    if (_o__set_new_mode(0) != 0 || _errno() != application_errno) failed = 5;
    if (escaping) longjmp(jump, 19);
    return *(const int*)a - *(const int*)b;
}
int entry(void)
{
    WCHAR mode[2] = {0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_DOMAIN_MODE", mode, 2);
    application_errno = _errno();
    system_errno = _o__errno();
    if (application_errno == system_errno) return 21;
    _set_errno(81);
    _o__set_errno(92);
    if (*application_errno != 81 || *system_errno != 92) return 22;
    _set_invalid_parameter_handler(app_invalid);
    _o__set_invalid_parameter_handler(os_invalid);
    if (_get_invalid_parameter_handler() != app_invalid ||
        _o__get_invalid_parameter_handler() != os_invalid) return 23;
    _set_new_mode(1);
    _o__set_new_mode(0);
    if (_query_new_mode() != 1 || _o__set_new_mode(0) != 0) return 24;
    int app_locale = _configthreadlocale(0), os_locale = _o__configthreadlocale(0);
    _configthreadlocale(1);
    _o__configthreadlocale(2);
    if (_configthreadlocale(0) != 1 || _o__configthreadlocale(0) != 2) return 25;
    _configthreadlocale(app_locale);
    _o__configthreadlocale(os_locale);
    called = 0;
    escaping = mode[0] == '1';
    int saved = _setjmp(jump, __builtin_frame_address(0));
    if (!saved) {
        if (_o__set_new_mode(2) != -1) return 26;
        if (escaping) return 27;
    } else if (saved != 17) return 28;
    if (called != 1) return 41;
    if (failed) return 42 + failed;
    if (_errno() != application_errno) return 48;
    if (*application_errno != 81) return 49;
    if (*system_errno != 93) return 50;
    if (_query_new_mode() != 1 || _o__set_new_mode(0) != 1) return 30;
    called = 0;
    escaping = mode[0] == '2';
    int array[] = {3, 1, 2};
    saved = _setjmp(jump, 0);
    if (!saved) {
        _o_qsort(array, 3, sizeof(int), compare);
        if (escaping) return 31;
    } else if (saved != 19) return 32;
    if (!called || failed || _errno() != application_errno || _o__set_new_mode(0) != 0) return 33;
    if (!escaping && (array[0] != 1 || array[1] != 2 || array[2] != 3)) return 34;
    _set_invalid_parameter_handler(0);
    _o__set_invalid_parameter_handler(0);
    return 13;
}
