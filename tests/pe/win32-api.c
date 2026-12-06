typedef unsigned int DWORD;
typedef unsigned short WCHAR;
typedef void* HANDLE;
typedef struct { long long QuadPart; } LARGE_INTEGER;
#define API __declspec(dllimport) __stdcall
API void SetLastError(DWORD);
API DWORD GetLastError(void);
API HANDLE GetStdHandle(DWORD);
API int WriteFile(HANDLE, const void*, DWORD, DWORD*, void*);
API HANDLE CreateFileW(const WCHAR*, DWORD, DWORD, void*, DWORD, DWORD, HANDLE);
API int SetFilePointerEx(HANDLE, LARGE_INTEGER, LARGE_INTEGER*, DWORD);
API int GetFileSizeEx(HANDLE, LARGE_INTEGER*);
API int FlushFileBuffers(HANDLE);
API int CloseHandle(HANDLE);
API int QueryPerformanceCounter(LARGE_INTEGER*);
API int QueryPerformanceFrequency(LARGE_INTEGER*);
API unsigned long long GetTickCount64(void);

static const char message[] = "Sail to Zig to WANI\n";
static const WCHAR name[] = {'o','u','t','p','u','t','/','b','r','i','d','g','e','.','b','i','n',0};

int entry(void)
{
    SetLastError(0xfedcba98u);
    if (GetLastError() != 0xfedcba98u) return 1;
    HANDLE console = GetStdHandle((DWORD)-11);
    if (console == (HANDLE)-1) return 2;
    DWORD written = 0;
    if (!WriteFile(console, message, sizeof(message) - 1, &written, 0)
        || written != sizeof(message) - 1) return 3;
    HANDLE file = CreateFileW(name, 0xc0000000u, 1, 0, 1, 0x80, 0);
    if (file == (HANDLE)-1) return 4;
    LARGE_INTEGER move, position;
    move.QuadPart = 0x100000005LL;
    if (!SetFilePointerEx(file, move, &position, 0) || position.QuadPart != move.QuadPart) return 5;
    move.QuadPart = 0;
    if (!SetFilePointerEx(file, move, &position, 1) || position.QuadPart != 0x100000005LL) return 6;
    if (!SetFilePointerEx(file, move, 0, 0)) return 7;
    if (!WriteFile(file, message, sizeof(message) - 1, &written, 0)
        || written != sizeof(message) - 1 || !FlushFileBuffers(file)) return 8;
    if (!GetFileSizeEx(file, &position) || position.QuadPart != sizeof(message) - 1) return 9;
    if (!CloseHandle(file)) return 10;
    if (!QueryPerformanceCounter(&position) || position.QuadPart <= 0) return 11;
    if (!QueryPerformanceFrequency(&position) || position.QuadPart <= 0) return 12;
    if (!GetTickCount64()) return 14;
    return 13;
}
