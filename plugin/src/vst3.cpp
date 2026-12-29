// The plugin as VST 3's hosts see it: one class that does it all, its window, and what makes them.
#include "engine.h"
#include "vst3.h"
#include <stdlib.h>
#include <string.h>

#define NAME "JS UltraRig"

static bool is(const char *id, const char *other) { return !memcmp(id, other, 16); }

/// A parameter's value of the `param_most` that it takes, from 0 to 1 as VST 3 has it, and back.
static int value_of(uint32_t id, double v)
{
    int most = param_most(id), value = v > 0 ? (int)(v * (most + 1)) : 0;
    return v >= 1 || value > most ? most : value;
}
static double part_of(uint32_t id, int value) { return (double)value / param_most(id); }
/// What is ASCII, in VST 3's letters.
static void wide(const char *text, Name to)
{
    int i = 0;
    for (; i < 127 && text[i]; i++)
        to[i] = (unsigned char)text[i];
    to[i] = 0;
}

/// In what they are made (by `calloc`: the project's memory, and all zero).
struct Made {
    void *operator new(size_t n) noexcept { return calloc(1, n); }
    void operator delete(void *what) { free(what); }
    uint32_t many;
    Made() : many(1) {}
    uint32_t one() { return __atomic_add_fetch(&many, 1, __ATOMIC_RELAXED); }
    uint32_t less() { return __atomic_sub_fetch(&many, 1, __ATOMIC_ACQ_REL); }
};

template <class T> static void swap(T *&was, T *now)
{
    if (now)
        now->retain();
    if (was)
        was->release();
    was = now;
}

// ---- The effect

struct Effect final : Made, Component, Processor, Controller {
    Engine *engine = engine_new();
    Sight *sight = nullptr;
    Handler *handler = nullptr;
    struct Window *shown = nullptr; // the one in which it is seen
    Setup how = {REALTIME, FLOATS, 1024, 48000};
    uint64_t speakers[2] = {STEREO, STEREO};

    ~Effect()
    {
        terminate();
        engine_free(engine);
    }

    Result query(const char *id, void **out) override
    {
        if (is(id, Unknown::id) || is(id, Base::id) || is(id, Component::id))
            *out = static_cast<Component *>(this);
        else if (is(id, Processor::id))
            *out = static_cast<Processor *>(this);
        else if (is(id, Controller::id))
            *out = static_cast<Controller *>(this);
        else
            return *out = nullptr, NO_INTERFACE;
        one();
        return OK;
    }
    uint32_t retain() override { return one(); }
    uint32_t release() override
    {
        uint32_t left = less();
        if (!left)
            delete this;
        return left;
    }

    /// (twice, by those who take it for two)
    Result initialize(Unknown *) override
    {
        if (!sight)
            sight = sight_new(engine, tick, this);
        return OK;
    }
    Result terminate() override
    {
        if (sight)
            sight_free(sight);
        sight = nullptr;
        swap<Handler>(handler, nullptr);
        return OK;
    }

    /// What the program has said since the last time, a few times a second.
    static void tick(void *with)
    {
        auto *e = (Effect *)with;
        int news = engine_news(e->engine);
        if (!e->handler)
            return;
        if (news & LATENCY)
            e->handler->restart(LATENCY_CHANGED);
        // (without `performEdit`: what is moved in the window isn't recorded)
        if (news & PARAMS)
            e->handler->restart(VALUES_CHANGED);
        Handler2 *more;
        if (news & STATE && e->handler->query(Handler2::id, (void **)&more) == OK) {
            more->setDirty(1);
            more->release();
        }
    }

    // As a component

