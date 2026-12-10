typedef __UINTPTR_TYPE__ word;
typedef unsigned uint;
#if defined(_WIN64)
extern int unwind_boundaries(void);
#endif
#if !defined(_WIN64)
extern const word __safe_se_handler_table[];
extern const char __safe_se_handler_count;
const struct { uint header[16]; const word* table; const void* count; } _load_config_used = {
    {72}, __safe_se_handler_table, &__safe_se_handler_count
};
#endif
typedef struct { uint code, flags; word nested, address; uint count;
#if defined(_WIN64)
    uint alignment;
#endif
    word information[15];
} Record;
typedef struct { Record* record; unsigned char* context; } Pointers;
__declspec(dllimport) void __stdcall RaiseException(uint, uint, uint, const word*);
__declspec(dllimport) void* __stdcall AddVectoredExceptionHandler(uint, int (__stdcall*)(Pointers*));
__declspec(dllimport) uint __stdcall RemoveVectoredExceptionHandler(void*);
__declspec(dllimport) void* __stdcall AddVectoredContinueHandler(uint, int (__stdcall*)(Pointers*));
__declspec(dllimport) uint __stdcall RemoveVectoredContinueHandler(void*);
__declspec(dllimport) void __stdcall RtlCaptureContext(void*);
__declspec(dllimport) int __stdcall NtContinue(void*, uint);
__declspec(dllimport) __attribute__((returns_twice)) int _setjmp(void*, void*);
__declspec(dllimport) __attribute__((noreturn)) void longjmp(void*, int);
typedef void (__cdecl *Initializer)(void);
typedef int (__cdecl *CheckedInitializer)(void);
__declspec(dllimport) void __cdecl _initterm(Initializer*, Initializer*);
__declspec(dllimport) int __cdecl _initterm_e(CheckedInitializer*, CheckedInitializer*);

static volatile uint sequence, continued, mode, stage, finally_count;
static void* removable;
static __declspec(align(16)) unsigned char saved[1232];
static __declspec(align(16)) unsigned char jump[256];
static volatile uint initialized;
static Initializer mutable_initializers[3];
static void init_second(void) { initialized = initialized * 10 + 2; }
static void init_third(void) { initialized = initialized * 10 + 3; }
static void init_first(void)
{
    initialized = initialized * 10 + 1;
    mutable_initializers[1] = init_third;
    Initializer nested[] = {0, init_second};
    _initterm(nested, nested + 2);
}
static int init_ok(void) { initialized = initialized * 10 + 4; return 0; }
static int init_failure(void) { initialized = initialized * 10 + 5; return -37; }
static int init_after_failure(void) { initialized = 99; return 0; }
static void init_jump(void)
{
    RaiseException(0xe1230043, 0, 0, 0);
    stage = 99;
}
static void init_after_jump(void) { stage = 99; }
static int initialization_tables(void)
{
    mutable_initializers[0] = init_first;
    mutable_initializers[1] = init_after_jump;
    mutable_initializers[2] = 0;
    _initterm(0, 0);
    _initterm(mutable_initializers + 3, mutable_initializers);
    _initterm(mutable_initializers, mutable_initializers + 3);
    if (initialized != 123) return 71;
    CheckedInitializer checked[] = {0, init_ok, 0, init_failure, init_after_failure};
    if (_initterm_e(checked, checked + 5) != -37 || initialized != 12345) return 72;
    if (_initterm_e(checked, checked) != 0 || initialized != 12345) return 73;
    return 13;
}

#if !defined(_WIN64)
__declspec(dllimport) uint __cdecl _except_handler4_common(uint*, void*, Record*, void*, void*, void*);
static uint security_cookie = 0x81371380, cookie_checks, cookie_error, eh4_cleanup;
static void __fastcall check_cookie(uint value)
{
    ++cookie_checks;
    if (value != security_cookie) cookie_error = 1;
}
static void eh4_finally(void) { ++eh4_cleanup; }
static const struct {
    int gs_offset, gs_xor, eh_offset, eh_xor;
    struct { int previous; void* filter; void* handler; } scope;
} eh4_table = {16, 20, 24, 28, {-2, 0, eh4_finally}};
static int cookies(void)
{
    uint storage[32] = {0};
    uint* frame = storage + 8;
    const word parent = (word)(frame + 4);
    frame[0] = 0xffffffff;
    frame[2] = (word)&eh4_table ^ security_cookie;
    frame[3] = 0;
    *(uint*)(parent + 16) = security_cookie ^ (parent + 20);
    *(uint*)(parent + 24) = security_cookie ^ (parent + 28);
    Record record = {0xe1230045, 2};
    const uint result = _except_handler4_common(&security_cookie, check_cookie, &record, frame, saved, 0);
    if (result != 1) return 41;
    if (cookie_checks != 4) return 45;
    if (cookie_error) return 42;
    if (eh4_cleanup != 1) return 43;
    if (frame[3] != 0xfffffffe) return 44;
    return 13;
}
#endif

