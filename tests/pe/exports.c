__declspec(dllexport) unsigned int named(unsigned int value) {
    return value + 7;
}

int dll_entry(void *module, unsigned int reason, void *reserved) {
    (void)module;
    (void)reason;
    (void)reserved;
    return 1;
}