    Result controllerId(char *) override { return NOT_IMPLEMENTED; } // (it is this one)
    Result setIoMode(int32_t) override { return NOT_IMPLEMENTED; }
    int32_t busCount(int32_t media, int32_t) override { return media == AUDIO; }
    Result busInfo(int32_t media, int32_t direction, int32_t which, BusInfo &bus) override
    {
        if (media != AUDIO || which || direction < INPUT || direction > OUTPUT)
            return INVALID;
        bus = {AUDIO, direction, speakers[direction] == MONO ? 1 : 2, {}, 0, 1};
        memcpy(bus.name, direction == INPUT ? u"Entrada" : u"Salida", direction == INPUT ? 16 : 14);
        return OK;
    }
    Result routing(Route &, Route &) override { return NOT_IMPLEMENTED; }
    Result activateBus(int32_t media, int32_t, int32_t which, Bool) override
    {
        return media == AUDIO && !which ? OK : INVALID;
    }
    Result setActive(Bool on) override
    {
        if (on)
            engine_start(engine);
        return OK;
    }
    Result setState(Stream *from) override
    {
        uint8_t *all = nullptr;
        size_t n = 0, room = 0;
        for (int32_t came = 1; from && came > 0; n += came) {
            if (n + 65536 > room) {
                void *more = realloc(all, room = 2 * room + 65536);
                if (!more)
                    break;
                all = (uint8_t *)more;
            }
            came = 0;
            from->read(all + n, 65536, &came); // (some say that it went wrong when it was the last of it)
        }
        int well = engine_set_state(engine, all, n);
        free(all);
        return well ? OK : NO;
    }
    Result getState(Stream *to) override
    {
        struct Out {
            Stream *to;
            Result well;
        } out = {to, INVALID};
        if (to)
            engine_state(
                engine,
                [](void *with, const uint8_t *bytes, size_t n) {
                    auto *out = (Out *)with;
                    int32_t gone = 1;
                    for (out->well = OK; n && gone > 0; bytes += gone, n -= gone) {
                        gone = 0;
                        out->well = out->to->write((void *)bytes, n < 1 << 20 ? (int32_t)n : 1 << 20, &gone);
                    }
                    if (n)
                        out->well = NO;
                },
                &out);
        return out.well;
    }

    // As what processes

    Result setArrangements(uint64_t *in, int32_t inputs, uint64_t *out, int32_t outputs) override
    {
        auto one = [](uint64_t *all, int32_t n) { return n == 1 && (*all == MONO || *all == STEREO); };
        if (!one(in, inputs) || !one(out, outputs))
            return NO;
        speakers[INPUT] = *in;
        speakers[OUTPUT] = *out;
        return OK;
    }
    Result arrangement(int32_t direction, int32_t which, uint64_t &it) override
    {
        if (which || direction < INPUT || direction > OUTPUT)
            return INVALID;
        it = speakers[direction];
        return OK;
    }
    Result canProcess(int32_t sample) override { return sample == FLOATS ? OK : NO; }
    uint32_t latency() override { return engine_latency(engine, how.rate); }
    Result setup(Setup &now) override
    {
        if (now.sample != FLOATS)
            return NO;
        how = now;
        return OK;
    }
    Result setProcessing(Bool) override { return OK; }
    Result process(Data &d) override
    {
        if (d.sample != FLOATS)
            return NO;
        // (of a block's changes, the last one; also with no frames, as they are flushed)
        for (int32_t i = 0, n = d.parametersIn ? d.parametersIn->count() : 0; i < n; i++) {
            ValueQueue *q = d.parametersIn->queue(i);
            int32_t points = q ? q->count() : 0, offset;
            double v;
            if (points > 0 && q->point(points - 1, offset, v) == OK && q->parameter() < PARAMETERS)
                engine_ask(engine, q->parameter(), value_of(q->parameter(), v));
        }
        // (one that is switched off is there, with nothing in it)
        auto on = [](int32_t n, auto *bus) { return n > 0 && bus && bus->channels > 0 && bus->pages && bus->pages[0]; };
        if (d.frames <= 0 || !on(d.outputCount, d.outputs))
            return OK;
        bool plays = on(d.inputCount, d.inputs);
        engine_process(engine, how.rate, how.most, d.mode == OFFLINE, plays ? d.inputs->pages : nullptr,
                       plays ? d.inputs->channels : 0, d.outputs->pages, d.outputs->channels, d.frames);
        d.outputs->silent = 0;
        return OK;
    }
    /// It goes on for as long as its echoes and its loops want.
    uint32_t tail() override { return UINT32_MAX; }

