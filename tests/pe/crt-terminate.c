typedef unsigned uint;
typedef unsigned short WCHAR;
typedef void(__cdecl* handler)(void);
typedef void(__cdecl* signal_handler)(int);
__declspec(dllimport) handler __cdecl set_terminate(handler);
__declspec(dllimport) handler __cdecl _get_terminate(void);
__declspec(dllimport) handler __cdecl _o_set_terminate(handler);
__declspec(dllimport) handler __cdecl _o__get_terminate(void);
__declspec(dllimport) int* __cdecl _errno(void);
__declspec(dllimport) int* __cdecl _o__errno(void);
__declspec(dllimport) handler __cdecl set_unexpected(handler);
__declspec(dllimport) handler __cdecl _get_unexpected(void);
__declspec(dllimport) void __cdecl terminate(void);
__declspec(dllimport) void __cdecl _o_terminate(void);
__declspec(dllimport) void __cdecl __std_terminate(void);
__declspec(dllimport) void __cdecl unexpected(void);
__declspec(dllimport) void __cdecl abort(void);
__declspec(dllimport) uint __cdecl _set_abort_behavior(uint, uint);
__declspec(dllimport) signal_handler __cdecl signal(int, signal_handler);
__declspec(dllimport) uint __stdcall GetEnvironmentVariableW(const WCHAR*, WCHAR*, uint);
__declspec(dllimport) void __stdcall ExitProcess(uint);
__declspec(dllimport) void* __stdcall GetStdHandle(uint);
__declspec(dllimport) int __stdcall WriteFile(void*, const void*, uint, uint*, void*);
__declspec(dllimport) __attribute__((returns_twice)) int __cdecl _setjmp(void*, void*);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl longjmp(void*, int);
static __attribute__((aligned(16))) unsigned long long jump[64];
static uint calls, failed;
static int* system_errno;
static void mark(char c)
{
    uint written;
    WriteFile(GetStdHandle((uint)-11), &c, 1, &written, 0);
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
static void __cdecl raised(int number) { mark(number == 22 ? 'S' : '?'); }
static void __cdecl signal_escape(int number)
{
    if (number != 22)
        failed = 1;
    escaping();
}
static void __cdecl change_behavior(int number)
{
    raised(number);
    _set_abort_behavior(0, 2);
}
static void __cdecl system_exiting(void)
{
    if (_errno() != system_errno || _get_terminate() != system_exiting)
        ExitProcess(62);
    exiting();
}
static void __cdecl system_escaping(void)
{
    if (_errno() != system_errno || _get_terminate() != system_escaping)
        failed = 1;
    escaping();
}
int entry(void)
{
    WCHAR text[3] = {0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_TERMINATE_MODE", text, 3);
    uint mode = text[0] - '0';
    if (text[1])
        mode = mode * 10 + text[1] - '0';
    if (mode == 0)
    {
        if (_get_terminate() != abort || _get_unexpected() != terminate)
            return 21;
        if (set_terminate(returning) != abort || _get_terminate() != returning ||
            set_terminate(0) != returning || _get_terminate() != abort)
            return 22;
        if (set_unexpected(returning) != terminate || _get_unexpected() != returning ||
            set_unexpected(0) != returning || _get_unexpected() != terminate)
            return 23;
        uint previous = _set_abort_behavior(0, 0);
        if (previous != 2 || _set_abort_behavior(0x418013ff, 0xff00ff00) != previous)
            return 24;
        uint expected = (previous & ~0xff00ff00) | (0x418013ff & 0xff00ff00);
        if (_set_abort_behavior(0, 0) != expected || _set_abort_behavior(previous, (uint)-1) != expected)
            return 25;
        return 13;
    }
    _set_abort_behavior(0, 1);
    if (mode == 1)
        _o_terminate();
    if (mode == 2)
    {
        set_terminate(returning);
        terminate();
    }
    if (mode == 3)
    {
        set_terminate(exiting);
        terminate();
    }
    if (mode == 4)
        abort();
    if (mode == 5)
    {
        signal(22, (signal_handler)1);
        abort();
    }
    if (mode == 6)
    {
        signal(22, raised);
        abort();
    }
    if (mode == 7)
    {
        _set_abort_behavior(0, 2);
        abort();
    }
    if (mode == 8)
    {
        _set_abort_behavior(0, 2);
        signal(22, raised);
        abort();
    }
    if (mode == 9)
    {
        set_unexpected(returning);
        set_terminate(exiting);
        unexpected();
    }
    if (mode == 10)
    {
        set_unexpected(exiting);
        unexpected();
    }
    if (mode == 11)
        unexpected();
    if (mode == 12 || mode == 13 || mode == 14)
    {
        int value = _setjmp(jump, 0);
        if (!value)
        {
            if (mode == 12)
            {
                set_terminate(escaping);
                terminate();
            }
            if (mode == 13)
            {
                set_unexpected(escaping);
                unexpected();
            }
            signal(22, signal_escape);
            abort();
            return 60;
        }
        if (value != 19 || calls != 1 || failed)
            return 26;
        if (mode == 12 && (_get_terminate() != escaping || set_terminate(0) != escaping))
            return 27;
        if (mode == 13 && (_get_unexpected() != escaping || set_unexpected(0) != escaping))
            return 28;
        if (mode == 14 && signal(22, 0))
            return 29;
        return 13;
    }
    if (mode == 15)
    {
        signal(22, change_behavior);
        abort();
    }
    if (mode == 16)
    {
        _set_abort_behavior(0, 2);
        _get_terminate()();
    }
    if (mode == 17)
    {
        set_terminate(exiting);
        __std_terminate();
    }
    if (mode == 18)
    {
        handler initial = _get_terminate();
        if (initial != _o__get_terminate())
            return 31;
        if (set_terminate(returning) != initial || _o__get_terminate() != initial)
            return 32;
        if (_o_set_terminate(exiting) != initial || _get_terminate() != returning)
            return 33;
        if (set_terminate(0) != returning || _get_terminate() != initial || _o__get_terminate() != exiting)
            return 34;
        if (_o_set_terminate(0) != exiting || _o__get_terminate() != initial)
            return 35;
        return 13;
    }
    if (mode == 19)
    {
        system_errno = _o__errno();
        set_terminate(returning);
        _o_set_terminate(system_exiting);
        _o_terminate();
    }
    if (mode == 20)
    {
        _set_abort_behavior(0, 2);
        set_terminate(exiting);
        _o_set_terminate(returning);
        _o_terminate();
    }
    if (mode == 21)
    {
        int* app_errno = _errno();
        system_errno = _o__errno();
        _o_set_terminate(system_escaping);
        int value = _setjmp(jump, __builtin_frame_address(0));
        if (!value)
        {
            _o_terminate();
            return 63;
        }
        if (value != 19 || calls != 1 || failed || _errno() != app_errno)
            return 36;
        return 13;
    }
    return 61;
}
