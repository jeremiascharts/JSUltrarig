// The plugin as an Audio Unit (version 2), straight on the system's C interface. It is only the talk with
// the host: what sounds and what is seen are in `engine.h`.
#import <AppKit/AppKit.h>
#import <AudioToolbox/AUCocoaUIView.h>
#import <AudioToolbox/AudioToolbox.h>
#import <stdatomic.h>
#import "engine.h"

// Objective-C has one namespace for the whole host, so the build gives each plugin its own names.
#ifndef NAMED
#define NAMED(x) JSUltraRig_##x
#endif

enum { MANY = 32 };         // property listeners at most, and render notifications
enum { SIGHT = 64000 };     // a property of our own, a `Sight *`: from here on they are free to use
enum { FLOATS = kAudioFormatFlagsNativeFloatPacked | kAudioFormatFlagIsNonInterleaved };
static const AUChannelInfo CHANNELS[] = {{1, 1}, {1, 2}, {2, 2}};
// Seconds. The longest echo fits; and a host may add it to the end of what it exports.
static const Float64 TAIL = 60;

struct unit {
    AudioComponentPlugInInterface face;     // the first: it is all that the host knows of this
    AudioComponentDescription is;
    AudioComponentInstance it;
    Engine *engine;
    Sight *sight;
    CFStringRef name;                       // the preset's
    AudioStreamBasicDescription format[2];  // in, out
    UInt32 most;                            // frames in a render
    float *page[2];                         // for what comes in; there only while it is initialized
    AudioUnitConnection from;
    struct listener {
        AudioUnitPropertyID what;
        AudioUnitPropertyListenerProc proc;
        void *with;
    } listeners[MANY];
    // These may change while the audio's thread is at it.
    _Atomic UInt32 bypass, offline;
    _Atomic OSStatus wrong;
    _Atomic(AURenderCallbackStruct) input, notified[MANY];
};

static void tell(struct unit *u, AudioUnitPropertyID what, AudioUnitScope scope)
{
    for (int i = 0; i < MANY; i++) {
        struct listener l = u->listeners[i];
        if (l.proc && l.what == what)
            l.proc(l.with, u->it, what, scope, 0);
    }
}

static void tick(void *with)
{
    struct unit *u = with;
    int news = engine_news(u->engine);
    if (news & LATENCY)
        tell(u, kAudioUnitProperty_Latency, kAudioUnitScope_Global);
    if (news & STATE)
        tell(u, kAudioUnitProperty_ClassInfo, kAudioUnitScope_Global);
    // (without gestures: what is moved in the window isn't recorded)
    for (UInt32 id = 0; news & PARAMS && id < PARAMETERS; id++) {
        AudioUnitEvent moved = {kAudioUnitEvent_ParameterValueChange,
                                {.mParameter = {u->it, id, kAudioUnitScope_Global, 0}}};
        AUEventListenerNotify(NULL, NULL, &moved);
    }
}

static OSStatus uninitialize(struct unit *u)
{
    free(u->page[0]);
    free(u->page[1]);
    u->page[0] = u->page[1] = NULL;
    return noErr;
}

static OSStatus initialize(struct unit *u)
{
    if (u->page[0])
        return noErr;
    if (u->format[0].mChannelsPerFrame > u->format[1].mChannelsPerFrame)    // the only pair not in `CHANNELS`
        return kAudioUnitErr_FormatNotSupported;
    for (int i = 0; i < 2; i++)
        if (!(u->page[i] = calloc(u->most, sizeof(float)))) {
            uninitialize(u);
            return kAudio_MemFullError;
        }
    engine_start(u->engine);
    return noErr;
}

/// Where what is seen lives. The host may open and close this on another thread, and then it is left for
/// later and not waited for: the main thread may be waiting for that one.
static void on_main(BOOL now, dispatch_block_t what)
{
    if (now)
        what();
    else
        dispatch_async(dispatch_get_main_queue(), what);
}

static OSStatus open_unit(void *self, AudioComponentInstance it)
{
    struct unit *u = self;
    u->it = it;
    u->engine = engine_new();
    u->name = CFSTR("Untitled");
    u->format[0] = (AudioStreamBasicDescription){44100, kAudioFormatLinearPCM, FLOATS, 4, 1, 4, 2, 32, 0};
    u->format[1] = u->format[0];
    u->most = 1156;
    on_main(NSThread.isMainThread, ^{
        u->sight = sight_new(u->engine, tick, u);
    });
    return noErr;
}

