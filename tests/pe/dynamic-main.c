#include "dynamic.h"
static volatile u32 events[128];
static volatile u32 count;
__declspec(dllexport) void record(u32 tag, u32 reason, void* reserved) {
    require(count < 128);
    events[count++] = tag * 100 + reason * 10 + (reserved != 0);
}
#ifdef WITH_LOG
API void* __stdcall GetStdHandle(u32);
API int __stdcall WriteFile(void*, const void*, u32, u32*, void*);
typedef long (__stdcall *ExceptionFilter)(void*);
API ExceptionFilter __stdcall SetUnhandledExceptionFilter(ExceptionFilter);
static void number(u32 value) {
    char text[16];
    u32 length = 0, written;
    do { text[length++] = (char)('0' + value % 10); value /= 10; } while (value);
    for (u32 index = 0; index < length / 2; ++index) {
        char byte = text[index]; text[index] = text[length - 1 - index]; text[length - 1 - index] = byte;
    }
    text[length++] = '\n';
    require(WriteFile(GetStdHandle((u32)-11), text, length, &written, 0) && written == length);
}
static long __stdcall failed(void* exception) {
    (void)exception;
    number(999); number(count);
    for (u32 index = 0; index < count; ++index) number(events[index]);
    return 1;
}
#endif
static void check(u32 phase, u32 value, u32 error) {
    static const u32 attach[] = {1110, 1210, 2110, 2210};
    static const u32 detach[] = {2100, 2200, 1100, 1200};
    static const u32 rejected[] = {1110, 1210, 2110, 2210, 2100, 2200, 1100, 1200};
    static const u32 nested_attach[] = {1110, 1210, 3110, 3210, 2110, 2210, 3310};
    static const u32 nested_detach[] = {3100, 3200, 2100, 2200, 3300, 1100, 1200};
    const u32* expected = 0;
    u32 length = 0;
    switch (phase) {
    case 1: require(!value && error == 126); break;
    case 2: case 10: expected = attach; length = 4; break;
    case 5: case 11: expected = detach; length = 4; break;
    case 6: require(!value && error == 1114); expected = rejected; length = 8; break;
    case 7: expected = nested_attach; length = 7; break;
    case 8: expected = nested_detach; length = 7; break;
    case 9: require(!value && error == 126); break;
    }
    require(count == length);
    for (u32 index = 0; index < length; ++index) require(events[index] == expected[index]);
    if (phase == 10) require(error == 0x13572468);
    else if (phase == 11) require(error == 0x24681357);
    else if (phase != 1 && phase != 6 && phase != 9) require(error == 0x634512);
#ifdef WITH_LOG
    number(phase); number(value); number(error); number(count);
    for (u32 index = 0; index < count; ++index) number(events[index]);
#else
    (void)phase; (void)value; (void)error;
#endif
    count = 0;
}
int entry(void) {
#ifdef WITH_LOG
    SetUnhandledExceptionFilter(failed);
#endif
    typedef u32 (*Value)(void);
    static const unsigned short wide[] = {'d','y','n','a','m','i','c','-','p','l','u','g','i','n','.','d','l','l',0};
    SetLastError(0x634512);
    void* missing = LoadLibraryA("missing-dynamic.dll");
    u32 error = GetLastError();
    require(!missing && error == 126);
    check(1, missing != 0, error);
    SetLastError(0x634512);
    void* first = LoadLibraryExW(wide, 0, 0x200);
    error = GetLastError();
    require(first != 0 && GetModuleHandleA("dynamic-plugin.dll") == first);
    Value value = (Value)GetProcAddress(first, "plugin_value");
    require(value && value() == 0x9137);
    check(2, first != 0, error);
    SetLastError(0x634512);
    void* second = LoadLibraryExW(wide, 0, 0x200);
    error = GetLastError();
    require(second == first);
    check(3, second == first, error);
    void* held = 0;
    require(GetModuleHandleExA(0, "dynamic-plugin.dll", &held) && held == first);
    require(FreeLibrary(held));
    require(GetModuleHandleExA(2, "dynamic-plugin.dll", &held) && held == first);
    SetLastError(0x634512);
    require(FreeLibrary(first));
    error = GetLastError();
    require(GetModuleHandleA("dynamic-plugin.dll") == second && value() == 0x9137);
    check(4, 1, error);
    SetLastError(0x634512);
    require(FreeLibrary(second));
    error = GetLastError();
    require(!GetModuleHandleA("dynamic-plugin.dll") && !GetModuleHandleA("dynamic-leaf.dll"));
    check(5, 1, error);
    SetLastError(0x634512);
    void* failed = LoadLibraryA("dynamic-fail.dll");
    error = GetLastError();
    require(!failed && error == 1114);
    require(!GetModuleHandleA("dynamic-fail.dll") && !GetModuleHandleA("dynamic-leaf.dll"));
    check(6, failed != 0, error);
#ifdef WITH_NESTED
    SetLastError(0x634512);
    void* nested = LoadLibraryA("dynamic-nested.dll");
    error = GetLastError();
    check(7, nested != 0, error);
    require(nested && GetModuleHandleA("dynamic-plugin.dll"));
    value = (Value)GetProcAddress(nested, "nested_value");
    require(value && value() == 1);
    SetLastError(0x634512);
    require(FreeLibrary(nested));
    error = GetLastError();
    require(!GetModuleHandleA("dynamic-plugin.dll") && !GetModuleHandleA("dynamic-leaf.dll"));
    check(8, 1, error);
#endif
    SetLastError(0x634512);
    int invalid = FreeLibrary(0);
    error = GetLastError();
    require(!invalid);
    check(9, invalid != 0, error);
    SetLastError(0x634512);
    void* altered = LoadLibraryA("dynamic-error.dll");
    error = GetLastError();
    require(altered != 0);
    check(10, 1, error);
    SetLastError(0x634512);
    require(FreeLibrary(altered));
    error = GetLastError();
    check(11, 1, error);
    return 13;
}
