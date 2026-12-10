typedef __UINTPTR_TYPE__ word;
typedef unsigned short WCHAR;
typedef unsigned uint;
__declspec(dllimport) void* __stdcall CreateFileW(const WCHAR*, uint, uint, void*, uint, uint, void*);
__declspec(dllimport) uint __stdcall GetLastError(void);
__declspec(dllimport) uint __stdcall GetFileType(void*);
__declspec(dllimport) int __cdecl _time32(int*);
__declspec(dllimport) int __cdecl _o__open_osfhandle(word, int);
__declspec(dllimport) word __cdecl _o__get_osfhandle(int);
__declspec(dllimport) int __cdecl _o__close(int);
__declspec(dllimport) int __cdecl _o__dup(int);
__declspec(dllimport) int __cdecl _o__setmode(int, int);
__declspec(dllimport) int __cdecl _o__write(int, const void*, uint);
__declspec(dllimport) int __cdecl _o__read(int, void*, uint);
__declspec(dllimport) int __cdecl _o__lseek(int, int, int);
__declspec(dllimport) int __cdecl _o__tell(int);

int entry(void)
{
    struct { uint before; int value; uint after; } time = {0x418013ff, 0, 0xff138041};
    const int seconds = _time32(&time.value);
    if (seconds <= 0 || seconds != time.value || time.before != 0x418013ff || time.after != 0xff138041) return 21;
    void* handle = CreateFileW(L"output\\crt-alias.bin", 0xc0000000, 1, 0, 2, 0x80, 0);
    if (handle == (void*)(word)-1) return 22;
    int file = _o__open_osfhandle((word)handle, 0x8002);
    if (file < 0 || _o__get_osfhandle(file) != (word)handle) return 23;
    if (_o__setmode(file, 0x8000) < 0) return 24;
    const unsigned char bytes[] = {0x41, 0x80, 0x13};
    if (_o__write(file, bytes, sizeof(bytes)) != 3 || _o__tell(file) != 3) return 25;
    const int other = _o__dup(file);
    if (other < 0 || _o__close(file)) return 26;
    if (_o__lseek(other, -2, 1) != 1) return 27;
    unsigned char tail[] = {0x93, 0x93, 0x93, 0x93};
    if (_o__read(other, tail + 1, 2) != 2 || tail[0] != 0x93 || tail[1] != 0x80 ||
        tail[2] != 0x13 || tail[3] != 0x93 || _o__tell(other) != 3) return 28;
    if (_o__close(other)) return 29;
    if (GetFileType(handle) != 0 || GetLastError() != 6) return 30;
    return 13;
}
