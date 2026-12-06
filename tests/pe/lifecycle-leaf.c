#include "lifecycle.h"
u32 _tls_index = 0xfedcba98u;
__attribute__((section(".tls$AAA"), used)) static unsigned char template[4] = {0x19, 0xa6, 0, 0};
static volatile unsigned long long log_value;
#ifdef WITH_LOG
__declspec(dllimport) __stdcall void* CreateFileW(const unsigned short*, u32, u32, void*, u32, u32, void*);
__declspec(dllimport) __stdcall int WriteFile(void*, const void*, u32, u32*, void*);
__declspec(dllimport) __stdcall int CloseHandle(void*);
static void record(u32 value) {
    static const unsigned short path[] = {'o','u','t','p','u','t','/','l','i','f','e','c','y','c','l','e','.','b','i','n',0};
    void* file = CreateFileW(path, 4, 3, 0, 4, 0x80, 0);
    require(file != (void*)(uptr)-1);
    char byte = (char)('0' + value);
    u32 written;
    require(WriteFile(file, &byte, 1, &written, 0) && written == 1);
    require(CloseHandle(file));
}
#endif
__declspec(dllexport) void mark(u32 value) {
    log_value = log_value * 10 + value;
#ifdef WITH_LOG
    record(value);
#endif
}
__declspec(dllexport) unsigned long long observed(void) { return log_value; }
__declspec(dllexport) u32 leaf_index(void) { return _tls_index; }
__declspec(dllexport) u32 leaf_value(void) { return local_tls()[0]; }
static void __stdcall tls(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase && !reserved);
    if (reason == 1) {
        require(log_value == 0 && local_tls()[0] == 0x19 && local_tls()[1] == 0xa6 && !local_tls()[2]);
        local_tls()[0] = 0x37;
        mark(1);
    } else {
        require((reason == 0 || reason == 3) && log_value == 1234657);
        mark(8);
    }
}
static Callback callbacks[] = {tls, 0};
__attribute__((section(".rdata$T"), used)) const struct TlsDirectory _tls_used = {
    (uptr)template, (uptr)(template + sizeof(template)), &_tls_index, callbacks, 0, 0
};
int __stdcall dll_entry(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase);
    if (reason == 1) { require(reserved != 0 && log_value == 1); mark(2); }
    else {
        require((reason == 3 && log_value == 12346578) || (reason == 0 && (log_value == 12346578 || log_value == 1234657897ULL)));
        mark(9);
    }
    return 1;
}