static OSStatus close_unit(void *self)
{
    struct unit *u = self;
    uninitialize(u);
    memset(u->listeners, 0, sizeof u->listeners);
    on_main(NSThread.isMainThread && u->sight, ^{   // (if it is still to come, behind it)
        sight_free(u->sight);
        engine_free(u->engine);
        CFRelease(u->name);
        free(u);
    });
    return noErr;
}

// ---- The properties

// The scopes, as bits. They are those of the system's own effects, which take some more than the header says:
// the format of the whole is that of the output, and what comes in may be given to the whole.
enum { GLOBAL = 1, INPUT = 1 << kAudioUnitScope_Input, OUTPUT = 1 << kAudioUnitScope_Output, ANY = 0xFF };
static const struct property {
    AudioUnitPropertyID what;
    UInt32 size;
    UInt8 scopes;
    Boolean writable;
} PROPERTIES[] = {
    {kAudioUnitProperty_ClassInfo, sizeof(CFPropertyListRef), GLOBAL, true},
    {kAudioUnitProperty_MakeConnection, sizeof(AudioUnitConnection), GLOBAL | INPUT, true},
    {kAudioUnitProperty_SampleRate, sizeof(Float64), GLOBAL | INPUT | OUTPUT, true},
    {kAudioUnitProperty_ParameterList, 0, ANY, false},     // (its size: that of the scope)
    {kAudioUnitProperty_ParameterInfo, sizeof(AudioUnitParameterInfo), GLOBAL, false},
    {kAudioUnitProperty_ParameterValueStrings, sizeof(CFArrayRef), GLOBAL, false},
    {kAudioUnitProperty_StreamFormat, sizeof(AudioStreamBasicDescription), GLOBAL | INPUT | OUTPUT, true},
    {kAudioUnitProperty_ElementCount, sizeof(UInt32), GLOBAL | INPUT | OUTPUT, false},
    {kAudioUnitProperty_Latency, sizeof(Float64), GLOBAL, false},
    {kAudioUnitProperty_SupportedNumChannels, sizeof CHANNELS, GLOBAL, false},
    {kAudioUnitProperty_MaximumFramesPerSlice, sizeof(UInt32), GLOBAL, true},
    {kAudioUnitProperty_TailTime, sizeof(Float64), GLOBAL, false},
    {kAudioUnitProperty_BypassEffect, sizeof(UInt32), GLOBAL, true},
    {kAudioUnitProperty_LastRenderError, sizeof(OSStatus), GLOBAL, false},
    {kAudioUnitProperty_SetRenderCallback, sizeof(AURenderCallbackStruct), GLOBAL | INPUT, true},
    {kAudioUnitProperty_HostCallbacks, sizeof(HostCallbackInfo), GLOBAL, true},
    {kAudioUnitProperty_CocoaUI, sizeof(AudioUnitCocoaViewInfo), GLOBAL, false},
    {kAudioUnitProperty_PresentPreset, sizeof(AUPreset), GLOBAL, true},
    {kAudioUnitProperty_OfflineRender, sizeof(UInt32), GLOBAL, true},
    {SIGHT, sizeof(Sight *), GLOBAL, false},
};

static OSStatus info(struct unit *u, AudioUnitPropertyID what, AudioUnitScope scope, AudioUnitElement element,
                     UInt32 *size, Boolean *writable)
{
    const struct property *p = PROPERTIES, *end = p + sizeof PROPERTIES / sizeof *p;
    while (p < end && p->what != what)
        p++;
    if (p == end)
        return kAudioUnitErr_InvalidProperty;
    if (scope > 7 || !(p->scopes >> scope & 1))
        return kAudioUnitErr_InvalidScope;
    // (of a parameter, the element is which one)
    if (what == kAudioUnitProperty_ParameterInfo || what == kAudioUnitProperty_ParameterValueStrings) {
        if (element >= PARAMETERS)
            return kAudioUnitErr_InvalidParameter;
    } else if (element)
        return kAudioUnitErr_InvalidElement;
    if (size)
        *size = what == kAudioUnitProperty_ParameterList && scope == kAudioUnitScope_Global
                    ? PARAMETERS * sizeof(AudioUnitParameterID)
                    : p->size;
    if (writable)
        *writable = p->writable;
    return noErr;
}

