typedef unsigned uint;
typedef __UINTPTR_TYPE__ word;
typedef unsigned short WCHAR;
typedef uint (__cdecl* control_fn)(uint, uint);
typedef int (__cdecl* pair_fn)(uint, uint, uint*, uint*);
typedef void (__cdecl* invalid_fn)(const WCHAR*, const WCHAR*, const WCHAR*, uint, word);
__declspec(dllimport) uint __cdecl _controlfp(uint, uint);
__declspec(dllimport) int __cdecl _controlfp_s(uint*, uint, uint);
__declspec(dllimport) int __cdecl _o__controlfp_s(uint*, uint, uint);
__declspec(dllimport) uint __cdecl _statusfp(void);
__declspec(dllimport) uint __cdecl _clearfp(void);
__declspec(dllimport) void __cdecl _fpreset(void);
__declspec(dllimport) invalid_fn __cdecl _set_invalid_parameter_handler(invalid_fn);
__declspec(dllimport) invalid_fn __cdecl _o__set_invalid_parameter_handler(invalid_fn);
__declspec(dllimport) void* __stdcall LoadLibraryW(const WCHAR*);
__declspec(dllimport) void* __stdcall GetProcAddress(void*, const char*);
__declspec(dllimport) __attribute__((returns_twice)) int __cdecl _setjmp(void*, void*);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl longjmp(void*, int);
static __attribute__((aligned(16))) unsigned long long jump[64];
static __attribute__((aligned(16))) unsigned char saved_context[1232];
static uint called, failed;
static volatile uint continued;

#if !defined(_WIN64)
__attribute__((noinline,optnone)) static void capture_context(void (__stdcall* capture)(void*))
{
    capture(saved_context);
    __asm__ volatile("" ::: "memory");
}
#endif

static void __cdecl invalid(const WCHAR* a, const WCHAR* b, const WCHAR* c, uint d, word e)
{
    ++called;
    if (a || b || c || d || e) failed = 1;
    if ((_controlfp(0x200, 0x300) & 0x300) != 0x200) failed = 2;
}

int entry(void)
{
    const uint initial = sizeof(word) == 4 ? 0x9001f : 0x8001f;
    _fpreset();
    if (_controlfp(0, 0) != initial || _statusfp() || _clearfp()) return 21;
    void* ucrt = LoadLibraryW((const WCHAR*)L"ucrtbase.dll");
    void* msvcrt = LoadLibraryW((const WCHAR*)L"msvcrt.dll");
    control_fn other = (control_fn)GetProcAddress(msvcrt, "_controlfp");
    if (!ucrt || !msvcrt || !other) return 22;
    uint output;
    for (uint rounding = 0; rounding < 4; ++rounding) {
        uint expected = initial | (rounding << 8);
        if (_controlfp_s(&output, rounding << 8, 0x300) || output != expected ||
            other(0, 0) != expected || _o__controlfp_s(&output, 0, 0) || output != expected) return 23;
    }
    _fpreset();
    if (_controlfp_s(&output, 0x20000, 0x30000) ||
        output != (sizeof(word) == 4 ? 0xa001f : 0x8001f)) return 24;
    if (_controlfp_s(&output, 0x30000, 0x30000) ||
        output != (sizeof(word) == 4 ? 0xa001f : 0x8001f)) return 35;
    _fpreset();
    const uint modes[] = {0x1000000, 0x2000000, 0x3000000, 0};
    for (uint index = 0; index < 4; ++index) {
        if (_controlfp_s(&output, modes[index], 0x3000000) || output != (initial | modes[index])) return 25;
    }
    _set_invalid_parameter_handler(invalid);
    _o__set_invalid_parameter_handler(invalid);
    if (_controlfp_s(&output, 0x80000000, 0x80000000) != 22 || called != 1 ||
        failed || output != initial || _controlfp(0, 0) != (initial | 0x200)) return 26;
    if (_o__controlfp_s(&output, 0x80000000, 0x80000000) != 22 || called != 2 || failed ||
        output != (initial | 0x200)) return 27;
    if (_controlfp_s(0, 0x100, 0x300) || (_controlfp(0, 0) & 0x300) != 0x100) return 28;
    if (sizeof(word) == 4) {
        pair_fn pair = (pair_fn)GetProcAddress(ucrt, "__control87_2");
        uint x87, sse;
        if (!pair || pair(0x200, 0x300, &x87, 0) != 1 ||
            pair(0x100, 0x300, 0, &sse) != 1 || x87 != 0x9021f || sse != 0x8011f ||
            _controlfp(0, 0) != 0x8009031f) return 29;
    }
    _fpreset();
    _controlfp(0x200, 0x300);
    if (!_setjmp(jump, 0)) {
        _controlfp(0x100, 0x300);
        longjmp(jump, 19);
    }
    if ((_controlfp(0, 0) & 0x300) != (sizeof(word) == 4 ? 0x100 : 0x200)) return 30;
    _fpreset();
    void* ntdll = LoadLibraryW((const WCHAR*)L"ntdll.dll");
    void (__stdcall* capture)(void*) = (void (__stdcall*)(void*))GetProcAddress(ntdll, "RtlCaptureContext");
    int (__stdcall* resume)(void*, int) = (int (__stdcall*)(void*, int))GetProcAddress(ntdll, "NtContinue");
    if (!capture || !resume) return 32;
    _controlfp(0x200, 0x300);
#if defined(_WIN64)
    capture(saved_context);
#else
    capture_context(capture);
#endif
    if (!continued) {
        continued = 1;
        _controlfp(0x100, 0x300);
        resume(saved_context, 0);
        return 33;
    }
    if ((_controlfp(0, 0) & 0x300) != (sizeof(word) == 4 ? 0x100 : 0x200)) return 34;
    _fpreset();
    if (_controlfp(0, 0) != initial) return 31;
    return 13;
}
