#include "lifecycle.h"
API void* __stdcall CreateThread(void*, uptr, u32 (__stdcall *)(void*), void*, u32, u32*);
API void __stdcall ExitThread(u32);
API void __stdcall ExitProcess(u32);
API u32 __stdcall WaitForSingleObject(void*, u32);
API u32 __stdcall ResumeThread(void*);
API int __stdcall GetExitCodeThread(void*, u32*);
API int __stdcall CloseHandle(void*);
API void* __stdcall GetCurrentProcess(void);
API void* __stdcall GetCurrentThread(void);
API u32 __stdcall GetCurrentThreadId(void);
API int __stdcall DuplicateHandle(void*, void*, void*, void**, u32, int, u32);
API u32 __stdcall FlsAlloc(void (__stdcall *)(void*));
API int __stdcall FlsSetValue(u32, void*);
API void* __stdcall FlsGetValue(u32);
API void* __stdcall FlsGetValue2(u32);
API void __stdcall SetLastError(u32);
API u32 __stdcall GetLastError(void);
struct Critical { void* debug; int lock, recursion; void* owner; void* semaphore; uptr spin; };
API int __stdcall InitializeCriticalSectionEx(struct Critical*, u32, u32);
API void __stdcall EnterCriticalSection(struct Critical*);
API int __stdcall TryEnterCriticalSection(struct Critical*);
API void __stdcall LeaveCriticalSection(struct Critical*);
API void __stdcall DeleteCriticalSection(struct Critical*);
API u32 __stdcall SetCriticalSectionSpinCount(struct Critical*, u32);
API void* __stdcall CreateEventA(void*, int, int, const char*);
API int __stdcall SetEvent(void*);
API void* __stdcall GetProcessHeap(void);
API void* __stdcall HeapAlloc(void*, u32, uptr);
API void* __stdcall HeapReAlloc(void*, u32, void*, uptr);
API uptr __stdcall HeapSize(void*, u32, void*);
API int __stdcall HeapFree(void*, u32, void*);
struct Startup {
    u32 cb;
    void* reserved; void* desktop; void* title;
    u32 x, y, width, height, columns, rows, fill, flags;
    unsigned short show, reserved_bytes;
    void* reserved_data; void* input; void* output; void* error;
};
API void __stdcall GetStartupInfoW(struct Startup*);
API void __stdcall GetStartupInfoA(struct Startup*);
API char* __stdcall GetEnvironmentStringsA(void);
API unsigned short* __stdcall GetEnvironmentStringsW(void);
API int __stdcall FreeEnvironmentStringsA(char*);
API int __stdcall FreeEnvironmentStringsW(unsigned short*);
API const char* __stdcall GetCommandLineA(void);
API const unsigned short* __stdcall GetCommandLineW(void);
API void* __stdcall LoadLibraryA(const char*);
API void* __stdcall GetModuleHandleA(const char*);
API void* __stdcall GetProcAddress(void*, const char*);
API void __stdcall FreeLibraryAndExitThread(void*, u32);

#ifdef THREAD_DLL
__declspec(dllexport) u32 __stdcall worker(void* argument)
{
    require(argument == (void*)(uptr)0x9137);
    FreeLibraryAndExitThread(GetModuleHandleA("thread-plugin.dll"), 47);
    __builtin_trap();
}
int __stdcall DllMain(void* module, u32 reason, void* reserved)
{
    (void)module;
    (void)reserved;
    typedef void (*Recorder)(u32);
    Recorder record = (Recorder)GetProcAddress(GetModuleHandleA(0), "record");
    require(record != 0);
    record(reason);
    return 1;
}
#else
static u32 primary, slot;
static void* primary_handle;
static volatile u32 cleaned, dll_attached, dll_detached;
static volatile u32 primary_detached;
static struct {u32 before; struct Critical value; u32 after;} critical;
static void* attempted;
static unsigned char* heap_bytes;
#if THREAD_MODE == 7
static const char* command_a;
static const unsigned short* command_w;
static char* environment_a;
static unsigned short* environment_w;
static void check_command_line(void)
{
    require(GetCommandLineA() == command_a && GetCommandLineW() == command_w);
    uptr a = 0, w = 0;
    while (command_a[a] && a < 32768) ++a;
    while (command_w[w] && w < 32768) ++w;
    require(a && a < 32768 && w && w < 32768);
    a = 0; w = 0;
    while (environment_a[a] && a < 65536) { while (environment_a[a] && a < 65536) ++a; ++a; }
    while (environment_w[w] && w < 65536) { while (environment_w[w] && w < 65536) ++w; ++w; }
    require(a < 65536 && w < 65536);
}
#endif
u32 _tls_index = ~0u;
__attribute__((section(".tls$AAA"), used)) static unsigned char template[4] = {0x91, 0x37};