static AudioStreamBasicDescription *format(struct unit *u, AudioUnitScope scope)
{
    return &u->format[scope == kAudioUnitScope_Input ? 0 : 1];
}

/// In seconds.
static Float64 latency(struct unit *u)
{
    Float64 rate = u->format[1].mSampleRate;
    return engine_latency(u->engine, rate) / rate;
}

static OSStatus set_format(struct unit *u, AudioUnitScope scope, AudioStreamBasicDescription to)
{
    AudioStreamBasicDescription *is = format(u, scope);
    UInt32 n = to.mChannelsPerFrame, flags = to.mFormatFlags | kAudioFormatFlagIsPacked;    // (said or not)
    if (n == 1)
        flags |= kAudioFormatFlagIsNonInterleaved;      // (one alone is, said or not)
    if (!(to.mSampleRate > 0) || n < 1 || n > 2 || to.mFormatID != kAudioFormatLinearPCM || flags != FLOATS ||
        to.mBitsPerChannel != 32 || to.mBytesPerFrame != 4 || to.mBytesPerPacket != 4 ||
        to.mFramesPerPacket != 1)
        return kAudioUnitErr_FormatNotSupported;
    if (to.mSampleRate == is->mSampleRate && n == is->mChannelsPerFrame)
        return noErr;       // also while it is initialized, when hosts say it again
    if (u->page[0])
        return kAudioUnitErr_Initialized;
    Float64 was = latency(u);
    *is = to;
    tell(u, kAudioUnitProperty_StreamFormat, scope);
    if (latency(u) != was)
        tell(u, kAudioUnitProperty_Latency, kAudioUnitScope_Global);
    return noErr;
}

static OSStatus connected(void *with, AudioUnitRenderActionFlags *flags, const AudioTimeStamp *when,
                          UInt32 bus, UInt32 n, AudioBufferList *out)
{
    const AudioUnitConnection *from = with;
    return AudioUnitRender(from->sourceAudioUnit, flags, when, from->sourceOutputNumber, n, out);
}

/// To another unit, whose format is then the one that comes in. Or to none.
static OSStatus connect_to(struct unit *u, AudioUnitConnection from)
{
    if (from.destInputNumber)
        return kAudioUnitErr_InvalidElement;
    if (from.sourceAudioUnit) {
        AudioStreamBasicDescription f;
        UInt32 size = sizeof f;
        OSStatus wrong = AudioUnitGetProperty(from.sourceAudioUnit, kAudioUnitProperty_StreamFormat,
                                              kAudioUnitScope_Output, from.sourceOutputNumber, &f, &size);
        if (wrong || (wrong = set_format(u, kAudioUnitScope_Input, f)))
            return wrong;
        u->from = from;     // (and else as it was: it may be being played)
    }
    u->input = (AURenderCallbackStruct){from.sourceAudioUnit ? connected : NULL, &u->from};
    return noErr;
}

static void set_name(struct unit *u, CFStringRef name)
{
    CFStringRef was = u->name;
    u->name = CFStringCreateCopy(NULL, name);
    CFRelease(was);
    tell(u, kAudioUnitProperty_PresentPreset, kAudioUnitScope_Global);
}

/// Whose a state is.
static NSDictionary *whose(struct unit *u)
{
    return @{
        @kAUPresetTypeKey : @(u->is.componentType),
        @kAUPresetSubtypeKey : @(u->is.componentSubType),
        @kAUPresetManufacturerKey : @(u->is.componentManufacturer),
    };
}

static void append(void *with, const uint8_t *bytes, size_t n)
{
    [(__bridge NSMutableData *)with appendBytes:bytes length:n];
}

static NSDictionary *state(struct unit *u)
{
    NSMutableDictionary *all = [whose(u) mutableCopy];
    NSMutableData *data = [NSMutableData new];
    engine_state(u->engine, append, (__bridge void *)data);
    all[@kAUPresetVersionKey] = @0;
    all[@kAUPresetNameKey] = (__bridge NSString *)u->name;
    all[@kAUPresetDataKey] = data;
    return all;
}

