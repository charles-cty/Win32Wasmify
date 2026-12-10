typedef __UINTPTR_TYPE__ word;
extern "C" __declspec(dllimport) void* __stdcall AddVectoredExceptionHandler(unsigned, int (__stdcall*)(void*));
extern "C" __declspec(dllimport) unsigned __stdcall RemoveVectoredExceptionHandler(void*);
// The compiler's type descriptors reference this table; the fixture does not
// construct a type_info instance or invoke its virtual members.
__asm__(".section .rdata,\"dr\"\n.globl \"??_7type_info@@6B@\"\n\"??_7type_info@@6B@\":\n.zero 16\n.text");
#if !defined(_WIN64)
extern "C" const word __safe_se_handler_table[];
extern "C" const char __safe_se_handler_count;
extern "C" const struct { unsigned header[16]; const word* table; const void* count; } _load_config_used = {
    {72}, __safe_se_handler_table, &__safe_se_handler_count
};
#endif
static volatile int cleanup;
static volatile int copies, destructions;
struct Prefix { int prefix; };
struct Base { int value; };
struct Payload : Prefix, Base {
    Payload() { prefix = 91; value = 37; }
    Payload(const Payload& other) { prefix = other.prefix; value = other.value; ++copies; }
    ~Payload() { ++destructions; }
};
__declspec(noinline) static void throw_object()
{
    Payload object;
    throw object;
}
__declspec(noinline) static int objects()
{
    copies = destructions = 0;
    try { throw_object(); }
    catch (const Base& object) { if (object.value != 37 || destructions != 1) return 31; }
    catch (...) { return 32; }
    if (copies != 1 || destructions != 2) return 33;
    copies = destructions = 0;
    try { throw_object(); }
    catch (Payload object) { if (object.value != 37 || object.prefix != 91) return 34; }
    if (copies != 2 || destructions != 3) return 35;
    return 13;
}
struct Guard { int digit; ~Guard() { cleanup = cleanup * 10 + digit; } };
__declspec(noinline) static int nested()
{
    Guard outside{3};
    try {
        Guard middle{2};
        try { Guard inside{1}; throw 37; }
        catch (int value) { if (value != 37) return 21; throw; }
    } catch (int value) { if (value != 37 || cleanup != 12) return 22; }
    return 13;
}
extern "C" int entry()
{
    // The portable execution fixture uses an ordinary local API to enable imports.
    if (RemoveVectoredExceptionHandler((void*)(word)0x8137)) return 24;
    const int value = nested();
    if (value != 13 || cleanup != 123) return 25;
    return objects();
}
