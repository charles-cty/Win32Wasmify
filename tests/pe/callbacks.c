typedef unsigned int u32;
typedef unsigned long long u64;
typedef __UINTPTR_TYPE__ uptr;
typedef u32 (__stdcall *Callback)(void *, u32, void *);
__declspec(dllimport) u32 __stdcall Invoke(Callback, u32);
__declspec(dllexport) volatile u32 Rounds = 4;
__declspec(dllexport) volatile u32 Depth = 4;
static volatile u64 trace;
static volatile u32 calls;
static void require(int condition) { if (!condition) __asm__ volatile("ud2"); }

__declspec(dllexport) u32 __stdcall callback(void *module, u32 depth, void *reserved) {
    require((uptr)module == 0x12345000u && (uptr)reserved == 0x31415926u);
    calls++;
    trace = trace * 10 + depth;
    if (depth) require(Invoke(callback, depth - 1) == 0x7e120000u + depth - 1);
    trace = trace * 10 + depth;
    return 0x7e120000u + depth;
}

int entry(void) {
    for (u32 round = 0; round < Rounds; ++round) {
        const u32 depth = Depth;
        require(depth < 64);
        u64 expected = 0;
        for (u32 digit = depth + 1; digit; --digit) expected = expected * 10 + digit - 1;
        for (u32 digit = 0; digit <= depth; ++digit) expected = expected * 10 + digit;
        calls = 0;
        trace = 0;
        require(Invoke(callback, depth) == 0x7e120000u + depth);
        require(calls == depth + 1 && trace == expected);
    }
    return 13;
}