static OSStatus set_state(struct unit *u, NSDictionary *all)
{
    NSDictionary *own = whose(u);
    if (![all isKindOfClass:NSDictionary.class] ||
        ![[all dictionaryWithValuesForKeys:own.allKeys] isEqualToDictionary:own])
        return kAudioUnitErr_InvalidPropertyValue;
    NSData *data = all[@kAUPresetDataKey];
    if (!data)
        return noErr;
    if (![data isKindOfClass:NSData.class] || !engine_set_state(u->engine, data.bytes, data.length))
        return kAudioUnitErr_InvalidPropertyValue;
    NSString *name = all[@kAUPresetNameKey];
    if ([name isKindOfClass:NSString.class])
        set_name(u, (__bridge CFStringRef)name);
    return noErr;
}

@interface NAMED(Factory) : NSObject <AUCocoaUIBase>
@end

/// The objects that it gives are the host's to release.
static OSStatus get(struct unit *u, AudioUnitPropertyID what, AudioUnitScope scope, AudioUnitElement element,
                    void *out, UInt32 *size)
{
    if (!size)
        return kAudio_ParamError;
    UInt32 room = *size;
    OSStatus wrong = info(u, what, scope, element, size, NULL);
    if (wrong || !out)      // (without `out`, it was only asking the size)
        return wrong;
    if (room < *size)
        return kAudioUnitErr_InvalidPropertyValue;
    switch (what) {
    case kAudioUnitProperty_ClassInfo: *(CFTypeRef *)out = CFBridgingRetain(state(u)); break;
    case kAudioUnitProperty_SampleRate: *(Float64 *)out = format(u, scope)->mSampleRate; break;
    case kAudioUnitProperty_ParameterList:
        for (UInt32 id = 0; scope == kAudioUnitScope_Global && id < PARAMETERS; id++)
            ((AudioUnitParameterID *)out)[id] = id;
        break;
    case kAudioUnitProperty_ParameterInfo: {
        AudioUnitParameterInfo *its = out;
        memset(its, 0, sizeof *its);
        param_name(element, its->name);
        its->cfNameString = CFStringCreateWithCString(NULL, its->name, kCFStringEncodingUTF8);
        its->unit = kAudioUnitParameterUnit_Indexed;
        its->maxValue = param_most(element);
        its->flags = kAudioUnitParameterFlag_IsReadable | kAudioUnitParameterFlag_IsWritable |
                     kAudioUnitParameterFlag_HasCFNameString | kAudioUnitParameterFlag_CFNameRelease;
        break;
    }
    case kAudioUnitProperty_ParameterValueStrings: {
        NSMutableArray *all = [NSMutableArray new];
        for (int value = 0; value <= param_most(element); value++) {
            char text[16];
            param_text(element, value, text);
            [all addObject:@(text)];
        }
        *(CFTypeRef *)out = CFBridgingRetain(all);
        break;
    }
    case kAudioUnitProperty_StreamFormat: *(AudioStreamBasicDescription *)out = *format(u, scope); break;
    case kAudioUnitProperty_ElementCount: *(UInt32 *)out = 1; break;
    case kAudioUnitProperty_Latency: *(Float64 *)out = latency(u); break;
    case kAudioUnitProperty_SupportedNumChannels: memcpy(out, CHANNELS, sizeof CHANNELS); break;
    case kAudioUnitProperty_MaximumFramesPerSlice: *(UInt32 *)out = u->most; break;
    case kAudioUnitProperty_TailTime: *(Float64 *)out = TAIL; break;
    case kAudioUnitProperty_BypassEffect: *(UInt32 *)out = u->bypass; break;
    case kAudioUnitProperty_LastRenderError: *(OSStatus *)out = atomic_exchange(&u->wrong, noErr); break;
    case kAudioUnitProperty_PresentPreset: *(AUPreset *)out = (AUPreset){-1, CFRetain(u->name)}; break;
    case kAudioUnitProperty_OfflineRender: *(UInt32 *)out = u->offline; break;
    case SIGHT: *(Sight **)out = u->sight; break;
    case kAudioUnitProperty_CocoaUI: {
        AudioUnitCocoaViewInfo *view = out;
        Class factory = NAMED(Factory).class;
        view->mCocoaAUViewBundleLocation = CFBridgingRetain([NSBundle bundleForClass:factory].bundleURL);
        view->mCocoaAUViewClass[0] = CFBridgingRetain(NSStringFromClass(factory));
        break;
    }
    default: return kAudioUnitErr_InvalidProperty;      // those that are only written
    }
    return noErr;
}

