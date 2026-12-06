typedef unsigned int u32;
typedef __UINTPTR_TYPE__ uptr;
typedef void (__stdcall *Callback)(void*, u32, void*);
extern char __ImageBase;

static uptr thread_environment(void)
{
    uptr address;
#if defined(__x86_64__)
    __asm__("movq %%gs:0x30, %0" : "=r"(address));
#else
    __asm__("movl %%fs:0x18, %0" : "=r"(address));
#endif
    return address;
}

/* The loader replaces the sentinel index before any callback runs. */
u32 _tls_index = 0xfedcba98u;
__attribute__((section(".tls$AAA"), used, aligned(32)))
static unsigned char template[27] = {0x7e, 0xa5, 0x5a, 0xc3, 0x91, 0x28, 0x42, 0x16};
static volatile u32 phase;
static Callback callbacks[3];
static void __stdcall replacement(void* module, u32 reason, void* reserved);

static void require(int condition)
{
    if (!condition) __asm__ volatile("ud2");
}

static unsigned char* tls_data(void)
{
    uptr teb = thread_environment();
    uptr* slots = *(uptr**)(teb + 11 * sizeof(uptr));
    require(_tls_index != 0xfedcba98u);
    return (unsigned char*)slots[_tls_index];
}

static void __stdcall first(void* module, u32 reason, void* reserved)
{
    require(module == &__ImageBase && !reserved);
    unsigned char* data = tls_data();
    if (reason == 1) {
        require(phase == 0 && data[0] == 0x7e && data[7] == 0x16);
        require(data[8] == 0 && data[26] == 0 && ((uptr)data & 31) == 0);
        data[8] = 0x9b;
        callbacks[1] = replacement;
        phase = 1;
    } else {
        require(reason == 0 && phase == 3 && data[8] == 0x9b);
        phase = 4;
    }
}

static void __stdcall second(void* module, u32 reason, void* reserved)
{
    require(module == &__ImageBase && !reserved);
    require(tls_data()[8] == 0x9b);
    require(phase == (reason == 1 ? 1 : 4));
    phase = reason == 1 ? 2 : 5;
}

static void __stdcall replacement(void* module, u32 reason, void* reserved)
{
    second(module, reason, reserved);
    tls_data()[9] = 0xa6;
}

__attribute__((used)) static Callback callbacks[] = {first, second, 0};
struct TlsDirectory {
    uptr start, end;
    u32* index;
    Callback* callbacks;
    u32 zero_fill, characteristics;
};
__attribute__((section(".rdata$T"), used))
const struct TlsDirectory _tls_used = {
    (uptr)template, (uptr)(template + sizeof(template)), &_tls_index, callbacks, 0, 0x00600000
};

#ifdef WITH_API
#define API __declspec(dllimport) __stdcall
API void SetLastError(u32);
API u32 GetLastError(void);
API int CloseHandle(void*);
API u32 GetCurrentProcessId(void);
API u32 GetCurrentThreadId(void);
API void ExitProcess(u32);
#endif

int entry(void)
{
    uptr teb = thread_environment();
    uptr peb = *(uptr*)(teb + 12 * sizeof(uptr));
    require(*(uptr*)(peb + 2 * sizeof(uptr)) == (uptr)&__ImageBase);
    require(*(uptr*)(teb + sizeof(uptr)) > *(uptr*)(teb + 2 * sizeof(uptr)));
    require(phase == 2 && tls_data()[8] == 0x9b && tls_data()[9] == 0xa6);
#ifdef WITH_API
    volatile u32* error = (u32*)(teb + 13 * sizeof(uptr));
    SetLastError(0x9abcdef0u);
    require(*error == 0x9abcdef0u);
    *error = 0xfedcba98u;
    require(GetLastError() == 0xfedcba98u);
    require(!CloseHandle((void*)(uptr)0x12345678u));
    require(*error == 6 && GetLastError() == 6);
    require(*(uptr*)(teb + 8 * sizeof(uptr)) == GetCurrentProcessId());
    require(*(uptr*)(teb + 9 * sizeof(uptr)) == GetCurrentThreadId());
#endif
    phase = 3;
#ifdef WITH_API
    ExitProcess(13);
#endif
    return 13;
}
