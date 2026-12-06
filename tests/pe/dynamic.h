#include "lifecycle.h"
API void* __stdcall LoadLibraryA(const char*);
API void* __stdcall LoadLibraryW(const unsigned short*);
API int __stdcall FreeLibrary(void*);
API void* __stdcall GetModuleHandleA(const char*);
API void* __stdcall GetProcAddress(void*, const char*);
API void __stdcall SetLastError(u32);
API u32 __stdcall GetLastError(void);
typedef void (*Recorder)(u32, u32, void*);
static void record_event(u32 tag, u32 reason, void* reserved) {
    Recorder record = (Recorder)GetProcAddress(GetModuleHandleA(0), "record");
    require(record != 0);
    record(tag, reason, reserved);
}
