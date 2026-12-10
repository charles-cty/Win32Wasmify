typedef unsigned uint;
__declspec(dllimport) void __cdecl _register_thread_local_exe_atexit_callback(void (__stdcall*)(void*, uint, void*));
__declspec(dllimport) int __cdecl _crt_atexit(void (__cdecl*)(void));
__declspec(dllimport) int __cdecl _crt_at_quick_exit(void (__cdecl*)(void));
__declspec(dllimport) void __cdecl _cexit(void);
__declspec(dllimport) void __cdecl _c_exit(void);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl exit(int);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl _exit(int);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl quick_exit(int);
__declspec(dllimport) __attribute__((noreturn)) void __stdcall ExitProcess(uint);
#ifdef WITH_LOG
__declspec(dllimport) void* __stdcall GetStdHandle(uint);
__declspec(dllimport) int __stdcall WriteFile(void*, const void*, uint, uint*, void*);
#endif
#ifdef WITH_BUFFER
__declspec(dllimport) void* __cdecl __acrt_iob_func(uint);
__declspec(dllimport) int __cdecl setvbuf(void*, char*, int, __SIZE_TYPE__);
__declspec(dllimport) int __cdecl fputs(const char*, void*);
static char output_buffer[4096];
#endif

static char events[256];
static uint count, recursive;
static void record(char event)
{
    if (count == sizeof(events)) ExitProcess(91);
    events[count++] = event;
#ifdef WITH_LOG
    uint written = 0;
    if (!WriteFile(GetStdHandle((uint)-11), &event, 1, &written, 0) || written != 1) ExitProcess(92);
#endif
}
static void late(void) { record('L'); }
static void first(void) { record('A'); }
static void second(void) { record('B'); if (_crt_atexit(late)) ExitProcess(93); }
static void repeated(void) { record('R'); }
static void quick_first(void) { record('P'); }
static void quick_second(void) { record('Q'); if (_crt_at_quick_exit(late)) ExitProcess(94); }
static void __stdcall tls(void* module, uint reason, void* reserved)
{
    if (module || reason || reserved) ExitProcess(95);
    record('T');
    if (recursive) { recursive = 0; _cexit(); }
}
static int matches(const char* expected, uint length)
{
    if (count != length) return 0;
    for (uint index = 0; index < length; ++index) if (events[index] != expected[index]) return 0;
    return 1;
}

int entry(void)
{
#ifdef WITH_BUFFER
    void* output = __acrt_iob_func(1);
    if (setvbuf(output, output_buffer, 0, sizeof(output_buffer)) || fputs("Z", output) < 0) return 29;
    _c_exit();
#endif
    _register_thread_local_exe_atexit_callback(0);
    _register_thread_local_exe_atexit_callback(tls);
    if (_crt_atexit(0) || _crt_atexit(first) || _crt_atexit(second) ||
        _crt_at_quick_exit(quick_first) || _crt_at_quick_exit(quick_second)) return 21;
    record('1');
#if defined(DUPLICATE_TLS)
    _register_thread_local_exe_atexit_callback(tls);
    return 22;
#elif defined(FULL_EXIT)
#ifdef WITH_BUFFER
    _cexit();
    if (fputs("Y", output) < 0) return 30;
#endif
    exit(13);
#elif defined(QUICK_EXIT)
    quick_exit(13);
#elif defined(IMMEDIATE_EXIT)
    _exit(13);
#endif
    _c_exit();
    record('2');
    _cexit();
    record('3');
    _cexit();
    record('4');
    _cexit();
    record('5');
    if (!matches("12TBLA3T4T5", 11)) return 23;
    for (uint index = 0; index < 40; ++index) if (_crt_atexit(repeated)) return 24;
    _cexit();
    if (count != 52 || events[11] != 'T') return 25;
    for (uint index = 12; index < 52; ++index) if (events[index] != 'R') return 26;
    recursive = 1;
    if (_crt_atexit(repeated)) return 27;
    _cexit();
    if (count != 55 || events[52] != 'T' || events[53] != 'T' || events[54] != 'R') return 28;
    return 13;
}
