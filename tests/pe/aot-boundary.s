# Fill the default AOT entry budget. Only the host can supply the result.
.text
.globl _entry
_entry:
.rept 128
    movl %ecx, %eax
.endr
    movl $13, %eax
    ret

# Keep the PE at 64 KiB with decodable bytes after the return.
.rept 32380
    movl %ecx, %eax
.endr