static OSStatus set(struct unit *u, AudioUnitPropertyID what, AudioUnitScope scope, AudioUnitElement element,
                    const void *in, UInt32 size)
{
    UInt32 needs;
    Boolean writable;
    OSStatus wrong = info(u, what, scope, element, &needs, &writable);
    if (wrong)
        return wrong;
    if (!writable)
        return kAudioUnitErr_PropertyNotWritable;
    if (what == kAudioUnitProperty_HostCallbacks)
        return noErr;       // of no use here, and they may be fewer or none
    if (!in || size < needs)
        return kAudioUnitErr_InvalidPropertyValue;
    switch (what) {
    case kAudioUnitProperty_ClassInfo: return set_state(u, (__bridge NSDictionary *)*(const CFTypeRef *)in);
    case kAudioUnitProperty_StreamFormat:
        return set_format(u, scope, *(const AudioStreamBasicDescription *)in);
    case kAudioUnitProperty_SampleRate: {
        AudioStreamBasicDescription f = *format(u, scope);
        f.mSampleRate = *(const Float64 *)in;
        return set_format(u, scope, f);
    }
    case kAudioUnitProperty_PresentPreset: {
        const AUPreset *preset = in;
        if (preset->presetNumber >= 0 || !preset->presetName)   // (those with a number would be ours: none)
            return kAudioUnitErr_InvalidPropertyValue;
        set_name(u, preset->presetName);
        return noErr;
    }
    case kAudioUnitProperty_MakeConnection:
        if ((wrong = connect_to(u, *(const AudioUnitConnection *)in)))
            return wrong;
        break;
    case kAudioUnitProperty_MaximumFramesPerSlice: {
        if (u->page[0])
            return kAudioUnitErr_Initialized;
        u->most = *(const UInt32 *)in;
        break;
    }
    case kAudioUnitProperty_SetRenderCallback: u->input = *(const AURenderCallbackStruct *)in; break;
    case kAudioUnitProperty_BypassEffect: u->bypass = *(const UInt32 *)in; break;
    case kAudioUnitProperty_OfflineRender: u->offline = *(const UInt32 *)in; break;
    }
    tell(u, what, scope);
    return noErr;
}

static OSStatus listen_to(struct unit *u, AudioUnitPropertyID what, AudioUnitPropertyListenerProc proc,
                          void *with)
{
    for (int i = 0; i < MANY; i++)
        if (!u->listeners[i].proc) {
            u->listeners[i] = (struct listener){what, proc, with};
            return noErr;
        }
    return kAudio_MemFullError;
}

static OSStatus unlisten_with(struct unit *u, AudioUnitPropertyID what, AudioUnitPropertyListenerProc proc,
                              void *with)
{
    for (int i = 0; i < MANY; i++) {
        struct listener *l = &u->listeners[i];
        if (l->what == what && l->proc == proc && l->with == with)
            l->proc = NULL;
    }
    return noErr;
}

/// The old way: whatever it was given with.
static OSStatus unlisten(struct unit *u, AudioUnitPropertyID what, AudioUnitPropertyListenerProc proc)
{
    for (int i = 0; i < MANY; i++)
        unlisten_with(u, what, proc, u->listeners[i].with);
    return noErr;
}

/// Whether there is such a one.
static OSStatus one_parameter(AudioUnitParameterID id, AudioUnitScope scope, AudioUnitElement element)
{
    if (scope != kAudioUnitScope_Global)
        return kAudioUnitErr_InvalidScope;
    if (element)
        return kAudioUnitErr_InvalidElement;
    return id < PARAMETERS ? noErr : kAudioUnitErr_InvalidParameter;
}

static OSStatus get_parameter(struct unit *u, AudioUnitParameterID id, AudioUnitScope scope,
                              AudioUnitElement element, AudioUnitParameterValue *out)
{
    OSStatus wrong = one_parameter(id, scope, element);
    if (wrong)
        return wrong;
    if (!out)
        return kAudio_ParamError;
    *out = engine_param(u->engine, id);
    return noErr;
}

