/* Exercise FNINIT through the Windows exception CONTEXT at both guest widths. */
typedef unsigned int DWORD;
typedef unsigned short WORD;
typedef struct {
    DWORD* record;
    unsigned char* context;
} Pointers;

__declspec(dllimport) void __stdcall RaiseException(DWORD, DWORD, DWORD, const void*);
__declspec(dllimport) void* __stdcall AddVectoredExceptionHandler(DWORD, int (__stdcall*)(Pointers*));

static volatile int result;

static int __stdcall handler(Pointers* pointers)
{
    unsigned char* context = pointers->context;
#ifdef _WIN64
    WORD* control = (WORD*)(context + 256);
    DWORD* mxcsr = (DWORD*)(context + 52);
#else
    WORD* control = (WORD*)(context + 204);
    DWORD* mxcsr = (DWORD*)(context + 228);
#endif
    WORD* status = control + 1;
    switch (pointers->record[0]) {
    case 0xe0000011:
        *control = 0x0a7f;
        *status = 0x21;
        *mxcsr = 0x5f91;
        return -1;
    case 0xe0000012:
        if (*control == 0x037f && !*status && *mxcsr == 0x5f91) result = 13;
        return -1;
    default:
        return 0;
    }
}

int entry(void)
{
    if (!AddVectoredExceptionHandler(1, handler)) return 1;
    RaiseException(0xe0000011, 0, 0, 0);
    __asm__ volatile("fninit" ::: "memory");
    RaiseException(0xe0000012, 0, 0, 0);
    return result;
}
