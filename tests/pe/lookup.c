typedef unsigned int DWORD;
typedef unsigned short WCHAR;
typedef void *HMODULE;
#define API __declspec(dllimport) __stdcall
API void SetLastError(DWORD);
API DWORD GetLastError(void);
API HMODULE GetModuleHandleA(const char *);
API HMODULE GetModuleHandleW(const WCHAR *);
API int GetModuleHandleExA(DWORD, const char*, HMODULE*);
API int GetModuleHandleExW(DWORD, const WCHAR*, HMODULE*);
API DWORD GetModuleFileNameA(HMODULE, char*, DWORD);
API DWORD GetModuleFileNameW(HMODULE, WCHAR*, DWORD);
API HMODULE RtlPcToFileHeader(const void*, HMODULE*);
API HMODULE LoadLibraryExW(const WCHAR*, void*, DWORD);
API int FreeLibrary(HMODULE);
API void *GetProcAddress(HMODULE, const char *);
__declspec(dllimport) unsigned int named(unsigned int);
typedef unsigned int (*Transform)(unsigned int);
typedef DWORD (__stdcall *LastError)(void);
typedef void (__stdcall *SetError)(DWORD);
#ifdef WITH_SDK
typedef unsigned long long (__stdcall *Clock)(void);
typedef int (__stdcall *Close)(void *);
#endif
extern const unsigned char __ImageBase;

__declspec(dllexport) unsigned int main_named(unsigned int value) {
    return value ^ 0x9123ab4du;
}

