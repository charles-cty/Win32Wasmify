/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
#include <stdint.h>
/* The Sail C reference runs one CPU against its private sparse memory. */
extern uint64_t read_mem(uint64_t);
extern void write_mem(uint64_t, uint64_t);
static uint64_t platform_fetch_add(uint64_t address, uint64_t bytes, uint64_t addend)
{
    uint64_t previous = 0;
    for (uint64_t i = 0; i < bytes; ++i) previous |= read_mem(address + i) << (8 * i);
    uint64_t next = previous + addend;
    for (uint64_t i = 0; i < bytes; ++i) write_mem(address + i, next >> (8 * i) & 255);
    return previous;
}
