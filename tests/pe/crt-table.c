typedef unsigned uint;
typedef int (__cdecl* callback)(void);
typedef struct { callback* first; callback* last; callback* end; } table;
__declspec(dllimport) int __cdecl _initialize_onexit_table(table*);
__declspec(dllimport) int __cdecl _register_onexit_function(table*, callback);
__declspec(dllimport) int __cdecl _execute_onexit_table(table*);
__declspec(dllimport) int __cdecl _o__initialize_onexit_table(table*);

static table normal, other;
static char events[256];
static uint count, failed;

static int late(void) { events[count++] = 'L'; return 99; }
static int first(void) { events[count++] = 'A'; return 98; }
static int second(void)
{
    events[count++] = 'B';
    if (_register_onexit_function(&normal, late)) failed = 1;
    return 97;
}
static int nested(void)
{
    events[count++] = 'N';
    if (_execute_onexit_table(&other)) failed = 2;
    events[count++] = 'E';
    return 96;
}
static int repeated(void) { events[count++] = 'R'; return 95; }

int entry(void)
{
    if (_initialize_onexit_table(0) != -1 || _register_onexit_function(0, first) != -1 ||
        _execute_onexit_table(0) != -1) return 21;
    if (_initialize_onexit_table(&normal) || normal.first != normal.last || normal.first != normal.end ||
        _execute_onexit_table(&normal)) return 22;
    if (_register_onexit_function(&normal, 0) || _register_onexit_function(&normal, first) ||
        _register_onexit_function(&normal, second) || _o__initialize_onexit_table(&normal)) return 23;
    if (_execute_onexit_table(&normal) || failed || count != 3 || events[0] != 'B' ||
        events[1] != 'L' || events[2] != 'A') return 24;
    if (normal.first != normal.last || normal.first != normal.end || _execute_onexit_table(&normal) || count != 3)
        return 25;
    if (_initialize_onexit_table(&other)) return 26;
    for (uint index = 0; index < 70; ++index) if (_register_onexit_function(&other, repeated)) return 27;
    if (_execute_onexit_table(&normal) || count != 3 || _execute_onexit_table(&other) || count != 73) return 28;
    for (uint index = 3; index < 73; ++index) if (events[index] != 'R') return 29;
    if (_register_onexit_function(&other, first) || _register_onexit_function(&normal, nested) ||
        _execute_onexit_table(&normal) || failed || count != 76 || events[73] != 'N' ||
        events[74] != 'A' || events[75] != 'E') return 30;
    if (_register_onexit_function(&normal, second) || _execute_onexit_table(&normal) ||
        count != 78 || events[76] != 'B' || events[77] != 'L') return 31;
    if (_register_onexit_function(&normal, first)) return 32;
    table copied = normal;
    if (_initialize_onexit_table(&normal) || _execute_onexit_table(&copied) || count != 79 || events[78] != 'A')
        return 33;
    normal = copied;
    return 13;
}
