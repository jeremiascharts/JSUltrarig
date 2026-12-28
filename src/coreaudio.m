// The Mac's sound cards (Core Audio), for `card.rs`, which has the words and says when. A card is
// a device with inputs and outputs, all in one clock. The Mac's own microphone and speakers are two, and so
// are some USB cards: they are joined here in one, for as long as they play.
#import <AVFoundation/AVFoundation.h>
#import <CoreAudio/CoreAudio.h>

enum { MOST = 2048 };       // frames at a time: `live::MOST`
enum { FINE, GONE, RATE, CHANNELS, REFUSED };       // `card::open`
static const Float64 HZ = 48000;

struct card {
    uint32_t frames, delay, inputs, outputs;
    double was;             // the rate it was at
};

void card_turn(const float *in, float *left, float *right, uint32_t frames);

static struct {
    AudioObjectID it, parts[2];     // (the two that were joined, or none)
    BOOL own;                       // they are the Mac's own two
    AudioDeviceIOProcID proc;
    UInt32 frames, first, input, output;    // (`first`: the inputs before those of the way in)
} card;

static BOOL get(AudioObjectID of, AudioObjectPropertySelector what, AudioObjectPropertyScope scope, void *out,
                UInt32 size)
{
    AudioObjectPropertyAddress at = {what, scope, 0};
    return AudioObjectGetPropertyData(of, &at, 0, NULL, &size, out) == noErr;
}

static UInt32 number(AudioObjectID of, AudioObjectPropertySelector what, AudioObjectPropertyScope scope)
{
    UInt32 n = 0;
    return get(of, what, scope, &n, sizeof n) ? n : 0;
}

static BOOL set(AudioObjectID of, AudioObjectPropertySelector what, const void *value, UInt32 size)
{
    AudioObjectPropertyAddress at = {what, kAudioObjectPropertyScopeGlobal, 0};
    return AudioObjectSetPropertyData(of, &at, 0, NULL, size, value) == noErr;
}

static NSString *name(AudioObjectID of, AudioObjectPropertySelector what, AudioObjectPropertyScope scope, UInt32 n)
{
    AudioObjectPropertyAddress at = {what, scope, n};
    CFStringRef text = NULL;
    UInt32 size = sizeof text;
    if (AudioObjectGetPropertyData(of, &at, 0, NULL, &size, &text) != noErr || !text)
        return @"";
    return [CFBridgingRelease(text) stringByReplacingOccurrencesOfString:@"\n" withString:@" "];
}

/// As many as fit in what there is.
static NSData *list(AudioObjectID of, AudioObjectPropertySelector what, AudioObjectPropertyScope scope)
{
    AudioObjectPropertyAddress at = {what, scope, 0};
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(of, &at, 0, NULL, &size) != noErr)
        return nil;
    NSMutableData *all = [NSMutableData dataWithLength:size];
    if (AudioObjectGetPropertyData(of, &at, 0, NULL, &size, all.mutableBytes) != noErr)
        return nil;
    all.length = size;
    return all;
}

static UInt32 channels(AudioObjectID of, AudioObjectPropertyScope scope)
{
    NSData *all = list(of, kAudioDevicePropertyStreamConfiguration, scope);
    const AudioBufferList *l = all.bytes;
    UInt32 n = 0;
    for (UInt32 i = 0; all.length && i < l->mNumberBuffers; i++)
        n += l->mBuffers[i].mNumberChannels;
    return n;
}

static AudioObjectID usual(AudioObjectPropertySelector which)
{
    return number(kAudioObjectSystemObject, which, kAudioObjectPropertyScopeGlobal);
}

/// Whether the Mac has a way in and a way out that aren't the same card.
static BOOL two(AudioObjectID of[2])
{
    of[0] = usual(kAudioHardwarePropertyDefaultInputDevice);
    of[1] = usual(kAudioHardwarePropertyDefaultOutputDevice);
    return of[0] && of[1] && of[0] != of[1] && channels(of[0], kAudioObjectPropertyScopeInput) &&
           channels(of[1], kAudioObjectPropertyScopeOutput) >= 2;
}

