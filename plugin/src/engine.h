// The two ends of the plugin that don't know what a plugin format is. In Rust (`lib.rs`), the program
// that plays, which is a process of its own; and what is seen of it (`view.m`, `view.cpp`).
#pragma once
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#ifdef __cplusplus
extern "C" {
#endif

typedef struct Engine Engine;

// Nothing begins yet: projects are opened and plugins are looked at without waiting for anything.
Engine *engine_new(void);
void engine_free(Engine *);
// Begins the program if it isn't there. It comes back at once.
void engine_start(Engine *);
// `n` frames from one or two channels to one or two, which may be the same memory. `most`: the most that
// the project is going to ask for at once. For the audio's thread: until the program is there it is
// silence; offline, it waits for it.
void engine_process(Engine *, double rate, int most, int offline, const float *const *in, int ins, float *const *out,
                    int outs, int n);
// The frames that the sound comes later, at that rate.
uint32_t engine_latency(Engine *, double rate);
// What the project keeps: `to` is called once with it.
void engine_state(Engine *, void (*to)(void *with, const uint8_t *bytes, size_t n), void *with);
// 0: it isn't one of these.
int engine_set_state(Engine *, const uint8_t *bytes, size_t n);
// What has changed since this was last asked. (PARAMS: the program moved something that is automated.)
enum { LATENCY = 1, STATE = 2, PARAMS = 4 };
int engine_news(Engine *);

// What a project automates, for both formats, each with its number for good: the preset (0: as it is; 1 to 32),
// the scene (0: as it is; 1 to 4, as UltraRig's editor has them) and whether each of the first eight NAM
// captures plays (0 or 1), counting along the pedals. `lib.rs` and `src/app/daw.rs` know the same.
enum { PARAMETERS = 10, PRESETS = 32, SCENES = 4 };
// The project sets one, from any thread.
void engine_ask(Engine *, uint32_t id, int value);
// What the project shows of it, without asking for it.
void engine_show(Engine *, uint32_t id, int value);
int engine_param(Engine *, uint32_t id);
static inline int param_most(uint32_t id) { return id == 0 ? PRESETS : id == 1 ? SCENES : 1; }
static inline void param_name(uint32_t id, char name[16])
{
    if (id < 2)
        snprintf(name, 16, "%s", id ? "Escena" : "Preset");
    else
        snprintf(name, 16, "NAM %u", (unsigned)id - 1);
}
static inline void param_text(uint32_t id, int value, char text[16])
{
    if (id > 1)
        snprintf(text, 16, "%s", value ? "Activa" : "Apagada");
    else if (!value)
        snprintf(text, 16, "Sin cambio");
    else if (id == 1)
        snprintf(text, 16, "%d", value);
    else
        snprintf(text, 16, "%d%c", (value + 3) / 4, "ABCD"[(value + 3) % 4]);
}
// 1: the address of its page. 0: what there is to say meanwhile. UTF-8, with its end.
int engine_page(Engine *, char *out, size_t cap);

// What is seen. One for each instance, for as long as it lasts: a project's window comes and goes, and the
// page stays as it was. From the main thread. In points on a Mac, in pixels on Windows.
typedef struct Sight Sight;
enum { WIDE = 1100, HIGH = 700, LEAST_WIDE = 800, LEAST_HIGH = 500 };

// `tick` is called on the main thread a few times a second, until `sight_free`.
Sight *sight_new(Engine *, void (*tick)(void *with), void *with);
void sight_free(Sight *);
// Into a window of the project's (an NSView or an HWND), or out of it: NULL.
void sight_put(Sight *, void *parent, int w, int h);
void sight_size(Sight *, int w, int h);
#ifdef __APPLE__
// Itself, for who puts it in its place: an NSView.
void *sight_view(Sight *);
#endif

#ifdef __cplusplus
}
#endif
