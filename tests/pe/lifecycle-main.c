#include "lifecycle.h"
API u32 branch_value(void);
API void mark(u32);
API unsigned long long observed(void);
#ifdef WITH_EXIT
__declspec(dllimport) __stdcall void ExitProcess(u32);
#endif
int entry(void) {
    require(observed() == 1234);
    u32 result = branch_value();
    mark(6);
#ifdef WITH_EXIT
    ExitProcess(result);
#endif
    return result;
}
