typedef __UINTPTR_TYPE__ word;
typedef unsigned uint;
typedef struct { uint code, flags; word nested, address; uint count; } Record;
typedef struct { Record *record; unsigned char *context; } Pointers;
__declspec(dllimport) void *__stdcall AddVectoredExceptionHandler(uint, int (__stdcall *)(Pointers *));
__declspec(dllimport) uint __stdcall RemoveVectoredExceptionHandler(void *);
static volatile unsigned handled;

static int __stdcall resume(Pointers *info) {
#ifdef _WIN64
    word *pc = (word *)(info->context + 248);
#else
    word *pc = (word *)(info->context + 184);
#endif
    if (info->record->code != 0xc0000094 || info->record->count != 0 ||
        info->record->address != *pc || *(unsigned short *)*pc != 0xf1f7)
        return 0;
    ++handled;
    *pc += 2;
    return -1;
}

int entry(void) {
    void *handler = AddVectoredExceptionHandler(1, resume);
    if (!handler) return 71;
    __asm__ volatile("xor %%ecx, %%ecx\n\tdivl %%ecx\n\tdivl %%ecx"
                     : : : "eax", "ecx", "edx", "cc", "memory");
    if (!RemoveVectoredExceptionHandler(handler)) return 72;
    return handled == 2 ? 13 : 73;
}
