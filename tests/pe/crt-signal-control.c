typedef unsigned long DWORD;
typedef void (__cdecl* handler)(int);
__declspec(dllimport) handler __cdecl signal(int, handler);
__declspec(dllimport) void** __cdecl __pxcptinfoptrs(void);
__declspec(dllimport) DWORD __stdcall GetCurrentThreadId(void);
__declspec(dllimport) void* __stdcall GetStdHandle(DWORD);
__declspec(dllimport) int __stdcall WriteFile(void*, const void*, DWORD, DWORD*, void*);
__declspec(dllimport) DWORD __stdcall GetLastError(void);
__declspec(dllimport) void __stdcall SetLastError(DWORD);
static volatile DWORD received, failed;
static DWORD main_thread, previous_thread;
static void emit(const char* text, DWORD count)
{
    DWORD written;
    if (!WriteFile(GetStdHandle((DWORD)-11), text, count, &written, 0) || written != count) failed = 1;
}
static void __cdecl on_signal(int number)
{
    const DWORD thread = GetCurrentThreadId();
    if (number != 2 || thread == main_thread || thread == previous_thread || *__pxcptinfoptrs()) failed = 2;
    previous_thread = thread;
    if (signal(2, on_signal) || signal(11, 0)) failed = 3;
    ++received;
}
int entry(void)
{
    main_thread = GetCurrentThreadId();
    if (signal(2, on_signal) || signal(11, (handler)1)) return 4;
    SetLastError(0x1234);
    emit("WANI-CONTROL-READY\r\n", 20);
    while (!received) {}
    if (GetLastError() != 0x1234) return 5;
    emit("WANI-CONTROL-AGAIN\r\n", 20);
    while (received != 2) {}
    if (failed || signal(11, 0) != (handler)1 || signal(2, 0) != on_signal) return 6;
    emit("WANI-CONTROL-PASSED\r\n", 21);
    return 0;
}
