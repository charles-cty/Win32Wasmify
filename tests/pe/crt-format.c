typedef unsigned uint;
typedef __UINTPTR_TYPE__ word;
typedef unsigned short WCHAR;
typedef unsigned long long u64;
int _fltused;
typedef int (__cdecl* common_fn)(u64, void*, const void*, void*, void*);
typedef void (__cdecl* invalid_fn)(const WCHAR*, const WCHAR*, const WCHAR*, uint, word);
typedef invalid_fn (__cdecl* handler_fn)(invalid_fn);
__declspec(dllimport) void* __stdcall LoadLibraryW(const WCHAR*);
__declspec(dllimport) void* __stdcall GetProcAddress(void*, const char*);
static void* stream;
static uint invalid_calls;
static void __cdecl invalid(const WCHAR* a, const WCHAR* b, const WCHAR* c, uint d, word e)
{
    if (!a && !b && !c && !d && !e) ++invalid_calls;
}
static int print(common_fn function, const char* format, ...)
{
    __builtin_va_list arguments;
    __builtin_va_start(arguments, format);
    int result = function(0, stream, format, 0, arguments);
    __builtin_va_end(arguments);
    return result;
}
int entry(void)
{
    void* module = LoadLibraryW((const WCHAR*)L"ucrtbase.dll");
    if (!module) return 21;
    common_fn common = (common_fn)GetProcAddress(module, "__stdio_common_vfprintf");
    common_fn positional = (common_fn)GetProcAddress(module, "__stdio_common_vfprintf_p");
    common_fn secure = (common_fn)GetProcAddress(module, "__stdio_common_vfprintf_s");
    common_fn private_common = (common_fn)GetProcAddress(module, "_o___stdio_common_vfprintf");
    void* (__cdecl* iob)(uint) = (void* (__cdecl*)(uint))GetProcAddress(module, "__acrt_iob_func");
    int (__cdecl* flush)(void*) = (int (__cdecl*)(void*))GetProcAddress(module, "fflush");
    int (__cdecl* count_policy)(int) = (int (__cdecl*)(int))GetProcAddress(module, "_set_printf_count_output");
    handler_fn set = (handler_fn)GetProcAddress(module, "_set_invalid_parameter_handler");
    handler_fn private_set = (handler_fn)GetProcAddress(module, "_o__set_invalid_parameter_handler");
    if (!common || !positional || !secure || !private_common || !iob || !flush || !count_policy || !set || !private_set) return 22;
    stream = iob(1);
    set(invalid);
    private_set(invalid);
    word native = sizeof(word) == 4 ? 0x80000001 : (word)0x100000001ULL;
    int result = print(common, "%ld|%Iu|%I64d|%u|%.2f|%s|%ls|%.2Lf|%d|%p\n",
        (long)-7, native, (long long)-4294967297LL, 4000000001u, 1.25,
        "abc", (const WCHAR*)L"wide", (long double)1.25, 19, (void*)(word)0x81401234);
    if (result != (sizeof(word) == 4 ? 68 : 76)) return 23;
    if (print(positional, "%2$*1$d:%3$.2f:%4$s\n", 4, -7, 1.25, "abc") != 14) return 24;
    int written = 97;
    count_policy(0);
    if (print(common, "%n", &written) != -1 || written != 97 || invalid_calls != 1) return 25;
    count_policy(1);
    if (print(common, "n:%n\n", &written) != 3 || written != 2) return 26;
    written = 97;
    int private_result = print(private_common, "%n", &written);
    if (private_result != 0 || written != 0 || invalid_calls != 1) return 27;
    written = 97;
    if (print(secure, "%n", &written) != -1 || written != 97 || invalid_calls != 2) return 30;
    if (print(positional, "%n", &written) != -1 || written != 97 || invalid_calls != 3) return 31;
    count_policy(0);
    if (print(common, "%.3s:%.0s\n", "xyzignored", (void*)1) != 5) return 28;
    if (print(common, "WIDTHS:%hhd:%hhu:%hd:%hu:%jd:%td:%zu\n", 0x180, 0x180, 0x18001, 0x18001,
        (long long)-4294967297LL, (word)-7, native) != 55) return 32;
    u64 counts[3] = {0xabcdef12418013ffULL, 0xabcdef12ff138041ULL, 0xabcdef1218ff0031ULL};
    count_policy(1);
    if (print(common, "xx%hhn%hn%I64n\n", &counts[0], &counts[1], &counts[2]) != 3 ||
        counts[0] != 0xabcdef1241801302ULL || counts[1] != 0xabcdef12ff130002ULL || counts[2] != 2) return 33;
    count_policy(0);
    if (flush(stream)) return 29;
    return 13;
}
