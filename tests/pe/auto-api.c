typedef unsigned int DWORD;
typedef unsigned int ULONG;
typedef int LONG;
typedef unsigned short WCHAR;
typedef void* HANDLE;
typedef void* HMODULE;
typedef __SIZE_TYPE__ size_t;
typedef struct { DWORD low, high; } FILETIME;
typedef struct { DWORD nLength; void* descriptor; int inherit; } SECURITY_ATTRIBUTES;
typedef struct {
    DWORD dwFileAttributes;
    FILETIME creation, access, write;
    DWORD size_high, size_low, reserved0, reserved1;
    WCHAR name[260], alternate[14];
} WIN32_FIND_DATAW;
_Static_assert(sizeof(WIN32_FIND_DATAW) == 592, "Windows directory record layout");
#define NULL ((void*)0)
#define FALSE 0
#define ERROR_FILE_NOT_FOUND 2
#define ERROR_INVALID_HANDLE 6
#define ERROR_ALREADY_EXISTS 183
#define FILE_ATTRIBUTE_DIRECTORY 16
#define INVALID_FILE_ATTRIBUTES 0xffffffffu
#define INVALID_HANDLE_VALUE ((HANDLE)-1)
#define WINAPI __stdcall
#define API __declspec(dllimport) __stdcall
API int CreateDirectoryW(const WCHAR*, SECURITY_ATTRIBUTES*);
API int RemoveDirectoryW(const WCHAR*);
API DWORD GetFileAttributesW(const WCHAR*);
API DWORD GetLastError(void);
API int SetEnvironmentVariableW(const WCHAR*, const WCHAR*);
API DWORD GetEnvironmentVariableW(const WCHAR*, WCHAR*, DWORD);
API DWORD GetCurrentDirectoryW(DWORD, WCHAR*);
API DWORD GetFullPathNameW(const WCHAR*, DWORD, WCHAR*, WCHAR**);
API HANDLE FindFirstFileW(const WCHAR*, WIN32_FIND_DATAW*);
API int FindClose(HANDLE);
API HMODULE GetModuleHandleW(const WCHAR*);
API void* GetProcAddress(HMODULE, const char*);

__declspec(dllimport) size_t __cdecl strlen(const char*);
__declspec(dllimport) ULONG __stdcall RtlNtStatusToDosError(LONG);
__declspec(dllimport) void __stdcall RtlExitUserProcess(ULONG);

typedef DWORD (WINAPI *Attributes)(const WCHAR*);
typedef size_t (__cdecl *Length)(const char*);

int entry(void)
{
    static const WCHAR directory[] = L"output/auto-directory";
    static const WCHAR variable[] = L"WANI_PE_AUTO_VALUE";
    static const WCHAR value[] = L"A\x0080\x0013";
    WCHAR buffer[256];
    SECURITY_ATTRIBUTES security = {sizeof(security), NULL, FALSE};
    if (!CreateDirectoryW(directory, &security) && GetLastError() != ERROR_ALREADY_EXISTS) return 1;
    if (!(GetFileAttributesW(directory) & FILE_ATTRIBUTE_DIRECTORY)) return 2;
    if (!SetEnvironmentVariableW(variable, value)) return 3;
    if (GetEnvironmentVariableW(variable, buffer, 3) != 4) return 4;
    if (GetEnvironmentVariableW(variable, buffer, 4) != 3) return 5;
    if (buffer[0] != L'A' || buffer[1] != 0x80 || buffer[2] != 0x13 || buffer[3]) return 6;
    if (!GetCurrentDirectoryW(256, buffer)) return 7;
    struct { DWORD before; WCHAR* part; DWORD after; } pointer = {0x418013u, NULL, 0x138041u};
    if (!GetFullPathNameW(L"output/auto-directory", 256, buffer, &pointer.part) || !pointer.part || pointer.part[0] != L'a') return 8;
    if (pointer.before != 0x418013u || pointer.after != 0x138041u) return 18;
    WIN32_FIND_DATAW found;
    HANDLE search = FindFirstFileW(L"output/auto-*", &found);
    if (search == INVALID_HANDLE_VALUE || !(found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)) return 9;
    if (!FindClose(search)) return 10;
    if (strlen("A\x80\x13") != 3) return 11;
    if (RtlNtStatusToDosError((LONG)0xc0000008) != ERROR_INVALID_HANDLE) return 12;
    HMODULE kernel = GetModuleHandleW(L"kernel32.dll");
    HMODULE crt = GetModuleHandleW(L"msvcrt.dll");
    HMODULE nt = GetModuleHandleW(L"ntdll.dll");
    Attributes attributes = (Attributes)GetProcAddress(kernel, "GetFileAttributesW");
    Length length = (Length)GetProcAddress(crt, "strlen");
    if (!attributes || !length || !nt || length("A\x80\x13") != 3) return 14;
    if (!(attributes(directory) & FILE_ATTRIBUTE_DIRECTORY)) return 15;
    if (!RemoveDirectoryW(directory)) return 16;
    if (GetFileAttributesW(directory) != INVALID_FILE_ATTRIBUTES || GetLastError() != ERROR_FILE_NOT_FOUND) return 17;
    RtlExitUserProcess(13);
    return 19;
}
