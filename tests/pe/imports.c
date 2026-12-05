__declspec(dllimport) unsigned int named(unsigned int value);
__declspec(dllimport) unsigned int ordinal(unsigned int value);

int entry(void) {
    return (int)ordinal(named(11));
}
