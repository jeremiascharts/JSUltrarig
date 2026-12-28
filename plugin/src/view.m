// What is seen of the plugin on a Mac: the program's page (`../../src/page.m`), in the place that the project's
// window gives it.
#import "../../src/page.h"
#include "engine.h"

@interface NAMED (Sight) : NSObject
@end

@implementation NAMED (Sight) {
@public
    NAMED (Page) *page;
    Engine *engine;
    void (*tick)(void *);
    void *with;
    NSTimer *timer;
    NSString *seen;
}

/// (made when somebody is going to see it: most of the times that a plugin is looked at, nobody is)
- (NAMED (Page) *)page
{
    engine_start(engine);
    return page = page ?: [[NAMED (Page) alloc] initWithFrame:NSMakeRect(0, 0, WIDE, HIGH)];
}

- (void)look
{
    char text[1200];
    BOOL there = engine_page(engine, text, sizeof text);
    NSString *now = @(text);
    if (page.window && ![now isEqual:seen]) {
        seen = now;
        there ? [page show:[NSURL URLWithString:now]] : [page say:now];
    }
    tick(with);     // (the last: the project may do anything when it is told)
}

@end

static NAMED (Sight) *its(Sight *s) { return (__bridge NAMED (Sight) *)s; }

Sight *sight_new(Engine *engine, void (*tick)(void *), void *with)
{
    NAMED (Sight) *s = [NAMED (Sight) new];
    s->engine = engine;
    s->tick = tick;
    s->with = with;
    s->timer = [NSTimer timerWithTimeInterval:0.25 target:s selector:@selector(look) userInfo:nil repeats:YES];
    [NSRunLoop.mainRunLoop addTimer:s->timer forMode:NSRunLoopCommonModes];
    return (__bridge_retained Sight *)s;
}

void sight_free(Sight *of)
{
    NAMED (Sight) *s = (__bridge_transfer NAMED (Sight) *)of;
    [s->timer invalidate];
    [s->page say:@""];
    [s->page removeFromSuperview];
}

void sight_put(Sight *of, void *parent, int w, int h)
{
    NAMED (Sight) *s = its(of);
    if (!parent)
        return [s->page removeFromSuperview];
    sight_size(of, w, h);
    [(__bridge NSView *)parent addSubview:s.page];
}

void sight_size(Sight *of, int w, int h) { its(of).page.frame = NSMakeRect(0, 0, w, h); }

void *sight_view(Sight *of) { return (__bridge void *)its(of).page; }
