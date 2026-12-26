// Independent WL82 test. RAM mailbox and stack are test-only addresses.
#include "WL82.h"
#include "irq_ids.h"
#define MEM(a) (*(volatile unsigned *)(a))
#define MAIL(i) MEM(0x01c01000u+4*(i))
#define VEC(n) MEM(0x01c7fe00u+4*(n))
#define ENABLE(n) MEM(0x01eef100u+4*((n)/8)) = 3u << (4*((n)%8))
_Static_assert(JL_AUDIO_BASE == 0x12f00 && JL_ALNK1_BASE == 0x15100,"map");
_Static_assert(__builtin_offsetof(JL_AUDIO_TypeDef,ADC_CON)==64,"ADC");
static void other(void) {
    MAIL(1)=0x2222;
    for (;;) asm volatile("nop");
}
__attribute__((interrupt(""))) static void timer(void) {
    JL_TIMER5->CON=0x4000;
    MAIL(2)++;
}
__attribute__((interrupt(""))) static void tick(void) {
    MAIL(3)++;
    MEM(0x01eef0ec)=MAIL(3)<3 ? 0x41 : 0x40;
}
__attribute__((section(".entry"))) void start(unsigned *info) {
    MAIL(0)=(unsigned)info;
    MAIL(5)=*info;
    MEM(0x01c7fff8)=(unsigned)other;
    MEM(0x10008)=8;
    VEC(IRQ_TIMER5_IDX)=(unsigned)timer;
    VEC(IRQ_TICK_TMR_IDX)=(unsigned)tick;
    ENABLE(IRQ_TIMER5_IDX);
    ENABLE(IRQ_TICK_TMR_IDX);
    JL_TIMER5->PRD=600;
    JL_TIMER5->CON=1;
    MEM(0x01eef0f4)=3960000;
    MEM(0x01eef0ec)=1;
    asm volatile("icfg = %0" :: "r"(0x100u) : "memory");
    asm volatile("sti" ::: "memory");
    while(MAIL(1)!=0x2222 || MAIL(2)!=1 || MAIL(3)!=3) {}
    MAIL(4)=0x600d;
    for (;;) asm volatile("nop");
}
