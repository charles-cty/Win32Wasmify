typedef unsigned uint;
typedef unsigned short WCHAR;
typedef __UINTPTR_TYPE__ word;
typedef void (__cdecl* handler)(int);
typedef struct { uint code, flags; void* record; void* address; uint count; word information[15]; } Record;
typedef struct { Record* record; void* context; } Pointers;
void* memset(void* target, int value, word count)
{
    unsigned char* bytes = target;
    while (count--) *bytes++ = (unsigned char)value;
    return target;
}
__declspec(dllimport) int __cdecl _seh_filter_exe(uint, Pointers*);
__declspec(dllimport) int __cdecl _seh_filter_dll(uint, Pointers*);
__declspec(dllimport) handler __cdecl signal(int, handler);
__declspec(dllimport) int __cdecl raise(int);
__declspec(dllimport) void** __cdecl __pxcptinfoptrs(void);
__declspec(dllimport) int* __cdecl __fpecode(void);
__declspec(dllimport) void __cdecl _invalid_parameter_noinfo(void);
typedef void (__cdecl* invalid_handler)(const WCHAR*, const WCHAR*, const WCHAR*, uint, word);
__declspec(dllimport) invalid_handler __cdecl _set_invalid_parameter_handler(invalid_handler);
__declspec(dllimport) int __cdecl _get_errno(int*);
#ifndef DIRECT_ONLY
__declspec(dllimport) uint __stdcall GetEnvironmentVariableW(const WCHAR*, WCHAR*, uint);
#endif
static Pointers* expected;
static uint calls, failed, kind, nested;
static void __cdecl invalid(const WCHAR* e, const WCHAR* f, const WCHAR* p, uint line, word reserved)
{
    if (e || f || p || line || reserved) failed = 10;
    ++calls;
}
static void __cdecl callback(int number)
{
    if (number != 11 || *__pxcptinfoptrs() != expected) failed = 1;
    ++calls;
    if (nested) {
        nested = 0;
        Pointers* previous = expected;
        expected = 0;
        if (signal(11, callback) || _seh_filter_exe(0xc0000005, 0) != -1) failed = 2;
        expected = previous;
        if (*__pxcptinfoptrs() != expected) failed = 3;
    }
}
static void __cdecl floating(int number, int subtype)
{
    if (number != 8 || subtype != (int)kind || *__pxcptinfoptrs() != expected || *__fpecode() != (int)kind) failed = 4;
    ++calls;
}
static void __cdecl ordinary(int number)
{
    if (number != 15) failed = 5;
    ++calls;
}
int entry(void)
{
#ifndef DIRECT_ONLY
    WCHAR mode[2] = {0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_SEH_MODE", mode, 2);
    if (mode[0] == '1') { raise(15); return 61; }
    if (mode[0] == '2') { raise(0); return 62; }
    if (mode[0] == '3') { signal(15, ordinary); raise(15); raise(15); return 63; }
#endif
    Record record = {0xc0000005};
    Pointers pointers = {&record, 0};
    Pointers sentinel = {0};
    void** storage = __pxcptinfoptrs();
    if (*storage || __pxcptinfoptrs() != storage) return 21;
    *storage = &sentinel;
    if (_seh_filter_exe(record.code, &pointers) || _seh_filter_dll(record.code, &pointers)) return 22;
    if (signal(11, (handler)1)) return 23;
    if (_seh_filter_exe(record.code, &pointers) != -1 || _seh_filter_exe(record.code, &pointers) != -1 || calls) return 24;
    if (signal(11, callback) != (handler)1) return 25;
    expected = &pointers; nested = 1;
    if (_seh_filter_exe(0x12345678, &pointers) || calls) return 26;
    record.code = 0x12345678;
    if (_seh_filter_exe(0xc0000005, &pointers) != -1 || calls != 2 || failed || *storage != &sentinel) return 27;
    if (_seh_filter_exe(0xc0000005, &pointers) || calls != 2) return 28;
    if (signal(4, (handler)1) || _seh_filter_exe(0xc0000096, &pointers) != -1 || signal(4, 0) != (handler)1) return 29;
    const uint subtypes[] = {0x82, 0x83, 0x86, 0x81, 0x84, 0x8a, 0x85};
    *__fpecode() = 0x1234;
    for (uint i = 0; i < 7; ++i) {
        kind = subtypes[i]; expected = &pointers;
        if (signal(8, (handler)floating) || _seh_filter_exe(0xc000008d + i, &pointers) != -1 || failed || *storage != &sentinel) return 30;
        if (_seh_filter_exe(0xc000008d + i, &pointers) || *__fpecode() != 0x1234) return 31;
    }
    kind = 0x8c; expected = 0;
    if (signal(8, (handler)floating) || raise(8) || failed || *storage != &sentinel || signal(8, 0) || *__fpecode() != 0x1234) return 32;
    if (signal(11, (handler)1) || raise(11) || raise(11) || signal(11, 0) != (handler)1) return 33;
    if (signal(15, ordinary) || raise(15) || failed || signal(15, 0)) return 34;
    if (_seh_filter_dll(0xe06d7363, &pointers)) return 35;
#ifndef DIRECT_ONLY
    _set_invalid_parameter_handler(invalid);
    calls = 0;
    int error = 0;
    if (signal(0, callback) != (handler)(word)-1 || _get_errno(&error) || error != 22 || calls) return 36;
    if (raise(0) != -1 || _get_errno(&error) || error != 22 || calls != 1 || failed) return 37;
    _set_invalid_parameter_handler(0);
#endif
    *storage = 0;
    return 13;
}
