typedef __UINTPTR_TYPE__ word;
extern char unwind_probe;
__declspec(dllimport) void* __stdcall RtlLookupFunctionEntry(word, word*, void*);
__declspec(dllimport) void* __stdcall RtlVirtualUnwind(unsigned, word, word, void*, void*, void**, word*, void*);

__asm__(
    ".text\n.globl unwind_probe\n.seh_proc unwind_probe\nunwind_probe:\n"
    "pushq %rbp\n.seh_pushreg %rbp\n"
    "pushq %rbx\n.seh_pushreg %rbx\n"
    "subq $72, %rsp\n.seh_stackalloc 72\n"
    "leaq 64(%rsp), %rbp\n.seh_setframe %rbp, 64\n"
    "movq %r12, 32(%rsp)\n.seh_savereg %r12, 32\n"
    ".seh_endprologue\nnop\n"
    "movq 32(%rsp), %r12\n"
    "addq $72, %rsp\npopq %rbx\npopq %rbp\nretq\n.seh_endproc\n");

int unwind_boundaries(void)
{
    __declspec(align(16)) unsigned char context[1232];
    __declspec(align(16)) word storage[48];
    word* incoming = storage + 32;
    const word old_bp = 0x81371380, old_bx = 0x81371381, old_r12 = 0x81371382;
    const word pc = (word)&unwind_probe;
    incoming[0] = pc;
    incoming[-1] = old_bp;
    incoming[-2] = old_bx;
    incoming[-7] = old_r12;
    word base = 0;
    void* function = RtlLookupFunctionEntry(pc, &base, 0);
    if (!function || !base) return 61;
    // Offsets bracket each prologue action and each epilogue pop. The input
    // registers describe the instruction boundary, independently of metadata.
    const unsigned offsets[] = {0,1,2,6,11,16,17,22,26,27,28};
    for (unsigned index = 0; index < sizeof(offsets)/sizeof(offsets[0]); ++index) {
        const unsigned offset = offsets[index];
        for (unsigned byte = 0; byte < sizeof(context); ++byte) context[byte] = 0;
        word stack = (word)incoming;
        if (offset >= 1 && offset < 28) stack -= 8;
        if (offset >= 2 && offset < 27) stack -= 8;
        if (offset >= 6 && offset < 26) stack -= 72;
        *(word*)(context + 152) = stack;
        *(word*)(context + 160) = offset >= 11 && offset < 28 ? (word)incoming - 24 : old_bp;
        *(word*)(context + 144) = offset >= 2 && offset < 27 ? 0x1234 : old_bx;
        *(word*)(context + 216) = offset >= 16 && offset < 22 ? 0x1235 : old_r12;
        *(word*)(context + 248) = pc + offset;
        void* data = (void*)1;
        word frame = 0;
        if (RtlVirtualUnwind(0, base, pc + offset, function, context, &data, &frame, 0)) return 62;
        if (*(word*)(context + 152) != (word)(incoming + 1) || *(word*)(context + 248) != pc) return 63;
        if (*(word*)(context + 160) != old_bp || *(word*)(context + 144) != old_bx ||
            *(word*)(context + 216) != old_r12) return 64;
    }
    return 13;
}
