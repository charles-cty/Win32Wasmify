typedef unsigned uint;
typedef __SIZE_TYPE__ size_t;
typedef __UINTPTR_TYPE__ word;
typedef unsigned short WCHAR;
typedef int (__cdecl* comparison)(const void*,const void*);
typedef int (__cdecl* secure_comparison)(void*,const void*,const void*);
typedef void (__cdecl* invalid_handler)(const WCHAR*,const WCHAR*,const WCHAR*,uint,word);
__declspec(dllimport) void __cdecl qsort(void*,size_t,size_t,comparison);
__declspec(dllimport) void __cdecl qsort_s(void*,size_t,size_t,secure_comparison,void*);
__declspec(dllimport) void __cdecl _o_qsort(void*,size_t,size_t,comparison);
__declspec(dllimport) void* __cdecl bsearch(const void*,const void*,size_t,size_t,comparison);
__declspec(dllimport) void* __cdecl bsearch_s(const void*,const void*,size_t,size_t,secure_comparison,void*);
__declspec(dllimport) void* __cdecl _o_bsearch(const void*,const void*,size_t,size_t,comparison);
__declspec(dllimport) invalid_handler __cdecl _set_invalid_parameter_handler(invalid_handler);
__declspec(dllimport) int __cdecl _set_errno(int);
__declspec(dllimport) int __cdecl _get_errno(int*);
__declspec(dllimport) uint __stdcall GetEnvironmentVariableW(const WCHAR*,WCHAR*,uint);
__declspec(dllimport) __attribute__((returns_twice)) int __cdecl _setjmp(void*,void*);
__declspec(dllimport) __attribute__((noreturn)) void __cdecl longjmp(void*,int);
static uint calls, failed, nested, descending, invalid_calls;
static word cookie;
static __attribute__((aligned(16))) unsigned long long jump[64];
static int __cdecl transfer(const void* a,const void* b)
{
    ++calls;
    longjmp(jump,17);
}
static void __cdecl invalid(const WCHAR* e,const WCHAR* f,const WCHAR* p,uint line,word reserved)
{
    int error=0;
    if(e || f || p || line || reserved || _get_errno(&error) || error!=22) failed=1;
    ++invalid_calls;
}
static int __cdecl compare(const void* a,const void* b)
{
    ++calls;
    if(nested) {
        nested=0;
        unsigned char other[]={3,1,2};
        qsort(other,3,1,compare);
        if(other[0]!=1 || other[1]!=2 || other[2]!=3) failed=2;
    }
    unsigned char left=*(const unsigned char*)a,right=*(const unsigned char*)b;
    if(left==right) return 0;
    return ((left<right)^descending)?(-2147483647-1):2147483647;
}
static int __cdecl secure(void* context,const void* a,const void* b)
{
    if((word)context!=cookie) failed=3;
    return compare(a,b);
}
static int __cdecl null_key(const void* a,const void* b)
{
    if(a || !b) failed=4;
    ++calls;
    return 0;
}
static unsigned char bytes[8192];
int entry(void)
{
    WCHAR mode[2]={0};
    GetEnvironmentVariableW((const WCHAR*)L"CRT_COMPARE_MODE",mode,2);
    if(mode[0]=='1') { qsort(0,1,1,compare); return 60; }
    if(mode[0]=='2' || mode[0]=='3') {
        bytes[0]=3; bytes[1]=1; bytes[2]=2;
        int result=_setjmp(jump,0);
        if(!result) {
            if(mode[0]=='2') qsort(bytes,3,1,transfer);
            else bsearch(bytes,bytes,3,1,transfer);
            return 61;
        }
        if(result!=17 || calls!=1 || bytes[0]!=3 || bytes[1]!=1 || bytes[2]!=2) return 29;
        qsort(bytes,3,1,compare);
        return bytes[0]==1 && bytes[1]==2 && bytes[2]==3 ? 13:30;
    }
    cookie=(word)-3;
    uint seed=0x418013ff;
    for(uint iteration=0;iteration<36;++iteration) {
        const uint counts[]={0,1,2,3,7,8,9,31,32,33,65,129};
        const uint sizes[]={1,3,257};
        uint count=counts[iteration%12],size=sizes[iteration/12];
        if(count*size>sizeof(bytes)) continue;
        uint histogram[16];
        for(uint i=0;i<16;++i) histogram[i]=0;
        for(uint i=0;i<count;++i) {
            seed=seed*1664525+1013904223;
            unsigned char value=(unsigned char)(seed>>28);
            ++histogram[value];
            for(uint j=0;j<size;++j) bytes[i*size+j]=value;
        }
        nested=1;
        descending=0;
        if(iteration&1) qsort_s(bytes,count,size,secure,(void*)cookie);
        else _o_qsort(bytes,count,size,compare);
        uint expected=0;
        for(uint i=0;i<count;++i) {
            while(!histogram[expected]) ++expected;
            --histogram[expected];
            for(uint j=0;j<size;++j) if(bytes[i*size+j]!=expected) return 21;
        }
        for(uint key=0;key<17;++key) {
            unsigned char value=(unsigned char)key;
            void* found=(iteration&1)?bsearch_s(&value,bytes,count,size,secure,(void*)cookie):
                _o_bsearch(&value,bytes,count,size,compare);
            uint exists=0;
            for(uint i=0;i<count;++i) if(bytes[i*size]==key) exists=1;
            if(exists!=!!found) return 22;
            if(found && (*(unsigned char*)found!=key || ((word)found-(word)bytes)%size)) return 23;
        }
        nested=0;
        descending=1;
        qsort(bytes,count,size,compare);
        for(uint i=1;i<count;++i) if(bytes[i*size]>bytes[(i-1)*size]) return 24;
    }
    if(failed || !calls) return 25;
    calls=0;
    unsigned char value=1;
    if(bsearch(0,&value,1,1,null_key)!=&value || calls!=1 || failed) return 26;
    if(_set_invalid_parameter_handler(invalid)) return 27;
    for(uint variant=0;variant<8;++variant) {
        void* base=(variant&1)?0:&value;
        uint count=(variant&2)?0:1,size=(variant&4)?0:1;
        uint rejected=(!base && count)||!size;
        for(uint kind=0;kind<8;++kind) {
            uint before=invalid_calls;
            _set_errno(0);
            if(kind==0) qsort(base,count,size,compare);
            if(kind==1) qsort_s(base,count,size,secure,(void*)cookie);
            if(kind==2) bsearch(&value,base,count,size,compare);
            if(kind==3) bsearch_s(&value,base,count,size,secure,(void*)cookie);
            if(kind==4) qsort(base,count,size,0);
            if(kind==5) qsort_s(base,count,size,0,0);
            if(kind==6) bsearch(&value,base,count,size,0);
            if(kind==7) bsearch_s(&value,base,count,size,0,0);
            int error=0;
            uint invalid_expected=rejected || kind>=4;
            if(_get_errno(&error) || error!=(invalid_expected?22:0) ||
                invalid_calls!=before+invalid_expected || failed) return 28;
        }
    }
    _set_invalid_parameter_handler(0);
    return 13;
}