__declspec(dllexport) void __stdcall tls_callback(void* module, u32 reason, void* reserved)
{
    (void)reserved;
    require(module == &__ImageBase);
    if (reason == 1 || reason == 2) {
        require(local_tls()[0] == 0x91 && local_tls()[1] == 0x37 && !local_tls()[2]);
        local_tls()[2] = reason == 1 ? 63 : 29;
    } else {
        require(local_tls()[2] == (GetCurrentThreadId() == primary ? 63 : 29));
        if (reason == 3 && GetCurrentThreadId() == primary) ++primary_detached;
    }
}
__attribute__((used)) static Callback callbacks[] = {tls_callback, 0};
__attribute__((section(".rdata$T"), used)) const struct TlsDirectory _tls_used = {
    (uptr)template, (uptr)(template + sizeof(template)), &_tls_index, callbacks, 0, 0
};

__declspec(dllexport) void record(u32 reason)
{
    if (reason == 1) ++dll_attached;
    if (reason == 0) ++dll_detached;
}

__declspec(dllexport) void __stdcall cleanup(void* value)
{
    require(FlsGetValue(slot) == value && local_tls()[2] == (GetCurrentThreadId() == primary ? 63 : 29));
    if (GetCurrentThreadId() == primary) require(value == (void*)(uptr)11);
    else {
        require(value == (void*)(uptr)23);
        ++cleaned;
    }
}

__declspec(dllexport) u32 __stdcall worker(void* argument)
{
    require(argument == (void*)(uptr)0x9137 && GetCurrentThreadId() != primary && local_tls()[2] == 29);
    require(!FlsGetValue(slot) && FlsSetValue(slot, (void*)(uptr)23));
    SetLastError(0x7139);
    require(FlsGetValue2(slot) == (void*)(uptr)23 && GetLastError() == 0x7139);
#if THREAD_MODE == 6
    require(!TryEnterCriticalSection(&critical.value));
    require(SetEvent(attempted));
    EnterCriticalSection(&critical.value);
    require(critical.value.recursion == 1 && critical.value.owner == (void*)(uptr)GetCurrentThreadId());
    require(TryEnterCriticalSection(&critical.value) && critical.value.recursion == 2);
    LeaveCriticalSection(&critical.value);
    LeaveCriticalSection(&critical.value);
#endif
#if THREAD_MODE == 7
    check_command_line();
    require(heap_bytes[0] == 0x91 && heap_bytes[16] == 0x37);
    heap_bytes = HeapReAlloc(GetProcessHeap(), 8, heap_bytes, 131073);
    require(heap_bytes && heap_bytes[0] == 0x91 && heap_bytes[16] == 0x37);
    for (uptr offset = 17; offset < 131073; offset += 4096) require(heap_bytes[offset] == 0);
    heap_bytes[131072] = 0x71;
#endif
#if THREAD_MODE == 2
    u32 code;
    require(WaitForSingleObject(primary_handle, ~0u) == 0);
    require(GetExitCodeThread(primary_handle, &code) && code == 17);
    require(primary_detached == 1);
    return 43;
#elif THREAD_MODE == 1
    ExitThread(41);
#elif THREAD_MODE == 3
    ExitProcess(53);
#elif THREAD_MODE == 5
    FreeLibraryAndExitThread(GetModuleHandleA(0), 49);
#endif
    return 37;
}