static int __stdcall observe(Pointers* info)
{
    if (mode == 1 && info->record->code == 0xe1230042) sequence = sequence * 10 + 2;
    return 0;
}
static int __stdcall resume(Pointers* info)
{
    if (mode == 1 && info->record->code == 0xe1230042) {
        if (info->record->count != 2 || info->record->information[0] != 0x8137 || info->record->information[1] != 0x1380) return 0;
        sequence = sequence * 10 + 1;
        if (!RemoveVectoredExceptionHandler(removable)) return 0;
        return -1;
    }
    if (mode == 2 && info->record->code == 0xc0000005 && info->record->information[0] == 0 && info->record->information[1] == 0x123) {
#if defined(_WIN64)
        *(word*)(info->context + 248) += 2;
        *(word*)(info->context + 120) = 42;
#else
        *(uint*)(info->context + 184) += 2;
        *(uint*)(info->context + 176) = 42;
#endif
        return -1;
    }
    if (mode == 3 && info->record->code == 0xe1230043) longjmp(jump, 0);
    return 0;
}
static int __stdcall continuation(Pointers* info)
{
    if (info->record->code == 0xe1230042 || info->record->code == 0xc0000005) ++continued;
    return 0;
}

#if defined(_WIN64)
__asm__(".text\n.globl faulting\nfaulting:\n\tmovl (%rcx), %eax\n\tretq");
#else
__asm__(".text\n.globl _faulting\n_faulting:\n\tmovl 4(%esp), %ecx\n\tmovl (%ecx), %eax\n\tretl");
#endif
extern int faulting(word);

#if !defined(_WIN64)
__attribute__((noinline,optnone)) static void capture(void* output)
{
    RtlCaptureContext(output);
    __asm__ volatile("" ::: "memory");
}
#endif

__declspec(noinline) static int scopes(void)
{
    volatile int value = 0;
    __try {
        __try {
            RaiseException(0xe1230044, 0, 0, 0);
            value = 99;
        } __finally { ++finally_count; }
    } __except (1) { value = 37; }
    return value;
}

int entry(void)
{
    const int initialization_result = initialization_tables();
    if (initialization_result != 13) return initialization_result;
    void* observer = AddVectoredExceptionHandler(0, observe);
    void* catcher = AddVectoredExceptionHandler(0, resume);
    removable = AddVectoredExceptionHandler(1, observe);
    void* continuing = AddVectoredContinueHandler(0, continuation);
    mode = 1;
    const word information[] = {0x8137, 0x1380};
    RaiseException(0xe1230042, 0, 2, information);
    if (sequence != 221 || continued != 1) return 21;
    mode = 2;
    if (faulting(0x123) != 42 || continued != 2) return 22;
#if defined(_WIN64)
    RtlCaptureContext(saved);
#else
    capture(saved);
#endif
    if (stage == 0) {
        stage = 1;
        NtContinue(saved, 0);
        return 23;
    }
    if (stage != 1) return 24;
    mode = 3;
    if (_setjmp(jump, 0) == 0) {
        Initializer escaping[] = {init_jump, init_after_jump};
        _initterm(escaping, escaping + 2);
        return 25;
    }
    if (stage != 1) return 74;
    mode = 0;
#if defined(_WIN64)
    const int unwind_result = unwind_boundaries();
    if (unwind_result != 13) return unwind_result;
#endif
    if (scopes() != 37 || finally_count != 1) return 26;
#if !defined(_WIN64)
    const int cookie_result = cookies();
    if (cookie_result != 13) return cookie_result;
#endif
    if (!RemoveVectoredExceptionHandler(observer) || !RemoveVectoredExceptionHandler(catcher) ||
        RemoveVectoredExceptionHandler(removable) || !RemoveVectoredContinueHandler(continuing)) return 27;
    return 13;
}
