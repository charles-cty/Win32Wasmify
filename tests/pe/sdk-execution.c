typedef unsigned int DWORD;
typedef unsigned short WCHAR;
typedef __SIZE_TYPE__ SIZE_T;
typedef void* HANDLE;
typedef struct { long long QuadPart; } LARGE_INTEGER;
#define API __declspec(dllimport) __stdcall
API void* VirtualAlloc(void*, SIZE_T, DWORD, DWORD);
API int VirtualFree(void*, SIZE_T, DWORD);
API int VirtualProtect(void*, SIZE_T, DWORD, DWORD*);
API int FlushInstructionCache(HANDLE, const void*, SIZE_T);
API HANDLE GetCurrentProcess(void);
API DWORD GetLastError(void);
API void SetLastError(DWORD);
typedef DWORD (__stdcall *PROGRESS)(LARGE_INTEGER, LARGE_INTEGER, LARGE_INTEGER, LARGE_INTEGER, DWORD, DWORD, HANDLE, HANDLE, void*);
API int CopyFileExW(const WCHAR*, const WCHAR*, PROGRESS, void*, int*, DWORD);
API int CopyFileW(const WCHAR*, const WCHAR*, int);

static const WCHAR source[] = {'i','n','p','u','t','/','p','a','y','l','o','a','d','.','b','i','n',0};
static const WCHAR output[] = {'o','u','t','p','u','t','/','c','o','p','y','.','b','i','n',0};
static const WCHAR nested[] = {'o','u','t','p','u','t','/','n','e','s','t','e','d','.','b','i','n',0};
static volatile DWORD callbacks;
static volatile DWORD failures;
static volatile DWORD context_value = 0x13579bdf;

static DWORD __stdcall progress(LARGE_INTEGER total, LARGE_INTEGER transferred,
    LARGE_INTEGER stream_size, LARGE_INTEGER stream_transferred, DWORD stream,
    DWORD reason, HANDLE input, HANDLE target, void* context)
{
    if (total.QuadPart != 3 || stream_size.QuadPart != 3 || stream != 1 ||
        transferred.QuadPart > 3 || stream_transferred.QuadPart > 3 ||
        reason > 1 || !input || !target || context != (void*)&context_value) ++failures;
    if (callbacks++ == 0) {
        SetLastError(0x87654321);
        if (GetLastError() != 0x87654321 || !CopyFileExW(source, nested, progress, context, 0, 0)) ++failures;
    }
    return 0;
}

int entry(void)
{
    unsigned char* code = VirtualAlloc(0, 4096, 0x3000, 4);
    if (!code) return 31;
    code[0] = 0xb8;
    code[1] = 13;
    code[2] = code[3] = code[4] = 0;
    code[5] = 0xc3;
    DWORD previous = 0;
    if (!VirtualProtect(code, 4096, 0x20, &previous) || previous != 4) return 32;
    if (!FlushInstructionCache(GetCurrentProcess(), code, 6)) return 33;
    int (*function)(void) = (int (*)(void))code;
    if (function() != 13) return 34;
    if (!VirtualProtect(code, 4096, 4, &previous) || previous != 0x20) return 35;
    code[1] = 23;
    if (!VirtualProtect(code, 4096, 0x20, &previous) || function() != 23) return 36;
    if (!VirtualProtect(code, 4096, 4, &previous)) return 37;
    code[1] = 13;
    if (!VirtualProtect(code, 4096, 0x20, &previous) || function() != 13) return 38;
    if (!VirtualFree(code, 0, 0x8000)) return 39;
    unsigned char* committed = VirtualAlloc(0, 4096, 0x1000, 4);
    if (!committed) return 42;
    committed[0] = 0xa7;
    if (committed[0] != 0xa7 || !VirtualFree(committed, 0, 0x8000)) return 43;
    if (!CopyFileExW(source, output, progress, (void*)&context_value, 0, 0)) return 40;
    if (callbacks < 4 || failures) return 41;
    return 13;
}
