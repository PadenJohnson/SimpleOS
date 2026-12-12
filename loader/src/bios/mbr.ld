ENTRY(_mbr)
SECTIONS
{
  . = 0x7c00;
  .text : { *(.text.mbr) }
  /DISCARD/ : { *(.text .text.*) *(.rodata .rodata.*) *(.data .data.*) *(.bss .bss.*) *(.eh_frame*) *(.comment) *(.note*) }
}
ASSERT(. <= 0x7c00 + 440, "the first stage is bigger than 440 bytes")
