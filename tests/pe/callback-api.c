typedef unsigned int u32;
typedef u32 (__stdcall *Callback)(void *, u32, void *);
__declspec(dllexport) u32 __stdcall Invoke(Callback callback, u32 depth) {
    return callback((void *)0x12345000u, depth, (void *)0x31415926u);
}
int __stdcall dll_entry(void *module, u32 reason, void *reserved) {
    (void)module; (void)reason; (void)reserved;
    return 1;
}