/// (from any thread, the audio's too)
static OSStatus set_parameter(struct unit *u, AudioUnitParameterID id, AudioUnitScope scope,
                              AudioUnitElement element, AudioUnitParameterValue value, UInt32 offset)
{
    OSStatus wrong = one_parameter(id, scope, element);
    if (!wrong)     // (the nearest one that it has; what isn't a number, the first)
        engine_ask(u->engine, id, value > 0 ? (int)(MIN(value, param_most(id)) + 0.5f) : 0);
    return wrong;
}

static OSStatus schedule_parameters(struct unit *u, const AudioUnitParameterEvent *events, UInt32 n)
{
    OSStatus wrong = noErr;
    for (UInt32 i = 0; events && i < n; i++) {
        const AudioUnitParameterEvent *e = &events[i];
        // (they have no values in between: a ramp is where it ends)
        float value = e->eventType == kParameterEvent_Immediate ? e->eventValues.immediate.value
                                                                : e->eventValues.ramp.endValue;
        OSStatus its = set_parameter(u, e->parameter, e->scope, e->element, value, 0);
        wrong = wrong ? wrong : its;
    }
    return wrong;
}

// ---- The sound. From `refused` to `render` it is the audio's thread: nothing that waits or allocates.

/// Puts one notification where the other was, if it was.
static OSStatus swap(struct unit *u, AURenderCallbackStruct was, AURenderCallbackStruct to)
{
    for (int i = 0; i < MANY; i++) {
        AURenderCallbackStruct here = was;
        if (atomic_compare_exchange_strong(&u->notified[i], &here, to))
            return noErr;
    }
    return kAudio_MemFullError;
}

static OSStatus notify(struct unit *u, AURenderCallback proc, void *with)
{
    return swap(u, (AURenderCallbackStruct){0}, (AURenderCallbackStruct){proc, with});
}

static OSStatus unnotify(struct unit *u, AURenderCallback proc, void *with)
{
    swap(u, (AURenderCallbackStruct){proc, with}, (AURenderCallbackStruct){0});
    return noErr;
}

static OSStatus reset(void *self, ...)
{
    return noErr;       // the engine has no way to silence what still sounds
}

static OSStatus refused(struct unit *u, const AudioTimeStamp *when, UInt32 bus, UInt32 n,
                        const AudioBufferList *out)
{
    if (!when || !out)
        return kAudio_ParamError;
    if (!u->page[0])
        return kAudioUnitErr_Uninitialized;
    if (bus)
        return kAudioUnitErr_InvalidElement;
    if (n > u->most)
        return kAudioUnitErr_TooManyFramesToProcess;
    if (out->mNumberBuffers != u->format[1].mChannelsPerFrame)
        return kAudio_ParamError;
    for (UInt32 i = 0; i < out->mNumberBuffers; i++)
        if (out->mBuffers[i].mData && out->mBuffers[i].mDataByteSize < n * sizeof(float))
            return kAudio_ParamError;
    return noErr;
}

static OSStatus play(struct unit *u, AudioUnitRenderActionFlags flags, const AudioTimeStamp *when, UInt32 n,
                     AudioBufferList *out)
{
    UInt32 ins = u->format[0].mChannelsPerFrame, outs = u->format[1].mChannelsPerFrame;
    UInt32 size = n * sizeof(float);
    int offline = u->offline || flags & kAudioOfflineUnitRenderAction_Render;
    struct {    // an `AudioBufferList`, with room for two
        UInt32 n;
        AudioBuffer of[2];
    } heard = {ins, {{1, size, u->page[0]}, {1, size, u->page[1]}}};
    AURenderCallbackStruct input = u->input;
    if (!input.inputProc)
        return kAudioUnitErr_NoConnection;
    OSStatus wrong = input.inputProc(input.inputProcRefCon, &flags, when, 0, n, (AudioBufferList *)&heard);
    if (wrong)
        return wrong;
    const float *in[2] = {heard.of[0].mData, heard.of[1].mData};        // its own memory, if it has put it
    float *to[2] = {NULL, NULL};
    for (UInt32 i = 0; i < outs; i++) {
        AudioBuffer *b = &out->mBuffers[i];
        if (!b->mData)
            b->mData = u->page[i];
        b->mDataByteSize = size;
        to[i] = b->mData;
    }
    if (u->bypass)      // shortcut: this doesn't come as late as `latency` says, a ring of that length if a host needs it
        for (UInt32 i = 0; i < outs; i++)
            memmove(to[i], in[MIN(i, ins - 1)], size);
    else
        engine_process(u->engine, u->format[1].mSampleRate, u->most, offline, in, ins, to, outs, n);
    return noErr;
}

