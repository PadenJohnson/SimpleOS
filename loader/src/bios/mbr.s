// The first stage, in the disk's first sector (440 bytes before the disk signature and the
// partition table): reads the second stage from the sectors after the GPT's partition array
// (where `mkimg bios-install` put it, and wrote where and how long into `dap` and
// `stage2_count`) to 0000:8000 and jumps there, the boot disk in DL.

.section .text.mbr, "ax"
.code16
.global _mbr
_mbr:
    jmp 1f
    nop
    // (Room for a FAT boot record some BIOSes look for, or write into.)
    .space 0x5a - 3
1:
    cli
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7c00
    // jmp far 0000:2f (some BIOSes start here as 07C0:0000)
    .byte 0xea
    .word 2f
    .word 0
2:
    sti
    cld
    test dl, 0x80
    jnz 3f
    mov dl, 0x80
3:
    mov [drive], dl
    mov ah, 0x41
    mov bx, 0x55aa
    int 0x13
    jc no_ext
    cmp bx, 0xaa55
    jne no_ext
    mov cx, [stage2_count]
4:
    mov ax, cx
    cmp ax, 64
    jbe 5f
    mov ax, 64
5:
    mov [dap + 2], ax
    push cx
    push ax
    mov si, offset dap
    mov dl, [drive]
    mov ah, 0x42
    int 0x13
    pop ax
    pop cx
    jc read_err
    mov bx, ax
    shl bx, 5
    add [dap + 6], bx
    movzx eax, ax
    add dword ptr [dap + 8], eax
    adc dword ptr [dap + 12], 0
    sub cx, ax
    jnz 4b
    mov dl, [drive]
    // jmp far 0000:8000
    .byte 0xea
    .word 0x8000
    .word 0
no_ext:
    mov si, offset msg_ext
    jmp err
read_err:
    mov si, offset msg_read
err:
    lodsb
    test al, al
    jz 9f
    mov ah, 0x0e
    mov bx, 7
    int 0x10
    jmp err
9:
    hlt
    jmp 9b
msg_read:
    .asciz "Theos: the disk couldn't be read."
msg_ext:
    .asciz "Theos: this BIOS can't read disks by block number."
.p2align 2
// Disk address packet: size, 0, sectors, offset, segment, first sector (64 bits).
dap:
    .byte 0x10, 0
    .word 0
    .word 0
    .word 0x0800
    .quad 0
stage2_count:
    .word 0
drive:
    .byte 0
    .byte 0
    .ascii "THEOSMBR"