int entry(void) {
    static const WCHAR kernel[] = {'K','e','R','n','E','l','3','2',0};
    HMODULE main = GetModuleHandleA(0);
    if (main != &__ImageBase || GetModuleHandleW(0) != main) return 1;
#if defined(WITH_SDK) && defined(_WIN64)
    if (GetModuleHandleA("LOOKUP-SDK64.EXE") != main) return 2;
#elif defined(WITH_SDK)
    if (GetModuleHandleA("LOOKUP-SDK32.EXE") != main) return 2;
#elif defined(_WIN64)
    if (GetModuleHandleA("LOOKUP64.EXE") != main) return 2;
#else
    if (GetModuleHandleA("LOOKUP32.EXE") != main) return 2;
#endif
    SetLastError(0xfedcba98u);
    HMODULE kernel32 = GetModuleHandleW(kernel);
    if (!kernel32 || GetLastError() != 0xfedcba98u) return 3;
    struct { HMODULE value; DWORD sentinel; } query = {0, 0x1987abef};
    if (!GetModuleHandleExW(2, kernel, &query.value) || query.value != kernel32 ||
        query.sentinel != 0x1987abef || GetLastError() != 0xfedcba98u) return 19;
    if (!GetModuleHandleExA(6, (const char*)main_named, &query.value) || query.value != main) return 20;
    SetLastError(0x1234);
    if (GetModuleHandleExA(3, 0, &query.value) || query.value || GetLastError() != 87 || query.sentinel != 0x1987abef) return 21;
    if (GetModuleHandleExA(0, 0, 0) || GetLastError() != 87) return 22;
    char path[512], short_path[512];
    WCHAR wide_path[512];
    DWORD length = GetModuleFileNameA(main, path, sizeof(path));
    if (!length || length >= sizeof(path) || path[length] || GetLastError()) return 23;
    if (!GetModuleHandleExA(2, path, &query.value) || query.value != main) return 24;
    if (GetModuleFileNameW(main, wide_path, 512) != length || GetLastError()) return 25;
    for (DWORD i = 0; i <= length; ++i) if (wide_path[i] != (unsigned char)path[i]) return 26;
    for (DWORD i = 0; i < sizeof(short_path); ++i) short_path[i] = 0x5a;
    if (GetModuleFileNameA(main, short_path, length) != length || GetLastError() != 122 ||
        short_path[length-1] || short_path[length] != 0x5a) return 27;
    if (GetModuleFileNameW((HMODULE)0x1234, wide_path, 0) || GetLastError() != 122) return 28;
    if (GetModuleFileNameW((HMODULE)0x1234, wide_path, 512) || GetLastError() != 126) return 29;
    SetLastError(0x1234);
    if (RtlPcToFileHeader(main_named, &query.value) != main || query.value != main ||
        GetLastError() != 0x1234 || query.sentinel != 0x1987abef) return 30;
    if (RtlPcToFileHeader(0, &query.value) || query.value || GetLastError() != 0x1234) return 31;
    const unsigned char* image = (const unsigned char*)main;
    DWORD pe = *(const DWORD*)(image + 0x3c);
    DWORD image_size = *(const DWORD*)(image + pe + 24 + 56);
    if (RtlPcToFileHeader(image + image_size - 1, &query.value) != main || query.value != main) return 35;
    if (RtlPcToFileHeader((const void*)((__UINTPTR_TYPE__)main - 1), &query.value) == main ||
        RtlPcToFileHeader(image + image_size, &query.value) == main) return 36;
    HMODULE loaded = LoadLibraryExW(kernel, 0, 0x800);
    if (loaded != kernel32 || !FreeLibrary(loaded)) return 32;
    if (LoadLibraryExW(kernel, (void*)1, 0) || GetLastError() != 87) return 33;
    if (LoadLibraryExW(0, 0, 0) || GetLastError() != 87) return 34;
    if (LoadLibraryExW(kernel, 0, 0x20000000) || GetLastError() != 87) return 37;
    if (LoadLibraryExW(kernel, 0, 4) || GetLastError() != 15700) return 38;
    SetLastError(0xfedcba98u);
    HMODULE kernelbase = GetModuleHandleA("KeRnElBaSe.DlL");
    if (!kernelbase) return 4;
    LastError get_error = (LastError)GetProcAddress(kernelbase, "GetLastError");
    SetError set_error = (SetError)GetProcAddress(kernel32, "SetLastError");
    if (!get_error || !set_error || get_error() != 0xfedcba98u) return 5;
    set_error(0x1234abcdu);
    HMODULE exports = GetModuleHandleA("ExPoRtS");
    if (!exports || get_error() != 0x1234abcdu || named(1) != 8) return 6;
    Transform transform = (Transform)GetProcAddress(exports, "named");
    if (!transform || transform(0x12345678u) != 0x1234567fu) return 7;
    if (GetProcAddress(exports, (const char *)7) != (void *)transform ||
        GetProcAddress(exports, "alias") != (void *)transform ||
        GetProcAddress(exports, "forwarded") != (void *)transform ||
        GetProcAddress(exports, "dotted.name") != (void *)transform ||
        GetProcAddress(exports, "with_extension") != (void *)transform) return 8;
    const DWORD *data = (const DWORD *)GetProcAddress(exports, "exported_data");
    if (!data || *data != 0x91a2b3c4u) return 9;
    const DWORD *const *pointer = (const DWORD *const *)GetProcAddress(exports, "exported_pointer");
    if (!pointer || *pointer != data) return 16;
    Transform local = (Transform)GetProcAddress(0, "main_named");
    if (local != main_named || local(0x31415926u) != 0xa062f26bu) return 10;
    if (GetModuleHandleA("w32w-definitely-absent") || get_error() != 126) return 11;
    set_error(0x55u);
    if (GetProcAddress(exports, "Named") || get_error() != 127) return 12;
    set_error(0x66u);
    if (GetProcAddress(exports, (const char *)4) || get_error() != 182) return 17;
    if (GetProcAddress(exports, (const char *)0xffff) || get_error() != 182) return 18;
#ifdef WITH_SDK
    Clock clock = (Clock)GetProcAddress(kernel32, "GetTickCount64");
    Close close = (Close)GetProcAddress(kernelbase, "CloseHandle");
    if (!clock || !close || !clock()) return 14;
    set_error(0x77u);
    if (close((void *)-37) || get_error() != 6) return 15;
#endif
    return 13;
}
