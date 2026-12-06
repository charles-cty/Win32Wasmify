#include "dynamic.h"
u32 _tls_index = 0xfedcba98u;
__attribute__((section(".tls$AAA"), used)) static unsigned char template[4] = {0x19, 0xa6, 0, 0};
static void __stdcall tls(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase && !reserved);
    if (reason == 1) {
        require(local_tls()[0] == 0x19 && local_tls()[1] == 0xa6 && !local_tls()[2]);
        local_tls()[0] = 0x37;
    }
    record_event(11, reason, reserved);
}
static Callback callbacks[] = {tls, 0};
__attribute__((section(".rdata$T"), used)) const struct TlsDirectory _tls_used = {
    (uptr)template, (uptr)(template + sizeof(template)), &_tls_index, callbacks, 0, 0
};
__declspec(dllexport) u32 leaf_value(void) { return local_tls()[0]; }
int __stdcall dll_entry(void* module, u32 reason, void* reserved) {
    require(module == &__ImageBase && local_tls()[0] == 0x37);
    record_event(12, reason, reserved);
    return 1;
}
