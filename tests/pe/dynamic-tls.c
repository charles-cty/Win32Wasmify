typedef unsigned int DWORD;
typedef __UINTPTR_TYPE__ word;
#define IMPORT __declspec(dllimport)
IMPORT DWORD __stdcall TlsAlloc(void);
IMPORT int __stdcall TlsFree(DWORD);
IMPORT void* __stdcall TlsGetValue(DWORD);
IMPORT int __stdcall TlsSetValue(DWORD, void*);
IMPORT DWORD __stdcall GetLastError(void);
IMPORT void __stdcall SetLastError(DWORD);
IMPORT int __stdcall IsDebuggerPresent(void);
typedef void (__stdcall *Destructor)(void*);
IMPORT DWORD __stdcall FlsAlloc(Destructor);
IMPORT int __stdcall FlsFree(DWORD);
IMPORT void* __stdcall FlsGetValue(DWORD);
IMPORT int __stdcall FlsSetValue(DWORD, void*);
typedef int (__cdecl *Handler)(void*);
IMPORT void __cdecl __setusermatherr(Handler);
static volatile int called;
static DWORD fls_index;
static volatile int cleaned;
static volatile int bad_cleanup;

static void __stdcall destructor(void* value)
{
    ++cleaned;
    if (FlsGetValue(fls_index) || GetLastError() || (word)value != (cleaned == 1 ? 17u : 99u)) bad_cleanup = 1;
    if (cleaned == 1 && !FlsSetValue(fls_index, (void*)(word)99)) bad_cleanup = 1;
}

static int check_fls(void)
{
    if (FlsGetValue(0) || GetLastError() != 87 || FlsSetValue(4080, 0) || GetLastError() != 87) return 31;
    SetLastError(555);
    fls_index = FlsAlloc(destructor);
    if (!fls_index || fls_index == ~0u || GetLastError() != 555) return 32;
    if (FlsGetValue(fls_index) || GetLastError()) return 33;
    SetLastError(555);
    if (!FlsSetValue(fls_index, (void*)(word)17) || GetLastError() != 555 ||
        !FlsFree(fls_index) || cleaned != 2 || bad_cleanup) return 34;
    if (FlsFree(fls_index) || GetLastError() != 87) return 35;
    const unsigned long long pattern = 0xfedcba9876543210ULL;
    word value = (word)pattern;
    if (!FlsSetValue(fls_index, (void*)value) || (word)FlsGetValue(fls_index) != value || GetLastError()) return 36;
    DWORD reused = FlsAlloc(0);
    if (reused != fls_index || (word)FlsGetValue(reused) != value) return 37;
    if (!FlsFree(reused) || FlsGetValue(reused) || GetLastError()) return 38;
    SetLastError(555);
    if (!FlsSetValue(4079, (void*)value) || GetLastError() != 555 ||
        (word)FlsGetValue(4079) != value || GetLastError()) return 39;
    return FlsSetValue(4079, 0) ? 0 : 40;
}

static int __cdecl handler(void* record)
{
    ++called;
    return record != 0;
}

int entry(void)
{
    unsigned char* peb;
#ifdef __x86_64__
    __asm__("movq %%gs:0x60,%0" : "=r"(peb));
#else
    __asm__("movl %%fs:0x30,%0" : "=r"(peb));
#endif
    unsigned char saved = peb[2];
    SetLastError(555);
    peb[2] = 1;
    int present = IsDebuggerPresent();
    peb[2] = 0;
    int absent = IsDebuggerPresent();
    peb[2] = saved;
    if (present != 1 || absent || GetLastError() != 555) return 20;
    __setusermatherr(handler);
    __setusermatherr(0);
    SetLastError(555);
    DWORD index = TlsAlloc();
    if (index == ~0u || GetLastError() != 555 || called) return 21;
    if (TlsGetValue(index) || GetLastError()) return 22;
    word value = (word)0x1234567887654321ULL;
    SetLastError(555);
    if (!TlsSetValue(index, (void*)value) || GetLastError() != 555) return 23;
    if ((word)TlsGetValue(index) != value || GetLastError()) return 24;
    if (!TlsFree(index) || TlsGetValue(index) || GetLastError()) return 25;
    if (TlsFree(index) || GetLastError() != 87) return 26;
    DWORD next = TlsAlloc();
    if (next != index || TlsGetValue(next) || GetLastError()) return 27;
    if (TlsGetValue(1088) || GetLastError() != 87) return 28;
    if (TlsSetValue(~0u, (void*)value) || GetLastError() != 87) return 29;
    if (!TlsFree(next)) return 30;
    int fls = check_fls();
    return fls ? fls : 13;
}
