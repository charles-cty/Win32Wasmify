typedef unsigned uint;
typedef unsigned short WCHAR;
typedef void(__cdecl* handler)(void);
__declspec(dllimport) handler __cdecl msvcrt_set(handler) __asm__("?set_terminate@@YAP6AXXZP6AXXZ@Z");
__declspec(dllimport)
handler __cdecl msvcrt_unexpected_set(handler) __asm__("?set_unexpected@@YAP6AXXZP6AXXZ@Z");
__declspec(dllimport) void __cdecl msvcrt_terminate(void) __asm__("?terminate@@YAXXZ");
__declspec(dllimport) void __cdecl msvcrt_unexpected(void) __asm__("?unexpected@@YAXXZ");
__declspec(dllimport) handler __cdecl _get_terminate(void);
__declspec(dllimport) handler __cdecl _get_unexpected(void);
__declspec(dllimport) void __cdecl abort(void);
__declspec(dllimport) handler __cdecl set_terminate(handler);
__declspec(dllimport) handler __cdecl _o__get_terminate(void);
__declspec(dllimport) uint __cdecl _set_abort_behavior(uint, uint);
__declspec(dllimport) uint __stdcall GetEnvironmentVariableW(const WCHAR*, WCHAR*, uint);
__declspec(dllimport) void __stdcall ExitProcess(uint);
__declspec(dllimport) void* __stdcall GetStdHandle(uint);
__declspec(dllimport) int __stdcall WriteFile(void*, const void*, uint, uint*, void*);
__declspec(dllimport) __attribute__((returns_twice)) int __cdecl _setjmp(void*, void*);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl longjmp(void*, int);
static __attribute__((aligned(16))) unsigned long long jump[64];
static uint calls;
static void mark(char c)
{
    uint n;
    WriteFile(GetStdHandle((uint)-11), &c, 1, &n, 0);
}
static void __cdecl returning(void) { mark('H'); }
static void __cdecl exiting(void)
{
    mark('E');
    ExitProcess(17);
}
static void __cdecl escaping(void)
{
    ++calls;
    longjmp(jump, 19);
}
int entry(void)
{
    WCHAR mode[2] = {0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_MSVCRT_TERMINATE_MODE", mode, 2);
    if (mode[0] == '1')
        msvcrt_terminate();
    if (mode[0] == '2')
    {
        msvcrt_set(returning);
        msvcrt_terminate();
    }
    if (mode[0] == '3')
    {
        msvcrt_set(exiting);
        msvcrt_terminate();
    }
    if (mode[0] == '4')
    {
        msvcrt_unexpected_set(returning);
        msvcrt_set(exiting);
        msvcrt_unexpected();
    }
    if (mode[0] == '5')
        abort();
    if (mode[0] == '6')
    {
        int result = _setjmp(jump, 0);
        if (!result)
        {
            msvcrt_set(escaping);
            msvcrt_terminate();
            return 60;
        }
        if (result != 19 || calls != 1 || _get_terminate() != escaping || msvcrt_set(0) != escaping)
            return 25;
        return 13;
    }
    if (_get_terminate() || _get_unexpected())
        return 21;
    handler ucrt = _o__get_terminate();
    if (!ucrt || set_terminate(returning) != ucrt || _get_terminate())
        return 22;
    if (msvcrt_set(exiting))
        return 31;
    if (_get_terminate() != exiting)
        return 32;
    handler observed = _o__get_terminate();
    if (observed != ucrt)
        return 33;
    if (msvcrt_set(0) != exiting || _get_terminate() || _o__get_terminate() != ucrt)
        return 24;
    if (set_terminate(0) != returning || _o__get_terminate() != ucrt || _get_terminate())
        return 27;
    msvcrt_set(0);
    if (msvcrt_unexpected_set(returning) || _get_unexpected() != returning ||
        msvcrt_unexpected_set(0) != returning || _get_unexpected())
        return 26;
    return 13;
}
