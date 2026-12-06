#include "dynamic.h"
API u32 leaf_value(void);
#ifdef NESTED_LOAD
static void* child;
#define TLS_TAG 31
#define ENTRY_TAG 32
__declspec(dllexport) u32 nested_value(void) { return child != 0; }
#else
#define TLS_TAG 21
#define ENTRY_TAG 22
#endif
u32 _tls_index = 0xfedcba98u;
__attribute__((section(".tls$AAA"), used, aligned(64))) static unsigned char template[4] = {0xc3, 0x5a, 0, 0};
static void __stdcall tls(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase && !reserved && leaf_value() == 0x37);
    if (reason == 1) {
        require(local_tls()[0] == 0xc3 && ((uptr)local_tls() & 63) == 0);
        local_tls()[0] = 0x91;
    }
    record_event(TLS_TAG, reason, reserved);
}
static Callback callbacks[] = {tls, 0};
__attribute__((section(".rdata$T"), used)) const struct TlsDirectory _tls_used = {
    (uptr)template, (uptr)(template + sizeof(template)), &_tls_index, callbacks, 0, 0x00700000
};
__declspec(dllexport) u32 plugin_value(void) { return (local_tls()[0] << 8) | leaf_value(); }
int __stdcall dll_entry(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase && !reserved && local_tls()[0] == 0x91);
    record_event(ENTRY_TAG, reason, reserved);
#ifdef NESTED_LOAD
    if (reason == 1) {
        child = LoadLibraryA("dynamic-plugin.dll");
        require(child != 0);
    } else if (reason == 0) {
        require(FreeLibrary(child));
        require(leaf_value() == 0x37);
    }
    record_event(33, reason, reserved);
#endif
#ifdef ALTER_ERROR
    SetLastError(reason == 1 ? 0x13572468 : 0x24681357);
#endif
#ifdef FAIL_ATTACH
    if (reason == 1) { SetLastError(0x12345678); return 0; }
#endif
    return 1;
}
