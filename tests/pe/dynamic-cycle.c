typedef unsigned int u32;
typedef __UINTPTR_TYPE__ uptr;
extern char __ImageBase;
__declspec(dllexport) uptr image_address = (uptr)&__ImageBase;
#ifdef CYCLE_A
__declspec(dllimport) u32 cycle_b(u32);
__declspec(dllexport) u32 cycle_a(u32 value) { return value ? cycle_b(value - 1) : 13; }
#else
__declspec(dllimport) u32 cycle_a(u32);
__declspec(dllexport) u32 cycle_b(u32 value) { return value ? cycle_a(value - 1) : 13; }
#endif
int __stdcall dll_entry(void* module, u32 reason, void* reserved) {
    (void)module; (void)reason; (void)reserved;
    return 1;
}