int entry(void)
{
    struct { uptr before; struct Startup value; uptr after; } startup;
    startup.before = 0x9137; startup.after = 0x7139;
    GetStartupInfoW(&startup.value);
    require(startup.value.cb == sizeof(startup.value) && startup.before == 0x9137 && startup.after == 0x7139);
    if (startup.value.desktop) { volatile unsigned short first = ((unsigned short*)startup.value.desktop)[0]; (void)first; }
    if (startup.value.title) { volatile unsigned short first = ((unsigned short*)startup.value.title)[0]; (void)first; }
    GetStartupInfoA(&startup.value);
    require(startup.value.cb == sizeof(startup.value) && startup.before == 0x9137 && startup.after == 0x7139);
    primary = GetCurrentThreadId();
    require(local_tls()[2] == 63);
    slot = FlsAlloc(cleanup);
    require(slot != ~0u && FlsSetValue(slot, (void*)(uptr)11));
    SetLastError(0x7139);
    require(FlsGetValue2(slot) == (void*)(uptr)11 && GetLastError() == 0x7139);
    require(!FlsGetValue2(0) && GetLastError() == 0x7139);
    require(!FlsGetValue2(4080) && GetLastError() == 0x7139);
    require(!FlsGetValue2(~0u) && GetLastError() == 0x7139);
#if THREAD_MODE == 7
    command_a = GetCommandLineA();
    command_w = GetCommandLineW();
    environment_a = GetEnvironmentStringsA();
    environment_w = GetEnvironmentStringsW();
    require(command_a && command_w && environment_a && environment_w);
    check_command_line();
    void* heap = GetProcessHeap();
    void* empty = HeapAlloc(heap, 0, 0);
    require(empty && HeapSize(heap, 0, empty) == 0 && HeapFree(heap, 0, empty));
    heap_bytes = HeapAlloc(heap, 8, 17);
    require(heap_bytes && HeapSize(heap, 0, heap_bytes) == 17 && !heap_bytes[0] && !heap_bytes[16]);
    heap_bytes[0] = 0x91;
    heap_bytes[16] = 0x37;
#endif
#if THREAD_MODE == 6
    critical.before = 0x9137;
    critical.after = 0x7139;
    attempted = CreateEventA(0, 0, 0, 0);
    require(attempted != 0);
    require(!InitializeCriticalSectionEx(&critical.value, 4000, 0x11000000) && GetLastError() == 87);
    SetLastError(0x7139);
    require(InitializeCriticalSectionEx(&critical.value, 4000, 0x01000000) && GetLastError() == 0x7139);
    require(critical.value.lock == -1 && critical.value.recursion == 0 && !critical.value.owner);
    require(SetCriticalSectionSpinCount(&critical.value, 29) == 4000);
    require(critical.value.spin == 0x0100001d);
    EnterCriticalSection(&critical.value);
    require(TryEnterCriticalSection(&critical.value) && critical.value.recursion == 2);
#endif
    typedef u32 (__stdcall *Worker)(void*);
    Worker target = worker;
#if THREAD_MODE == 2
    void* process = GetCurrentProcess();
    require(DuplicateHandle(process, GetCurrentThread(), process, &primary_handle, 0, 0, 2));
#elif THREAD_MODE == 4
    void* library = LoadLibraryA("thread-plugin.dll");
    require(library && dll_attached == 1);
#if defined(__x86_64__)
    target = (Worker)GetProcAddress(library, "worker");
#else
    target = (Worker)GetProcAddress(library, "worker@4");
#endif
    require(target != 0);
#endif
    u32 id, code;
    void* thread = CreateThread(0, 0, target, (void*)(uptr)0x9137, 4, &id);
    require(thread && id != primary && WaitForSingleObject(thread, 0) == 258);
    require(GetExitCodeThread(thread, &code) && code == 259 && ResumeThread(thread) == 1);
#if THREAD_MODE == 6
    require(WaitForSingleObject(attempted, ~0u) == 0);
    LeaveCriticalSection(&critical.value);
    require(critical.value.recursion == 1 && WaitForSingleObject(thread, 0) == 258);
    LeaveCriticalSection(&critical.value);
#endif
#if THREAD_MODE == 2
    ExitThread(17);
#endif
    require(WaitForSingleObject(thread, ~0u) == 0 && GetExitCodeThread(thread, &code));
#if THREAD_MODE == 1
    require(code == 41 && cleaned == 1);
#elif THREAD_MODE == 4
    require(code == 47 && dll_detached == 1 && !GetModuleHandleA("thread-plugin.dll"));
#elif THREAD_MODE == 5
    require(code == 49 && cleaned == 1);
#else
    require(code == 37 && cleaned == 1);
#endif
    require(FlsGetValue(slot) == (void*)(uptr)11 && CloseHandle(thread));
#if THREAD_MODE == 7
    require(heap_bytes[0] == 0x91 && heap_bytes[16] == 0x37 && heap_bytes[131072] == 0x71);
    require(HeapSize(GetProcessHeap(), 0, heap_bytes) == 131073);
    heap_bytes = HeapReAlloc(GetProcessHeap(), 0x18, heap_bytes, 17);
    require(heap_bytes && heap_bytes[0] == 0x91 && heap_bytes[16] == 0x37);
    require(HeapSize(GetProcessHeap(), 0, heap_bytes) == 17 && HeapFree(GetProcessHeap(), 0, heap_bytes));
    require(FreeEnvironmentStringsA(environment_a) && FreeEnvironmentStringsW(environment_w));
    environment_a = GetEnvironmentStringsA(); environment_w = GetEnvironmentStringsW();
    require(environment_a && environment_w); check_command_line();
    require(FreeEnvironmentStringsA(environment_a) && FreeEnvironmentStringsW(environment_w));
#endif
#if THREAD_MODE == 6
    require(critical.before == 0x9137 && critical.after == 0x7139 && CloseHandle(attempted));
    DeleteCriticalSection(&critical.value);
    require(InitializeCriticalSectionEx(&critical.value, 0, 0x10000000));
    require(critical.value.debug != 0 && critical.value.debug != (void*)(uptr)~(uptr)0);
    require(*(uptr*)((unsigned char*)critical.value.debug + sizeof(uptr)) == (uptr)&critical.value);
    DeleteCriticalSection(&critical.value);
    require(critical.before == 0x9137 && critical.after == 0x7139);
#endif
    return 13;
}
#endif
