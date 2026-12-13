#include "dynamic.h"
API void __stdcall ExitProcess(u32);
#ifdef WITH_LOG
API void* __stdcall GetStdHandle(u32);
#endif
#if defined(WITH_LOG) || defined(WITH_FILE)
API int __stdcall WriteFile(void*, const void*, u32, u32*, void*);
#endif
#ifdef WITH_FILE
API void* __stdcall CreateFileW(const unsigned short*, u32, u32, void*, u32, u32, void*);
API int __stdcall CloseHandle(void*);
#endif

static volatile u32 count;
__declspec(dllexport) void record(u32 tag, u32 reason, void* reserved) {
    static const u32 expected[] = {
        1110, 1210, 2110, 2210,
#ifdef WITH_EXIT
        2100, 2201, 1100, 1201
#else
        2130, 2230, 1130, 1230, 2201, 1201
#endif
    };
    u32 event = tag * 100 + reason * 10 + (reserved != 0);
#if defined(WITH_LOG) || defined(WITH_FILE)
    char text[5];
    u32 value = event, written;
    for (u32 index = 4; index > 0; --index) {
        text[index - 1] = (char)('0' + value % 10);
        value /= 10;
    }
    text[4] = '\n';
#ifdef WITH_FILE
    static const unsigned short path[] = {'o','u','t','p','u','t','/','s','h','u','t','d','o','w','n','.','b','i','n',0};
    void* file = CreateFileW(path, 4, 3, 0, 4, 0x80, 0);
    require(file != (void*)(uptr)-1);
#else
    void* file = GetStdHandle((u32)-11);
#endif
    require(WriteFile(file, text, sizeof(text), &written, 0) && written == sizeof(text));
#ifdef WITH_FILE
    require(CloseHandle(file));
#endif
#endif
    require(count < sizeof(expected) / sizeof(expected[0]));
    require(event == expected[count]);
    ++count;
}

int entry(void) {
    typedef u32 (*Value)(void);
    void* module = LoadLibraryA("shutdown-plugin.dll");
    require(module != 0 && count == 4);
    Value value = (Value)GetProcAddress(module, "plugin_value");
    require(value && value() == 0x83);
    void* pinned = 0;
    require(GetModuleHandleExA(1, "shutdown-plugin.dll", &pinned) && pinned == module);
    require(FreeLibrary(module) && GetModuleHandleA("shutdown-plugin.dll") == module && value() == 0x83);
#ifdef WITH_EXIT
    ExitProcess(13);
#endif
    return 13;
}
