// A fault must reach Windows exception dispatch even without an import table.
int entry(void)
{
    return *(volatile int*)0x50000;
}
