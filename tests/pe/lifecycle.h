typedef unsigned int u32;
typedef __UINTPTR_TYPE__ uptr;
#define API __declspec(dllimport)
static void require(int condition) { if (!condition) __asm__ volatile("ud2"); }
static uptr teb(void) {
    uptr result;
#if defined(__x86_64__)
    __asm__("movq %%gs:0x30, %0" : "=r"(result));
#else
    __asm__("movl %%fs:0x18, %0" : "=r"(result));
#endif
    return result;
}
extern char __ImageBase;
extern u32 _tls_index;
static unsigned char* local_tls(void) {
    uptr* array = *(uptr**)(teb() + 11 * sizeof(uptr));
    return (unsigned char*)array[_tls_index];
}
typedef void (__stdcall *Callback)(void*, u32, void*);
struct TlsDirectory {
    uptr start, end;
    u32* index;
    Callback* callbacks;
    u32 zero_fill, characteristics;
};
