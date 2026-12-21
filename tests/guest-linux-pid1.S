/* Linux x86-64 test init. No libc, service, or disk access. */
.global _start
.section .text
_start:
    mov $39, %eax                 /* getpid() */
    syscall
    cmp $1, %eax
    jne bad_pid

    mov $173, %eax                /* ioperm(0xe9, 1, 1), if enabled by Linux */
    mov $0xe9, %edi
    mov $1, %esi
    mov $1, %edx
    syscall
    test %rax, %rax
    jne console
    lea marker(%rip), %rsi
    mov $0xe9, %edx
    mov $marker_len, %ecx
    cld
port_loop:
    lodsb
    outb %al, %dx
    loop port_loop
console:
    mov $1, %eax                  /* write(stdout, marker, length) */
    mov $1, %edi
    lea marker(%rip), %rsi
    mov $marker_len, %edx
    syscall
wait:
    mov $34, %eax                 /* pause; host stops after receiving marker */
    syscall
    jmp wait
bad_pid:
    mov $60, %eax                 /* exit(25), never emit PASS outside PID 1 */
    mov $25, %edi
    syscall
.section .rodata
marker:
    .ascii "NATIVE_LINUX_PID1=1\n"
.set marker_len, .-marker
.section .note.GNU-stack,"",@progbits
