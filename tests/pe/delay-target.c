__declspec(dllexport) int named(int value) { return value * 3 + 1; }
__declspec(dllexport) int ordinal(int value) { return value * 5 - 2; }
static int (*volatile relocation_anchor)(int) = named;
int __stdcall dll_entry(void* image, unsigned reason, void* reserved)
{
    (void)image; (void)reserved;
    return reason != 1 || relocation_anchor(4) == 13;
}
