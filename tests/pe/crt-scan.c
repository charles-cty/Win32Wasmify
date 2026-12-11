typedef unsigned uint;
typedef __UINTPTR_TYPE__ word;
typedef unsigned short WCHAR;
typedef unsigned long long u64;
int _fltused;
typedef int (__cdecl* scan_fn)(u64, const void*, word, const void*, void*, void*);
__declspec(dllimport) void* __stdcall LoadLibraryW(const WCHAR*);
__declspec(dllimport) void* __stdcall GetProcAddress(void*, const char*);
static int scan(scan_fn function, u64 options, const void* input, word length, const void* format, ...)
{
    __builtin_va_list args;
    __builtin_va_start(args, format);
    int result = function(options, input, length, format, 0, args);
    __builtin_va_end(args);
    return result;
}
int entry(void)
{
    void* module = LoadLibraryW((const WCHAR*)L"ucrtbase.dll");
    if (!module) return 21;
    scan_fn narrow = (scan_fn)GetProcAddress(module,"__stdio_common_vsscanf");
    scan_fn wide = (scan_fn)GetProcAddress(module,"_o___stdio_common_vswscanf");
    if (!narrow || !wide) return 22;
    int integer = 0;
    word native = 0;
    uint single = 0;
    u64 real = 0;
    if (scan(narrow, 0, "-7 4294967297 1.25 2.5", (word)-1, "%ld %Iu %f %Lf",
        &integer, &native, &single, &real) != 4 || integer != -7 ||
        native != (sizeof(word)==4 ? 1 : (word)0x100000001ULL) || single != 0x3fa00000 || real != 0x4004000000000000ULL) return 23;
    for(uint mode=0;mode<4;++mode) {
        unsigned char buffer[16];
        for(uint i=0;i<16;++i) buffer[i]=0x53;
        if(scan(wide,mode,(const WCHAR*)L"ab cd",(word)-1,(const WCHAR*)L"%s",buffer,16u)!=1) return 24;
        if(mode&2) {
            if(buffer[0]!='a'||buffer[1]||buffer[2]!='b'||buffer[3]||buffer[4]||buffer[5]) return 25;
        } else if(buffer[0]!='a'||buffer[1]!='b'||buffer[2]||buffer[3]!=0x53) return 26;
    }
    unsigned char short_buffer[4]={0x53,0x53,0x53,0x53};
    if(scan(narrow,1,"abcd",(word)-1,"%s",short_buffer,3u)!=0 ||
        short_buffer[0] || short_buffer[1]!='b' || short_buffer[2]!=0x53 || short_buffer[3]!=0x53) return 27;
    u64 counts[3]={0xabcdef12418013ffULL,0xabcdef12418013ffULL,0xabcdef12418013ffULL};
    if(scan(narrow,0,"12",(word)-1,"%hhn%hn%I64n%d",&counts[0],&counts[1],&counts[2],&integer)!=1 ||
        counts[0]!=0xabcdef1241801300ULL || counts[1]!=0xabcdef1241800000ULL || counts[2] || integer!=12) return 28;
    char text[8];
    if(scan(narrow,0,"xyabc,17",(word)-1,"%*2c%3[a-z],%d",text,&integer)!=2 ||
        text[0]!='a'||text[1]!='b'||text[2]!='c'||text[3]||integer!=17) return 29;
    const char unterminated[2]={'1','2'};
    if(scan(narrow,0,unterminated,2,"%d",&integer)!=1 || integer!=12) return 30;
    return 13;
}