/// Whether the card with that name is two devices: one with its way in, and one with its way out.
static BOOL halves(NSString *which, AudioObjectID of[2])
{
    NSData *all = list(kAudioObjectSystemObject, kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal);
    const AudioObjectID *d = all.bytes;
    of[0] = of[1] = 0;
    for (NSUInteger i = 0; i < all.length / sizeof *d; i++) {
        BOOL in = channels(d[i], kAudioObjectPropertyScopeInput) != 0;
        BOOL out = channels(d[i], kAudioObjectPropertyScopeOutput) >= 2;
        if (in != out && [name(d[i], kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, 0) isEqualToString:which])
            of[out] = d[i];
    }
    return of[0] && of[1];
}

static NSArray<NSNumber *> *cards(void)
{
    NSMutableArray *real = [NSMutableArray new], *others = [NSMutableArray new];
    NSData *all = list(kAudioObjectSystemObject, kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal);
    const AudioObjectID *d = all.bytes;
    for (NSUInteger i = 0; i < all.length / sizeof *d; i++) {
        if (!channels(d[i], kAudioObjectPropertyScopeInput) || channels(d[i], kAudioObjectPropertyScopeOutput) < 2)
            continue;
        UInt32 by = number(d[i], kAudioDevicePropertyTransportType, kAudioObjectPropertyScopeGlobal);
        [by == kAudioDeviceTransportTypeVirtual ? others : real addObject:@(d[i])];
    }
    return [real arrayByAddingObjectsFromArray:others];     // (those of other programs, the last)
}

/// UTF-8, cut if it doesn't fit.
static void give(NSArray<NSString *> *lines, char *out, size_t cap)
{
    NSString *text = [lines componentsJoinedByString:@"\n"];
    NSUInteger used = 0;
    [text getBytes:out maxLength:cap - 1 usedLength:&used encoding:NSUTF8StringEncoding options:0
             range:NSMakeRange(0, text.length) remainingRange:NULL];
    out[used] = 0;
}

/// The names of the cards there are: of all, or of those that are a pedal, which are known by their maker
/// (M-VAVE's Tanks, and the Cube Baby's chip).
static NSMutableArray<NSString *> *named(BOOL pedals)
{
    NSMutableArray *names = [NSMutableArray new];
    AudioObjectID both[2];
    NSData *all = list(kAudioObjectSystemObject, kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal);
    NSMutableArray<NSNumber *> *some = [cards() mutableCopy];
    const AudioObjectID *d = all.bytes;
    for (NSUInteger i = 0; i < all.length / sizeof *d; i++)
        if (halves(name(d[i], kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, 0), both) && both[1] == d[i])
            [some addObject:@(d[i])];
    for (NSNumber *one in some) {
        AudioObjectID it = one.unsignedIntValue;
        NSString *model = name(it, kAudioDevicePropertyModelUID, kAudioObjectPropertyScopeGlobal, 0).uppercaseString;
        if (!pedals || [model containsString:@":3654:"] || [model containsString:@":301A:"])
            [names addObject:name(it, kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, 0)];
    }
    return names;
}

/// The first of them, or nothing.
void card_pedal(char *out, size_t cap)
{
    @autoreleasepool {
        NSArray *all = named(YES);
        give(all.count ? @[ all[0] ] : @[], out, cap);
    }
}

/// The cards there are, one a line. `own`: the Mac's own two, if they are two.
void card_list(const char *own, char *out, size_t cap)
{
    @autoreleasepool {
        NSMutableArray *names = named(NO);
        AudioObjectID both[2];
        if (two(both))
            [names addObject:@(own)];
        give(names, out, cap);
    }
}

/// Whether this program may hear what comes in. The first time the Mac asks the person, and this waits.
int card_may_listen(void)
{
    if (@available(macOS 10.14, *)) {
        AVAuthorizationStatus is = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
        if (is != AVAuthorizationStatusNotDetermined)
            return is == AVAuthorizationStatusAuthorized;
        __block BOOL may = NO;
        dispatch_semaphore_t said = dispatch_semaphore_create(0);
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL yes) {
            may = yes;
            dispatch_semaphore_signal(said);
        }];
        dispatch_semaphore_wait(said, DISPATCH_TIME_FOREVER);
        return may;
    }
    return 1;
}