    // As what is seen: what the project automates

    Result setComponentState(Stream *) override { return OK; }
    Result setSeen(Stream *) override { return NOT_IMPLEMENTED; }
    Result getSeen(Stream *) override { return NOT_IMPLEMENTED; }
    int32_t parameterCount() override { return PARAMETERS; }
    Result parameterInfo(int32_t which, Parameter &to) override
    {
        if (which < 0 || which >= PARAMETERS)
            return INVALID;
        to = {(uint32_t)which, {}, {}, {}, param_most(which), 0, 0, CAN_AUTOMATE | (which < 2 ? IS_LIST : 0)};
        char name[16];
        param_name(which, name);
        wide(name, to.title);
        wide(name, to.shortTitle);
        return OK;
    }
    Result parameterText(uint32_t id, double v, char16_t *to) override
    {
        if (id >= PARAMETERS || !to)
            return INVALID;
        char text[16];
        param_text(id, value_of(id, v), text);
        wide(text, to);
        return OK;
    }
    Result parameterValue(uint32_t id, char16_t *text, double &v) override
    {
        if (id >= PARAMETERS || !text)
            return INVALID;
        for (int value = 0; value <= param_most(id); value++) {
            char its[16];
            param_text(id, value, its);
            int i = 0;
            while (its[i] && text[i] == (unsigned char)its[i])
                i++;
            if (!its[i] && !text[i])
                return v = part_of(id, value), OK;
        }
        return NO;
    }
    double toPlain(uint32_t id, double v) override { return id < PARAMETERS ? value_of(id, v) : v; }
    double toNormalized(uint32_t id, double v) override
    {
        return id < PARAMETERS ? v > 0 ? v < param_most(id) ? v / param_most(id) : 1 : 0 : v;
    }
    double parameter(uint32_t id) override { return id < PARAMETERS ? part_of(id, engine_param(engine, id)) : 0; }
    Result setParameter(uint32_t id, double v) override
    {
        if (id >= PARAMETERS)
            return INVALID;
        engine_show(engine, id, value_of(id, v));
        return OK;
    }
    Result setHandler(Handler *now) override
    {
        swap(handler, now);
        return OK;
    }
    View *createView(Text what) override;
};

// ---- Its window: a place in one of the project's

struct Window final : Made, View, Scale {
    Effect *effect;
    Frame *frame = nullptr;
    float scale = 1;
    Rect at = {0, 0, WIDE, HIGH};

    Window(Effect *of) : effect(of) { effect->retain(); }
    ~Window()
    {
        removed();
        swap<Frame>(frame, nullptr);
        effect->release();
    }

    Result query(const char *id, void **out) override
    {
        if (is(id, Unknown::id) || is(id, View::id))
            *out = static_cast<View *>(this);
#ifdef _WIN32
        else if (is(id, Scale::id))
            *out = static_cast<Scale *>(this);
#endif
        else
            return *out = nullptr, NO_INTERFACE;
        one();
        return OK;
    }
    uint32_t retain() override { return one(); }
    uint32_t release() override
    {
        uint32_t left = less();
        if (!left)
            delete this;
        return left;
    }

