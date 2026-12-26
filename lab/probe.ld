ENTRY(start)
SECTIONS {
 . = 0x02000120;
 .text : { *(.entry) *(.text*) *(.rodata*) }
}
