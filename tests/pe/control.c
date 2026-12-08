/* SPDX-License-Identifier: Apache-2.0 */
typedef unsigned long DWORD;
typedef int BOOL;
typedef void* HANDLE;
typedef unsigned long long ULONG64;
#define WINAPI __stdcall
#define IMPORT __declspec(dllimport)
IMPORT DWORD WINAPI GetCurrentThreadId(void);
IMPORT DWORD WINAPI GetCurrentProcessId(void);
IMPORT DWORD WINAPI GetLastError(void);
IMPORT void WINAPI SetLastError(DWORD);
IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void*, DWORD, DWORD*, void*);
IMPORT BOOL WINAPI SetConsoleCtrlHandler(BOOL (WINAPI*)(DWORD), BOOL);

static volatile DWORD received, failure, order;
static DWORD main_thread;
static DWORD main_process;
static DWORD previous_thread;
static ULONG64 main_teb;

static ULONG64 current_teb(void)
{
#ifdef _WIN64
    ULONG64 result;
    __asm__("movq %%gs:0x30,%0" : "=r"(result));
    return result;
#else
    DWORD result;
    __asm__("movl %%fs:0x18,%0" : "=r"(result));
    return result;
#endif
}

static void emit(const char* text, DWORD bytes)
{
    DWORD written;
    if (!WriteFile(GetStdHandle((DWORD)-11), text, bytes, &written, 0) || written != bytes) failure = 1;
}

__declspec(dllexport) BOOL WINAPI first(DWORD event)
{
    if (event || order != 1 || GetLastError() != 0x456u) failure = 2;
    order = 2;
    ++received;
    return 1;
}

__declspec(dllexport) BOOL WINAPI second(DWORD event)
{
    const ULONG64 teb = current_teb();
    const DWORD thread = GetCurrentThreadId();
    if (event || order || thread == main_thread || thread == previous_thread || teb == main_teb || GetLastError()) failure = 3;
#ifdef _WIN64
    if (((volatile ULONG64*)(__UINTPTR_TYPE__)teb)[8] != main_process) failure = 9;
#else
    if (((volatile DWORD*)(__UINTPTR_TYPE__)teb)[8] != main_process) failure = 9;
#endif
    previous_thread = thread;
    SetLastError(0x456u);
    order = 1;
    return 0;
}

int entry(void)
{
    main_thread = GetCurrentThreadId();
    main_process = GetCurrentProcessId();
    main_teb = current_teb();
    if (!SetConsoleCtrlHandler(first, 1) || !SetConsoleCtrlHandler(second, 1)) return 4;
    SetLastError(0x123u);
    emit("WANI-CONTROL-READY\r\n", 20);
    while (!received) {}
    if (order != 2 || GetLastError() != 0x123u || current_teb() != main_teb) return 5;
    order = 0;
    emit("WANI-CONTROL-AGAIN\r\n", 20);
    while (received != 2) {}
    if (failure || order != 2) return 6;
    if (!SetConsoleCtrlHandler(second, 0) || !SetConsoleCtrlHandler(first, 0)) return 7;
    emit("WANI-CONTROL-PASSED\r\n", 21);
    return failure ? 8 : 0;
}