static Float64 rate(AudioObjectID of)
{
    Float64 hz = 0;
    return get(of, kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal, &hz, sizeof hz) ? hz : 0;
}

/// Whether it is at 48 kHz, once it has been told to. (It takes its time, and says yes before.)
static BOOL tuned(AudioObjectID of)
{
    if (rate(of) != HZ)
        set(of, kAudioDevicePropertyNominalSampleRate, &HZ, sizeof HZ);
    for (int i = 0; i < 100 && rate(of) != HZ; i++)
        usleep(20000);
    return rate(of) == HZ;
}

/// The Mac's way in and way out in one card, which nobody else sees and goes when this program does.
/// What comes in follows the clock of what goes out.
static AudioObjectID joined(const AudioObjectID both[2])
{
    NSString *uid[2];
    for (int i = 0; i < 2; i++)
        uid[i] = name(both[i], kAudioDevicePropertyDeviceUID, kAudioObjectPropertyScopeGlobal, 0);
    NSDictionary *what = @{
        @kAudioAggregateDeviceUIDKey : NSUUID.UUID.UUIDString,
        @kAudioAggregateDeviceNameKey : @"JS UltraRig",
        @kAudioAggregateDeviceIsPrivateKey : @1,
        @kAudioAggregateDeviceMainSubDeviceKey : uid[1],
        @kAudioAggregateDeviceSubDeviceListKey : @[
            @{@kAudioSubDeviceUIDKey : uid[1]},
            @{@kAudioSubDeviceUIDKey : uid[0], @kAudioSubDeviceDriftCompensationKey : @1},
        ],
    };
    AudioObjectID it = 0;
    if (AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)what, &it) != noErr)
        return 0;
    for (int i = 0; i < 100 && !(channels(it, kAudioObjectPropertyScopeInput) &&
                                 channels(it, kAudioObjectPropertyScopeOutput) >= 2); i++)
        usleep(20000);      // (it is there before what it is made of)
    return it;
}

void card_close(void)
{
    if (card.proc) {
        AudioDeviceStop(card.it, card.proc);
        AudioDeviceDestroyIOProcID(card.it, card.proc);
    }
    if (card.parts[0] && card.it)
        AudioHardwareDestroyAggregateDevice(card.it);
    memset(&card, 0, sizeof card);
}

/// What one way takes besides its buffer: what the card says, and what is left as a margin.
static UInt32 delay(AudioObjectPropertyScope scope)
{
    AudioObjectID stream = 0;
    get(card.it, kAudioDevicePropertyStreams, scope, &stream, sizeof stream);   // (the first of them)
    return number(card.it, kAudioDevicePropertyLatency, scope) +
           number(card.it, kAudioDevicePropertySafetyOffset, scope) +
           (stream ? number(stream, kAudioStreamPropertyLatency, kAudioObjectPropertyScopeGlobal) : 0);
}

/// The first sample of a channel, and how far the next one is. NULL: it isn't there.
static float *channel(const AudioBufferList *l, UInt32 which, UInt32 *step, UInt32 *frames)
{
    for (UInt32 i = 0; i < l->mNumberBuffers; i++) {
        const AudioBuffer *b = &l->mBuffers[i];
        if (which < b->mNumberChannels) {
            *step = b->mNumberChannels;
            *frames = MIN(*frames, b->mDataByteSize / (UInt32)sizeof(float) / *step);
            return b->mData ? (float *)b->mData + which : NULL;
        }
        which -= b->mNumberChannels;
    }
    return NULL;
}