    Result supports(Text kind) override
    {
#ifdef _WIN32
        return !strcmp(kind, "HWND") ? OK : NO;
#else
        return !strcmp(kind, "NSView") ? OK : NO;
#endif
    }
    Result attached(void *parent, Text kind) override
    {
        if (!effect->sight || !parent || supports(kind) != OK)
            return NO;
        effect->shown = this;
        sight_put(effect->sight, parent, at.right - at.left, at.bottom - at.top);
        return OK;
    }
    Result removed() override
    {
        // (some make one only to ask its size, or the next one before this one goes)
        if (effect->shown == this && effect->sight)
            sight_put(effect->sight, nullptr, 0, 0);
        if (effect->shown == this)
            effect->shown = nullptr;
        return OK;
    }
    Result onWheel(float) override { return NO; }
    Result onKeyDown(char16_t, int16_t, int16_t) override { return NO; }
    Result onKeyUp(char16_t, int16_t, int16_t) override { return NO; }
    Result getSize(Rect *to) override
    {
        *to = at;
        return OK;
    }
    Result onSize(Rect *now) override
    {
        at = *now;
        if (effect->shown == this && effect->sight)
            sight_size(effect->sight, at.right - at.left, at.bottom - at.top);
        return OK;
    }
    Result onFocus(Bool) override { return OK; }
    Result setFrame(Frame *now) override
    {
        swap(frame, now);
        return OK;
    }
    Result canResize() override { return OK; }
    Result constrain(Rect *it) override
    {
        int32_t wide = (int32_t)(LEAST_WIDE * scale), high = (int32_t)(LEAST_HIGH * scale);
        if (it->right - it->left < wide)
            it->right = it->left + wide;
        if (it->bottom - it->top < high)
            it->bottom = it->top + high;
        return OK;
    }
    /// (Windows' screens: in its pixels it is bigger)
    Result setScale(float now) override
    {
        if (!(now >= 0.5f && now <= 8) || now == scale)
            return OK;
        Rect to = {0, 0, (int32_t)((at.right - at.left) * now / scale), (int32_t)((at.bottom - at.top) * now / scale)};
        scale = now;
        if (!frame || frame->resize(this, &to) != OK)
            onSize(&to);
        return OK;
    }
};

View *Effect::createView(Text what) { return strcmp(what, "editor") ? nullptr : new Window(this); }

// ---- What makes them

struct Maker final : Factory2 {
    INTERFACE(0x5EB1A7C4u, 0x91D34E0Bu, 0xA6F25D38u, 0x7C40E1B9u); // the plugin's own: a project knows it by this

    Result query(const char *id, void **out) override
    {
        bool well = is(id, Unknown::id) || is(id, Factory::id) || is(id, Factory2::id);
        *out = well ? this : nullptr;
        return well ? OK : NO_INTERFACE;
    }
    uint32_t retain() override { return 1; } // (there is only one, for as long as this file is open)
    uint32_t release() override { return 1; }
    Result info(FactoryInfo *to) override
    {
        *to = {NAME, "", "", 16};
        return OK;
    }
    int32_t count() override { return 1; }
    Result classInfo(int32_t which, ClassInfo *to) override
    {
        if (which)
            return INVALID;
        *to = {{}, INT32_MAX, "Audio Module Class", NAME};
        memcpy(to->id, id, 16);
        return OK;
    }
    Result classInfo2(int32_t which, ClassInfo2 *to) override
    {
        if (which)
            return INVALID;
        *to = {{}, INT32_MAX, "Audio Module Class", NAME, 0, "Fx|Distortion", NAME, VERSION, "VST 3.7"};
        memcpy(to->id, id, 16);
        return OK;
    }
    Result create(const char *what, const char *as, void **out) override
    {
        *out = nullptr;
        Effect *made = is(what, id) ? new Effect : nullptr;
        if (!made)
            return NO;
        Result well = made->query(as, out);
        made->release();
        return well;
    }
};
static Maker maker;

#ifdef _WIN32
#define OUT extern "C" __declspec(dllexport)
OUT bool InitDll() { return true; }
OUT bool ExitDll() { return true; }
#else
#define OUT extern "C" __attribute__((visibility("default")))
OUT bool bundleEntry(void *) { return true; }
OUT bool bundleExit() { return true; }
#endif
OUT Factory *GetPluginFactory() { return &maker; }
