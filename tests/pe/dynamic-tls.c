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
typedef int (__cdecl *Handler)(void*);
IMPORT void __cdecl __setusermatherr(Handler);
static volatile int called;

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
    return TlsFree(next) ? 13 : 30;
}
