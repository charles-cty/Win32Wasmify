typedef __UINTPTR_TYPE__ word;
extern char __ImageBase;
__declspec(dllimport) void* __stdcall ResolveDelayLoadedAPI(void*, void*, void*, void*, void*, unsigned);
__declspec(dllimport) void* __stdcall GetModuleHandleA(const char*);
__declspec(dllimport) unsigned __stdcall GetLastError(void);
__declspec(dllimport) void __stdcall SetLastError(unsigned);
__declspec(dllimport) int named(int);
__declspec(dllimport) int ordinal(int);
__declspec(dllimport) int optional(int);
__declspec(dllimport) int optional_other(int);

static unsigned failures;
static unsigned dll_failures;
static unsigned hook_error;
typedef struct {
    unsigned size;
    void* descriptor;
    void* slot;
    const char* library;
    struct { unsigned by_name; union { const char* name; unsigned ordinal; } description; } api;
    void* module;
    void* unused;
    unsigned status;
} DelayInfo;
static int replacement(int value) { return value + 19; }
static void* __stdcall dll_hook(unsigned reason, DelayInfo* info)
{
    if (reason != 4) hook_error = 31;
    else if (info->size != sizeof(*info)) hook_error = 32;
    else if (!info->descriptor || !info->slot || !info->library) hook_error = 33;
    else if (!info->api.by_name) hook_error = 34;
    else if (info->module || info->unused) hook_error = 35;
    else if (info->status != 126) hook_error = info->status;
    else if ((word)info->api.description.name < (word)&__ImageBase ||
             (word)info->api.description.name >= (word)&__ImageBase + 65536) hook_error = 37;
    else if (info->api.description.name[0] != 'o') hook_error = 38;
    ++dll_failures;
    return (void*)replacement;
}
static void* __stdcall failure_hook(const char* library, const char* procedure)
{
    if (!library || !procedure || procedure[0] != 'o') return 0;
    ++failures;
    return (void*)replacement;
}
void* __stdcall __delayLoadHelper2(void* descriptor, void* slot)
{
    return ResolveDelayLoadedAPI(&__ImageBase, descriptor, failures ? dll_hook : 0, failure_hook, slot, 0);
}

int entry(void)
{
    if (GetModuleHandleA("delay-target.dll") || GetModuleHandleA("delay-absent.dll")) return 21;
    if (GetModuleHandleA("api-ms-win-core-errorhandling-l1-1-0.dll") != GetModuleHandleA("kernelbase.dll")) return 27;
    SetLastError(0x7139);
    if (named(4) != 13 || GetLastError() != 0x7139) return 22;
    if (!GetModuleHandleA("delay-target.dll")) return 23;
    if (named(7) != 22 || ordinal(3) != 13 || ordinal(4) != 18) return 24;
    if (optional(2) != 21 || optional_other(3) != 22 || failures != 1 || dll_failures != 1) return 25;
    if (hook_error) return hook_error;
    if (optional(8) != 27 || optional_other(9) != 28 || failures != 1 || dll_failures != 3) return 29;
    if (GetModuleHandleA("delay-absent.dll")) return 26;
    return 13;
}
