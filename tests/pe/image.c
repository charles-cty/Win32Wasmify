typedef unsigned int u32;

static const u32 initial = 13;
static const u32 *volatile source = &initial;
static volatile u32 state;

int entry(void) {
    u32 total = *source + state;
    state = total;
    return (int)total;
}
