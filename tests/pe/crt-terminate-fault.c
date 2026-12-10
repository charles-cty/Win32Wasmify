typedef unsigned uint;
typedef unsigned short WCHAR;
typedef __UINTPTR_TYPE__ word;
typedef void (__cdecl* handler)(void);
__declspec(dllimport) handler __cdecl set_terminate(handler);
__declspec(dllimport) handler __cdecl _o_set_terminate(handler);
__declspec(dllimport) void __cdecl terminate(void);
__declspec(dllimport) void __cdecl _o_terminate(void);
__declspec(dllimport) uint __cdecl _set_abort_behavior(uint, uint);
__declspec(dllimport) uint __stdcall GetEnvironmentVariableW(const WCHAR*, WCHAR*, uint);
__declspec(dllimport) void __stdcall RaiseException(uint, uint, uint, const word*);
__declspec(dllimport) void* __stdcall SetUnhandledExceptionFilter(void*);
__declspec(dllimport) void __stdcall ExitProcess(uint);

static void __cdecl faulting(void)
{
    RaiseException(0xe0421380, 0, 0, 0);
}

static long __stdcall outer_filter(void* pointers)
{
    ExitProcess(61);
    return 0;
}

int entry(void)
{
    WCHAR mode[2] = {0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_TERMINATE_FAULT", mode, 2);
    SetUnhandledExceptionFilter((void*)outer_filter);
    _set_abort_behavior(0, 2);
    if (mode[0] == '1')
    {
        _o_set_terminate(faulting);
        _o_terminate();
    }
    else
    {
        set_terminate(faulting);
        terminate();
    }
    return 62;
}
