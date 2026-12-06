#include "dynamic.h"
#ifdef WITH_LEAF
API u32 leaf_value(void);
#define TAG 2
#else
#define TAG 1
#endif

u32 _tls_index = 0xfedcba98u;
__attribute__((section(".tls$AAA"), used)) static unsigned char template[1] = {TAG};

static void __stdcall tls(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase && !reserved);
    if (reason == 1) {
        require(local_tls()[0] == TAG);
        local_tls()[0] += 0x40;
    } else {
        require((reason == 0 || reason == 3) && local_tls()[0] == TAG + 0x40);
    }
#ifdef WITH_LEAF
    require(leaf_value() == 0x41);
#endif
    record_event(TAG * 10 + 1, reason, reserved);
}

static Callback callbacks[] = {tls, 0};
__attribute__((section(".rdata$T"), used)) const struct TlsDirectory _tls_used = {
    (uptr)template, (uptr)(template + sizeof(template)), &_tls_index, callbacks, 0, 0
};

#ifdef WITH_LEAF
__declspec(dllexport) u32 plugin_value(void) { return local_tls()[0] + leaf_value(); }
#else
__declspec(dllexport) u32 leaf_value(void) { return local_tls()[0]; }
#endif

int __stdcall dll_entry(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase);
    if (reason != 0) require(local_tls()[0] == TAG + 0x40);
    require(reason == 0 ? reserved != 0 : reserved == 0);
    record_event(TAG * 10 + 2, reason, reserved);
    return 1;
}
