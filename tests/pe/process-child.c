/* SPDX-License-Identifier: Apache-2.0 */
typedef unsigned long DWORD;
typedef int BOOL;
typedef void* HANDLE;
#define IMPORT __declspec(dllimport)
#define WINAPI __stdcall
IMPORT HANDLE WINAPI CreateFileW(const unsigned short*, DWORD, DWORD, void*, DWORD, DWORD, HANDLE);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void*, DWORD, DWORD*, void*);
IMPORT BOOL WINAPI CloseHandle(HANDLE);
IMPORT DWORD WINAPI GetCurrentProcessId(void);
IMPORT HANDLE WINAPI GetStdHandle(DWORD);

int entry(void)
{
    static const unsigned char data[] = {0x13, 0x80, 0x41, 0, 0xff};
    static const unsigned short path[] = L"C:\\output\\pe-child.bin";
    HANDLE file = CreateFileW(path, 0x40000000, 1, 0, 2, 0x80, 0);
    if (file == (HANDLE)(__UINTPTR_TYPE__)-1 || !GetCurrentProcessId()) return 1;
    DWORD count;
    if (!WriteFile(file, data, sizeof(data), &count, 0) || count != sizeof(data) || !CloseHandle(file)) return 2;
    static const unsigned char log[] = {0xff, 0, 0x41, 0x80, 0x13};
    if (!WriteFile(GetStdHandle((DWORD)-11), log, sizeof(log), &count, 0) || count != sizeof(log)) return 3;
    return 37;
}
