#!/bin/sh
set -eu
cd "$(dirname "$0")"
: "${WL82:?Path to SDK asm headers}"
: "${PI32:?Path to JieLi pi32v2/bin}"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
grep -E '^#define IRQ_(TICK_TMR|TIMER5)_IDX[[:space:]]' "$WL82/hwi.h" >"$out/irq_ids.h"
"$PI32/clang" -target pi32v2 -mcpu=r3 -ffreestanding -O2 -I"$WL82" -I"$out" -c probe.c -o "$out/probe.o"
"$PI32/ld" -T probe.ld "$out/probe.o" -o "$out/probe.elf"
"$PI32/objcopy" -O binary -j .text "$out/probe.elf" "$out/probe.raw"
python3 -c 'import sys,pathlib;print(pathlib.Path(sys.argv[1]).read_bytes().hex())' "$out/probe.raw" >"$out/guest.hex"
test -s "$out/probe.raw"
if [ "${1:-}" = "--update" ]; then cp "$out/guest.hex" guest.hex; else cmp guest.hex "$out/guest.hex"; fi
