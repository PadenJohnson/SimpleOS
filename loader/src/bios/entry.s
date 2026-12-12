// The second stage's start (from the MBR, in real mode at 0000:8000, DL the boot disk) and the
// way back into real mode for BIOS calls. Everything here lies below 64 KiB, so 16-bit code
// can reach it.

.section .text.entry, "ax"
.code16
.global _start
_start:
    cli
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7c00
    mov [theos_boot_drive], dl
    // The A20 line: through the BIOS, then the "fast" gate.
    mov ax, 0x2401
    int 0x15
    in al, 0x92
    test al, 2
    jnz 1f
    or al, 2
    and al, 0xfe
    out 0x92, al
1:
    cli
    lgdt [theos_gdtr16]
    mov eax, cr0
    or eax, 1
    mov cr0, eax
    // jmp far dword 0x18:2f
    .byte 0x66, 0xea
    .long 2f
    .word 0x18
.code32
2:
    mov ax, 0x20
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax
    mov esp, 0x7c00
    cld
    mov edi, offset __bss_start
    mov ecx, offset __bss_end
    sub ecx, edi
    xor eax, eax
    rep stosb
    movzx eax, byte ptr [theos_boot_drive]
    push eax
    call bios_main
3:
    hlt
    jmp 3b

// theos_bios_call(int: u32, regs: *mut Regs): the registers in, `int` in real mode, the
// registers (and flags) out. Regs: eax ebx ecx edx esi edi ebp eflags (u32), ds es (u16).
.global theos_bios_call
theos_bios_call:
    pushad
    mov eax, [esp + 36]
    mov byte ptr [theos_int_no], al
    mov esi, [esp + 40]
    mov edi, offset theos_rm_regs
    mov ecx, 9
    rep movsd
    mov [theos_saved_esp], esp
    // jmp far 0x08:4f (16-bit protected mode)
    .byte 0xea
    .long 4f
    .word 0x08
.code16
4:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax
    mov eax, cr0
    and eax, 0xfffffffe
    mov cr0, eax
    // jmp far 0000:5f (real mode)
    .byte 0xea
    .word 5f
    .word 0
5:
    xor ax, ax
    mov ss, ax
    mov ds, ax
    lidt [theos_rm_idt]
    mov ax, [theos_rm_regs + 34]
    mov es, ax
    mov eax, [theos_rm_regs + 0]
    mov ebx, [theos_rm_regs + 4]
    mov ecx, [theos_rm_regs + 8]
    mov edx, [theos_rm_regs + 12]
    mov esi, [theos_rm_regs + 16]
    mov edi, [theos_rm_regs + 20]
    mov ebp, [theos_rm_regs + 24]
    push word ptr [theos_rm_regs + 32]
    pop ds
    sti
    // int n (n written in above)
    .byte 0xcd
theos_int_no:
    .byte 0
    cli
    mov cs:[theos_rm_regs + 0], eax
    mov cs:[theos_rm_regs + 4], ebx
    mov cs:[theos_rm_regs + 8], ecx
    mov cs:[theos_rm_regs + 12], edx
    mov cs:[theos_rm_regs + 16], esi
    mov cs:[theos_rm_regs + 20], edi
    mov cs:[theos_rm_regs + 24], ebp
    pushfd
    pop dword ptr cs:[theos_rm_regs + 28]
    mov cs:[theos_rm_regs + 32], ds
    mov cs:[theos_rm_regs + 34], es
    xor ax, ax
    mov ds, ax
    lgdt [theos_gdtr16]
    mov eax, cr0
    or eax, 1
    mov cr0, eax
    .byte 0x66, 0xea
    .long 6f
    .word 0x18
.code32
6:
    mov ax, 0x20
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax
    mov esp, [theos_saved_esp]
    mov esi, offset theos_rm_regs
    mov edi, [esp + 40]
    mov ecx, 9
    rep movsd
    popad
    ret

.p2align 3
// The boot protocol's GDT: 16-bit code and data at 0x08 and 0x10, 32-bit at 0x18 and 0x20,
// 64-bit at 0x28 and 0x30.
theos_gdt16:
    .quad 0, 0x00009a000000ffff, 0x000092000000ffff, 0x00cf9a000000ffff, 0x00cf92000000ffff, 0x00af9b000000ffff, 0x00cf93000000ffff
theos_gdtr16:
    .word 55
    .long theos_gdt16
theos_rm_idt:
    .word 0x3ff
    .long 0
.p2align 2
theos_rm_regs:
    .space 36
theos_saved_esp:
    .long 0
.global theos_boot_drive
theos_boot_drive:
    .byte 0