/// The card's own thread, for each buffer. (What goes out comes in zeroes.)
static OSStatus turn(AudioObjectID it, const AudioTimeStamp *now, const AudioBufferList *in, const AudioTimeStamp *at,
                     AudioBufferList *out, const AudioTimeStamp *then, void *nothing)
{
    static float page[3][MOST];
    UInt32 step[3] = {1, 1, 1}, n = MOST;
    float *side[2];
    for (UInt32 i = 0; i < 2; i++)
        if (!(side[i] = channel(out, card.output + i, &step[i], &n)))
            return noErr;
    const float *heard = channel(in, card.first + card.input, &step[2], &n);
    for (UInt32 i = 0; i < n; i++)
        page[2][i] = heard ? heard[i * step[2]] : 0;
    card_turn(page[2], page[0], page[1], n);
    for (int s = 0; s < 2; s++)
        for (UInt32 i = 0; i < n; i++)
            side[s][i * step[s]] = page[s][i];
    return noErr;
}

/// Gets the card with that name ready (`own`: the Mac's own two), and says what it is like: also if it
/// can't be, as far as it is known.
int card_open(const char *which, const char *own, uint32_t input, uint32_t output, uint32_t buffer, struct card *is)
{
    @autoreleasepool {
        card_close();
        memset(is, 0, sizeof *is);
        card.own = !strcmp(which, own);
        for (NSNumber *d in cards())
            if (!card.it && [name(d.unsignedIntValue, kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, 0)
                                isEqualToString:@(which)])
                card.it = d.unsignedIntValue;
        if (card.it) {
            is->was = rate(card.it);
        } else {
            if (!(card.own ? two(card.parts) : halves(@(which), card.parts)))
                return GONE;
            is->was = rate(card.parts[1]);
            if (!tuned(card.parts[0]) || !tuned(card.parts[1]))
                return RATE;
            if (!(card.it = joined(card.parts)))
                return REFUSED;
        }
        if (!tuned(card.it))
            return RATE;
        is->inputs = channels(card.parts[0] ?: card.it, kAudioObjectPropertyScopeInput);
        is->outputs = channels(card.parts[1] ?: card.it, kAudioObjectPropertyScopeOutput);
        // (in the order they were joined: if the way out has inputs too, they come before)
        card.first = channels(card.it, kAudioObjectPropertyScopeInput) - is->inputs;
        if (input >= is->inputs || output + 1 >= is->outputs)
            return CHANNELS;
        AudioValueRange may = {1, MOST};
        get(card.it, kAudioDevicePropertyBufferFrameSizeRange, kAudioObjectPropertyScopeGlobal, &may, sizeof may);
        if (buffer) {
            UInt32 n = MIN(MAX(buffer, (UInt32)may.mMinimum), (UInt32)may.mMaximum);
            set(card.it, kAudioDevicePropertyBufferFrameSize, &n, sizeof n);
        }
        card.frames = number(card.it, kAudioDevicePropertyBufferFrameSize, kAudioObjectPropertyScopeGlobal);
        if (!card.frames || card.frames > MOST)
            return REFUSED;
        card.input = input;
        card.output = output;
        is->frames = card.frames;
        is->delay = 2 * card.frames + delay(kAudioObjectPropertyScopeInput) + delay(kAudioObjectPropertyScopeOutput);
        return FINE;
    }
}

/// What a channel of the card that is open is called. (Most have no name.)
void card_channel(int out, uint32_t which, char *text, size_t cap)
{
    @autoreleasepool {
        give(@[ name(card.it, kAudioObjectPropertyElementName,
                     out ? kAudioObjectPropertyScopeOutput : kAudioObjectPropertyScopeInput,
                     (out ? 0 : card.first) + which + 1) ],
             text, cap);
    }
}

int card_start(void)
{
    return AudioDeviceCreateIOProcID(card.it, turn, NULL, &card.proc) == noErr &&
           AudioDeviceStart(card.it, card.proc) == noErr;
}

/// Whether it goes on as it was opened. If another program changed it, or what the Mac plays through is
/// another one now, it has to be opened again.
int card_same(void)
{
    AudioObjectID both[2];
    return rate(card.it) == HZ &&
           number(card.it, kAudioDevicePropertyBufferFrameSize, kAudioObjectPropertyScopeGlobal) == card.frames &&
           (!card.own || (two(both) && !memcmp(both, card.parts, sizeof both)));
}

int card_there(void)
{
    return number(card.it, kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal) != 0;
}
