ENTRY(_start)
SECTIONS
{
  . = 0x8000;
  .text : { *(.text.entry) *(.text .text.*) }
  .rodata : { *(.rodata .rodata.*) }
  .data : { *(.data .data.*) *(.got .got.*) }
  .bss (NOLOAD) : {
    . = ALIGN(16);
    __bss_start = .;
    *(.bss .bss.*) *(COMMON)
    . = ALIGN(16);
    __bss_end = .;
  }
  /DISCARD/ : { *(.eh_frame*) *(.comment) *(.note*) }
}
ASSERT(__bss_end <= 0x60000, "the second stage doesn't fit below 0x60000")
