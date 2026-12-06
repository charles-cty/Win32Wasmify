#include "lifecycle.h"
API void mark(u32);
API unsigned long long observed(void);
API u32 leaf_index(void);
API u32 leaf_value(void);
u32 _tls_index = 0xfedcba98u;
__attribute__((section(".tls$AAA"), used, aligned(64))) static unsigned char template[4] = {0xc3, 0x5a, 0, 0};
static void __stdcall tls(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase && !reserved);
    require(leaf_index() != _tls_index && leaf_value() == 0x37);
    if (reason == 1) {
        require(observed() == 12 && local_tls()[0] == 0xc3 && ((uptr)local_tls() & 63) == 0);
        local_tls()[0] = 0x91;
        mark(3);
    } else {
        require((reason == 0 || reason == 3) && observed() == 12346);
        mark(5);
    }
}
static Callback callbacks[] = {tls, 0};
__attribute__((section(".rdata$T"), used)) const struct TlsDirectory _tls_used = {
    (uptr)template, (uptr)(template + sizeof(template)), &_tls_index, callbacks, 0, 0x00700000
};
__declspec(dllexport) u32 branch_value(void) {
    require(local_tls()[0] == 0x91 && leaf_value() == 0x37 && observed() == 1234);
    return 13;
}
int __stdcall dll_entry(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase);
    if (reason == 1) {
        require(reserved != 0 && observed() == 123);
        mark(4);
#ifdef FAIL_ATTACH
        return 0;
#endif
    } else {
        require((reason == 3 && observed() == 123465) || (reason == 0 && (observed() == 123465 || observed() == 123465789)));
        mark(7);
    }
    return 1;
}
