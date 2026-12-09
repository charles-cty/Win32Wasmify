typedef __SIZE_TYPE__ size_t;

size_t strlen(const char* text)
{
    size_t length = 0;
    while (text[length]) ++length;
    return length;
}

int __stdcall dll_entry(void* module, unsigned reason, void* reserved)
{
    (void)module;
    (void)reason;
    (void)reserved;
    return 1;
}