static void notify_all(struct unit *u, AudioUnitRenderActionFlags flags, const AudioTimeStamp *when, UInt32 n,
                       AudioBufferList *out)
{
    for (int i = 0; i < MANY; i++) {
        AURenderCallbackStruct to = u->notified[i];
        if (to.inputProc)
            to.inputProc(to.inputProcRefCon, &flags, when, 0, n, out);
    }
}

static OSStatus render(struct unit *u, AudioUnitRenderActionFlags *flags, const AudioTimeStamp *when,
                       UInt32 bus, UInt32 n, AudioBufferList *out)
{
    OSStatus wrong = refused(u, when, bus, n, out);
    if (!wrong) {
        // (never marked as silence: when what comes in is, what came before still sounds)
        AudioUnitRenderActionFlags asked = (flags ? *flags : 0) & ~kAudioUnitRenderAction_OutputIsSilence;
        notify_all(u, asked | kAudioUnitRenderAction_PreRender, when, n, out);
        wrong = play(u, asked, when, n, out);
        AudioUnitRenderActionFlags end = kAudioUnitRenderAction_PostRender;
        if (wrong)
            end |= kAudioUnitRenderAction_PostRenderError;
        notify_all(u, asked | end, when, n, out);
        if (flags)
            *flags = asked;
    }
    if (wrong)
        u->wrong = wrong;
    return wrong;
}

// ---- What the host finds

static AudioComponentMethod lookup(SInt16 which)
{
    switch (which) {
    case kAudioUnitInitializeSelect: return (AudioComponentMethod)initialize;
    case kAudioUnitUninitializeSelect: return (AudioComponentMethod)uninitialize;
    case kAudioUnitGetPropertyInfoSelect: return (AudioComponentMethod)info;
    case kAudioUnitGetPropertySelect: return (AudioComponentMethod)get;
    case kAudioUnitSetPropertySelect: return (AudioComponentMethod)set;
    case kAudioUnitAddPropertyListenerSelect: return (AudioComponentMethod)listen_to;
    case kAudioUnitRemovePropertyListenerSelect: return (AudioComponentMethod)unlisten;
    case kAudioUnitRemovePropertyListenerWithUserDataSelect: return (AudioComponentMethod)unlisten_with;
    case kAudioUnitAddRenderNotifySelect: return (AudioComponentMethod)notify;
    case kAudioUnitRemoveRenderNotifySelect: return (AudioComponentMethod)unnotify;
    case kAudioUnitGetParameterSelect: return (AudioComponentMethod)get_parameter;
    case kAudioUnitSetParameterSelect: return (AudioComponentMethod)set_parameter;
    case kAudioUnitScheduleParametersSelect: return (AudioComponentMethod)schedule_parameters;
    case kAudioUnitRenderSelect: return (AudioComponentMethod)render;
    case kAudioUnitResetSelect: return reset;
    }
    return NULL;
}

/// The one that the bundle's `Info.plist` names.
__attribute__((visibility("default"))) void *JSUltraRigAU(const AudioComponentDescription *is)
{
    struct unit *u = calloc(1, sizeof *u);
    if (u) {
        u->face = (AudioComponentPlugInInterface){open_unit, close_unit, lookup, NULL};
        u->is = *is;
    }
    return u;
}

@implementation NAMED(Factory)

- (unsigned)interfaceVersion
{
    return 0;
}

- (NSString *)description
{
    return @"JS UltraRig";
}

- (NSView *)uiViewForAudioUnit:(AudioUnit)unit withSize:(NSSize)size
{
    Sight *sight = NULL;
    UInt32 n = sizeof sight;
    if (AudioUnitGetProperty(unit, SIGHT, kAudioUnitScope_Global, 0, &sight, &n) != noErr || !sight)
        return nil;
    sight_size(sight, WIDE, HIGH);
    return (__bridge NSView *)sight_view(sight);
}

@end
