/* Thin C type checks at the WANI Win32 SDK boundary. */
#include <stdint.h>
#include <windows.h>
#include <wani-sdk.h>

_Static_assert(sizeof(void*) == 8 && sizeof(DWORD) == 4 && sizeof(WCHAR) == 2,
               "The native bridge requires the WANI wasm64 SDK");

void w32w_sdk_initialize(void) { (void)wani_initialize_guest(); }
uint64_t w32w_swap_last_error_storage(uint64_t address)
{
    return (uintptr_t)wani_swap_last_error_storage((uint32_t*)(uintptr_t)address);
}
uint32_t w32w_GetLastError(void) { return GetLastError(); }
void w32w_SetLastError(uint32_t error) { SetLastError(error); }
uint64_t w32w_GetStdHandle(uint32_t kind) { return (uintptr_t)GetStdHandle(kind); }
uint32_t w32w_CloseHandle(uint64_t handle) { return CloseHandle((HANDLE)(uintptr_t)handle); }
uint32_t w32w_FlushFileBuffers(uint64_t handle) { return FlushFileBuffers((HANDLE)(uintptr_t)handle); }
uint32_t w32w_GetFileType(uint64_t handle) { return GetFileType((HANDLE)(uintptr_t)handle); }

uint32_t w32w_ReadFile(uint64_t handle, uint64_t buffer, uint32_t length, uint64_t count)
{
    return ReadFile((HANDLE)(uintptr_t)handle, (void*)(uintptr_t)buffer,
                    length, (DWORD*)(uintptr_t)count, NULL);
}
uint32_t w32w_WriteFile(uint64_t handle, uint64_t buffer, uint32_t length, uint64_t count)
{
    return WriteFile((HANDLE)(uintptr_t)handle, (const void*)(uintptr_t)buffer,
                     length, (DWORD*)(uintptr_t)count, NULL);
}
uint64_t w32w_CreateFileW(uint64_t name, uint32_t access, uint32_t share,
                         uint32_t creation, uint32_t flags, uint64_t template_file)
{
    return (uintptr_t)CreateFileW((const WCHAR*)(uintptr_t)name, access, share,
                                  NULL, creation, flags, (HANDLE)(uintptr_t)template_file);
}
uint64_t w32w_CreateFileA(uint64_t name, uint32_t access, uint32_t share,
                         uint32_t creation, uint32_t flags, uint64_t template_file)
{
    return (uintptr_t)CreateFileA((const char*)(uintptr_t)name, access, share,
                                  NULL, creation, flags, (HANDLE)(uintptr_t)template_file);
}
uint32_t w32w_SetFilePointerEx(uint64_t handle, uint64_t distance, uint64_t* output, uint32_t method)
{
    LARGE_INTEGER move, position;
    move.QuadPart = (int64_t)distance;
    const BOOL ok = SetFilePointerEx((HANDLE)(uintptr_t)handle, move, output ? &position : NULL, method);
    if (ok && output) *output = (uint64_t)position.QuadPart;
    return ok;
}
uint32_t w32w_GetFileSizeEx(uint64_t handle, uint64_t* output)
{
    LARGE_INTEGER size;
    const BOOL ok = GetFileSizeEx((HANDLE)(uintptr_t)handle, &size);
    if (ok) *output = (uint64_t)size.QuadPart;
    return ok;
}
uint32_t w32w_QueryPerformanceCounter(uint64_t* output)
{
    LARGE_INTEGER count;
    const BOOL ok = QueryPerformanceCounter(&count);
    if (ok) *output = (uint64_t)count.QuadPart;
    return ok;
}
uint32_t w32w_QueryPerformanceFrequency(uint64_t* output)
{
    LARGE_INTEGER frequency;
    const BOOL ok = QueryPerformanceFrequency(&frequency);
    if (ok) *output = (uint64_t)frequency.QuadPart;
    return ok;
}
uint32_t w32w_GetCurrentProcessId(void) { return GetCurrentProcessId(); }
uint32_t w32w_GetCurrentThreadId(void) { return GetCurrentThreadId(); }
uint32_t w32w_GetTickCount(void) { return GetTickCount(); }
uint64_t w32w_GetTickCount64(void) { return GetTickCount64(); }
void w32w_Sleep(uint32_t milliseconds) { Sleep(milliseconds); }
