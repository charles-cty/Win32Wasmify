__declspec(dllexport) unsigned int named(unsigned int value) {
    return value + 7;
}

__declspec(dllexport) unsigned int exported_data = 0x91a2b3c4u;
__declspec(dllexport) unsigned int *exported_pointer = &exported_data;

int __stdcall dll_entry(void *module, unsigned int reason, void *reserved) {
    (void)module;
    (void)reason;
    (void)reserved;
    return 1;
}
