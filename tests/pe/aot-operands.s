# Both moves to EAX must use the source selected at their own address.
.text
.globl _entry
_entry:
    movl $5, %ecx
    movl $21, %edx
    movl %ecx, %eax
    movl %eax, %ebx
    movl %edx, %eax
    subl %ebx, %eax
    addl $-3, %eax
    ret
