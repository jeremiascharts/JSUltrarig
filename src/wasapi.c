// The sound card of a pedal in Windows (WASAPI), for `card.rs`, which has the words and says when. A pedal has
// no ASIO driver: Windows knows it as a way in and a way out with the same name. One thread opens both,
// brings what comes in by one to what goes out by the other, and closes them. It has them for itself if it
// can (its own frames, and nothing in between), and else through Windows's mixer.
#define COBJMACROS
#define UNICODE
#define WIN32_LEAN_AND_MEAN
#define CONST_VTABLE
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <devicetopology.h>
#include <avrt.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>

enum { MOST = 2048, NAME = 256 };                       // frames at a time: `live::MOST`
enum { FINE, GONE, RATE, CHANNELS, REFUSED, DENIED };   // `card::open`
enum { WAY_IN, WAY_OUT };
#define UNIT (1e7 / 48000)      // a frame, in the units of time of Windows

struct card {
    uint32_t frames, delay, inputs, outputs;
    double was;                 // the rate it was at
};

void card_turn(const float *in, float *left, float *right, uint32_t frames);

// (by hand: not every compiler for Windows has them in a library)
static const GUID ENUMERATOR = {0xbcde0395, 0xe52f, 0x467c, {0x8e, 0x3d, 0xc4, 0x57, 0x92, 0x91, 0x69, 0x2e}};
static const GUID ALL = {0xa95664d2, 0x9614, 0x4f35, {0xa7, 0x46, 0xde, 0x8d, 0xb6, 0x36, 0x17, 0xe6}};
static const GUID CLIENT = {0x1cb9ad4c, 0xdbfa, 0x4c32, {0xb1, 0x78, 0xc2, 0xf5, 0x68, 0xa7, 0x03, 0xb2}};
static const GUID TOPOLOGY = {0x2a07407e, 0x6497, 0x4a18, {0x97, 0x87, 0x32, 0xf7, 0x9b, 0xd0, 0xd9, 0x8f}};
static const GUID SERVICE[2] = {{0xc8adbd64, 0xe71e, 0x48a0, {0xa4, 0xde, 0x18, 0x5c, 0x39, 0x5c, 0xd3, 0x17}},
                                {0xf294acfc, 0x3146, 0x4483, {0xa7, 0xbf, 0xad, 0xdc, 0xa7, 0xc2, 0x60, 0xe2}}};
static const PROPERTYKEY CALLED = {{0x026e516e, 0xb814, 0x414b, {0x83, 0xcd, 0x85, 0x6d, 0x6f, 0xef, 0x48, 0x22}}, 2};
static const GUID WHOLE = {1, 0, 0x10, {0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71}};    // samples: PCM, or
static const GUID REAL = {3, 0, 0x10, {0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71}};     // floating point

static struct {
    HANDLE thread, opened, begin, over;
    char name[NAME];
    UINT32 at[2], buffer;       // the first channel of each way, and the frames that were asked for
    struct card is;
    int how;
    volatile LONG lost;         // it has to be opened again
    // (from here on, the thread's)
    struct way {
        IMMDevice *device;
        IAudioClient *client;
        IUnknown *its;          // an IAudioCaptureClient, or an IAudioRenderClient
        HANDLE ready;
        WAVEFORMATEXTENSIBLE is;
        UINT32 frames;          // all those it holds
    } way[2];
    BOOL alone;                 // they are for this program, and no other
    float ring[4 * MOST];       // what has come in and hasn't gone out yet
    UINT32 wrote, read, most;
} card;

// COM, until the program ends. (Without this, the last thread to leave it takes Windows's sound library away, with
// a thread of its own still inside: the program falls.)
static void com(void)
{
    static CO_MTA_USAGE_COOKIE stays;
    if (!stays)
        CoIncrementMTAUsage(&stays);
}

// ---- Which

static void name_of(IMMDevice *d, char *out)
{
    IPropertyStore *its = NULL;
    PROPVARIANT v;
    memset(&v, 0, sizeof v);
    *out = 0;
    if (FAILED(IMMDevice_OpenPropertyStore(d, STGM_READ, &its)))
        return;
    if (SUCCEEDED(IPropertyStore_GetValue(its, &CALLED, &v)) && v.vt == VT_LPWSTR &&
        !WideCharToMultiByte(CP_UTF8, 0, v.pwszVal, -1, out, NAME, NULL, NULL))
        *out = 0;
    PropVariantClear(&v);
    IPropertyStore_Release(its);
}

// By its maker, which is in the path of what it is plugged to: M-VAVE's Tanks, and the Cube Baby's chip.
static BOOL is_pedal(IMMDevice *d)
{
    IDeviceTopology *its = NULL;
    IConnector *plug = NULL;
    WCHAR *path = NULL;
    BOOL is = FALSE;
    if (SUCCEEDED(IMMDevice_Activate(d, &TOPOLOGY, CLSCTX_ALL, NULL, (void **)&its))) {
        if (SUCCEEDED(IDeviceTopology_GetConnector(its, 0, &plug))) {
            if (SUCCEEDED(IConnector_GetDeviceIdConnectedTo(plug, &path)) && path) {
                CharLowerW(path);
                is = wcsstr(path, L"vid_3654") || wcsstr(path, L"vid_301a");
                CoTaskMemFree(path);
            }
            IConnector_Release(plug);
        }
        IDeviceTopology_Release(its);
    }
    return is;
}

// The way in or out of the card with that name (""  : of the first pedal), with its name in `is`. If there are
// several, the one that Windows uses. NULL: it isn't there.
static IMMDevice *find(IMMDeviceEnumerator *all, int way, const char *name, char *is)
{
    EDataFlow flow = way == WAY_OUT ? eRender : eCapture;
    IMMDeviceCollection *some = NULL;
    IMMDevice *d = NULL;
    if (SUCCEEDED(IMMDeviceEnumerator_GetDefaultAudioEndpoint(all, flow, eConsole, &d)) && d) {
        name_of(d, is);
        if (*name ? !strcmp(is, name) : is_pedal(d))
            return d;
        IMMDevice_Release(d);
    }
    if (FAILED(IMMDeviceEnumerator_EnumAudioEndpoints(all, flow, DEVICE_STATE_ACTIVE, &some)))
        return NULL;
    for (UINT i = 0; d = NULL, SUCCEEDED(IMMDeviceCollection_Item(some, i, &d)) && d; i++) {
        name_of(d, is);
        if (*name ? !strcmp(is, name) : is_pedal(d))
            break;
        IMMDevice_Release(d);
    }
    IMMDeviceCollection_Release(some);
    return d;
}

// The pedal that is plugged in, or nothing.
void card_pedal(char *out, size_t cap)
{
    IMMDeviceEnumerator *all = NULL;
    IMMDevice *in = NULL, *o = NULL;
    char name[NAME], its[NAME];
    *out = 0;
    com();
    if (SUCCEEDED(CoCreateInstance(&ENUMERATOR, NULL, CLSCTX_ALL, &ALL, (void **)&all))) {
        if ((in = find(all, WAY_IN, "", name)) && *name && (o = find(all, WAY_OUT, name, its)))
            snprintf(out, cap, "%s", name);
        if (in)
            IMMDevice_Release(in);
        if (o)
            IMMDevice_Release(o);
        IMMDeviceEnumerator_Release(all);
    }
}

int card_may_listen(void) { return 1; }     // (it is known when it is opened: DENIED)

// ---- The two ways

static void shut(struct way *w)
{
    if (w->client)
        IAudioClient_Stop(w->client);
    if (w->its)
        IUnknown_Release(w->its);
    if (w->client)
        IAudioClient_Release(w->client);
    w->its = NULL;
    w->client = NULL;
}

// Its samples, of so many bits in so much room.
static void samples(WAVEFORMATEXTENSIBLE *f, WORD room, WORD bits, const GUID *kind)
{
    f->Format.wBitsPerSample = room;
    f->Format.nBlockAlign = f->Format.nChannels * room / 8;
    f->Format.nAvgBytesPerSec = 48000 * f->Format.nBlockAlign;
    f->Samples.wValidBitsPerSample = bits;
    f->SubFormat = *kind;
}

static HRESULT open_way(int i, BOOL alone)
{
    static const WORD kinds[][2] = {{24, 24}, {32, 24}, {16, 16}};
    struct way *w = &card.way[i];
    WAVEFORMATEXTENSIBLE *f = &w->is;
    REFERENCE_TIME usual = 0, least = 0, period = 0;
    HRESULT hr;
    for (int tries = 0; tries < 3; tries++) {
        WAVEFORMATEX *mix = NULL;
        shut(w);
        if (FAILED(hr = IMMDevice_Activate(w->device, &CLIENT, CLSCTX_ALL, NULL, (void **)&w->client)) ||
            FAILED(hr = IAudioClient_GetMixFormat(w->client, &mix)))
            return hr;
        memset(f, 0, sizeof *f);
        f->Format.wFormatTag = WAVE_FORMAT_EXTENSIBLE;
        f->Format.nChannels = mix->nChannels;
        f->Format.nSamplesPerSec = 48000;
        f->Format.cbSize = sizeof *f - sizeof f->Format;
        f->dwChannelMask = mix->wFormatTag == WAVE_FORMAT_EXTENSIBLE ? ((WAVEFORMATEXTENSIBLE *)mix)->dwChannelMask
                                                                     : (mix->nChannels == 1 ? 4u : 3u);
        CoTaskMemFree(mix);
        if (!alone) {
            samples(f, 32, 32, &REAL);
            hr = IAudioClient_Initialize(w->client, AUDCLNT_SHAREMODE_SHARED,
                                         AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM |
                                             AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                                         0, 0, &f->Format, NULL);
            break;
        }
        hr = AUDCLNT_E_UNSUPPORTED_FORMAT;
        for (int k = 0; k < 3 && hr != S_OK; k++) {
            samples(f, kinds[k][0], kinds[k][1], &WHOLE);
            hr = IAudioClient_IsFormatSupported(w->client, AUDCLNT_SHAREMODE_EXCLUSIVE, &f->Format, NULL);
        }
        if (hr != S_OK)
            return FAILED(hr) ? hr : AUDCLNT_E_UNSUPPORTED_FORMAT;
        if (!period) {
            IAudioClient_GetDevicePeriod(w->client, &usual, &least);
            period = (REFERENCE_TIME)(card.buffer * UNIT + 0.5);
            period = !period ? usual : period < least ? least : period;
        }
        hr = IAudioClient_Initialize(w->client, AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period,
                                     period, &f->Format, NULL);
        UINT32 n = 0;
        if (hr == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED && SUCCEEDED(IAudioClient_GetBufferSize(w->client, &n)))
            period = (REFERENCE_TIME)(n * UNIT + 0.5);     // (as many as fit in what it moves at a time)
        else if (hr == AUDCLNT_E_INVALID_DEVICE_PERIOD)
            period = usual;
        else
            break;
    }
    if (SUCCEEDED(hr))
        hr = IAudioClient_SetEventHandle(w->client, w->ready);
    if (SUCCEEDED(hr))
        hr = IAudioClient_GetBufferSize(w->client, &w->frames);
    if (SUCCEEDED(hr))
        hr = IAudioClient_GetService(w->client, &SERVICE[i], (void **)&w->its);
    return hr;
}

static int prepare(void)
{
    IMMDeviceEnumerator *all = NULL;
    char its[NAME];
    HRESULT hr = CoCreateInstance(&ENUMERATOR, NULL, CLSCTX_ALL, &ALL, (void **)&all);
    if (FAILED(hr))
        return REFUSED;
    for (int i = 0; i < 2; i++)
        card.way[i].device = find(all, i, card.name, its);
    IMMDeviceEnumerator_Release(all);
    if (!card.way[WAY_IN].device || !card.way[WAY_OUT].device)
        return GONE;
    // both the same way: with one of them through the mixer, the other gains nothing
    for (card.alone = TRUE;; card.alone = FALSE) {
        hr = open_way(WAY_IN, card.alone);
        if (SUCCEEDED(hr))
            hr = open_way(WAY_OUT, card.alone);
        if (SUCCEEDED(hr) && (!card.alone || (card.way[WAY_IN].frames <= MOST && card.way[WAY_OUT].frames <= MOST)))
            break;
        shut(&card.way[WAY_IN]);
        shut(&card.way[WAY_OUT]);
        if (!card.alone)
            return hr == E_ACCESSDENIED ? DENIED : REFUSED;
    }
    struct card *is = &card.is;
    is->inputs = card.way[WAY_IN].is.Format.nChannels;
    is->outputs = card.way[WAY_OUT].is.Format.nChannels;
    is->was = 48000;
    is->frames = card.alone ? card.way[WAY_OUT].frames : 480;
    card.most = 3 * (card.alone && card.way[WAY_IN].frames > is->frames ? card.way[WAY_IN].frames : is->frames);
    // (one buffer to come in and two to go out, and about another that they wait for one another)
    is->delay = card.way[WAY_IN].frames + card.way[WAY_OUT].frames * (card.alone ? 2 : 1) + is->frames;
    return card.at[WAY_IN] < is->inputs && card.at[WAY_OUT] + 1 < is->outputs ? FINE : CHANNELS;
}

// ---- What sounds

static float sample(const BYTE *b, WORD room)
{
    float f;
    if (room == 16)
        return (int16_t)(b[0] | b[1] << 8) / 32768.f;
    if (room == 24)
        return (int32_t)((uint32_t)b[0] << 8 | (uint32_t)b[1] << 16 | (uint32_t)b[2] << 24) / 2147483648.f;
    if (card.alone)
        return *(const int32_t *)b / 2147483648.f;
    memcpy(&f, b, 4);
    return f;
}

static void put(BYTE *b, WORD room, float v)
{
    if (!card.alone) {
        memcpy(b, &v, 4);
        return;
    }
    const float full = room == 16 ? 32768.f : 8388608.f;
    float s = v * full;
    int32_t n = (int32_t)lrintf(s < -full ? -full : s > full - 1 ? full - 1 : s);
    if (room == 32)     // (24 bits, the highest)
        n = (int32_t)((uint32_t)n << 8);
    memcpy(b, &n, room / 8);
}

#define SIZE (sizeof card.ring / sizeof *card.ring)

static BOOL hears(void)
{
    struct way *w = &card.way[WAY_IN];
    WORD room = w->is.Format.wBitsPerSample, step = w->is.Format.nBlockAlign;
    IAudioCaptureClient *its = (IAudioCaptureClient *)w->its;
    BYTE *page;
    UINT32 n;
    DWORD how;
    HRESULT hr;
    while ((hr = IAudioCaptureClient_GetBuffer(its, &page, &n, &how, NULL, NULL)) == S_OK && n) {
        page += card.at[WAY_IN] * room / 8;
        for (UINT32 i = 0; i < n; i++, page += step)
            card.ring[card.wrote++ % SIZE] = how & AUDCLNT_BUFFERFLAGS_SILENT ? 0 : sample(page, room);
        if (FAILED(hr = IAudioCaptureClient_ReleaseBuffer(its, n)))
            break;
    }
    // (what is waiting beyond that was a jam, and would be a delay from then on)
    if (card.wrote - card.read > card.most)
        card.read = card.wrote - card.is.frames;
    return SUCCEEDED(hr);
}

static BOOL speaks(void)
{
    static float in[MOST], side[2][MOST];
    struct way *w = &card.way[WAY_OUT];
    WORD room = w->is.Format.wBitsPerSample, step = w->is.Format.nBlockAlign;
    IAudioRenderClient *its = (IAudioRenderClient *)w->its;
    UINT32 n = card.is.frames, full = 0;
    if (!card.alone && FAILED(IAudioClient_GetCurrentPadding(w->client, &full)))
        return FALSE;
    for (; full + n <= w->frames; full += n) {
        BYTE *page;
        if (FAILED(IAudioRenderClient_GetBuffer(its, n, &page)))
            return FALSE;
        for (UINT32 i = 0; i < n; i++)
            in[i] = card.read != card.wrote ? card.ring[card.read++ % SIZE] : 0;
        card_turn(in, side[0], side[1], n);
        memset(page, 0, n * step);
        for (UINT32 i = 0; i < n; i++)
            for (int s = 0; s < 2; s++)
                put(page + i * step + (card.at[WAY_OUT] + s) * room / 8, room, side[s][i]);
        if (FAILED(IAudioRenderClient_ReleaseBuffer(its, n, 0)))
            return FALSE;
    }
    return TRUE;
}

static BOOL starts(void)
{
    struct way *w = &card.way[WAY_OUT];
    IAudioRenderClient *its = (IAudioRenderClient *)w->its;
    BYTE *page;
    return SUCCEEDED(IAudioRenderClient_GetBuffer(its, w->frames, &page)) &&
           SUCCEEDED(IAudioRenderClient_ReleaseBuffer(its, w->frames, AUDCLNT_BUFFERFLAGS_SILENT)) &&
           SUCCEEDED(IAudioClient_Start(card.way[WAY_IN].client)) && SUCCEEDED(IAudioClient_Start(w->client));
}

static DWORD WINAPI play(void *nothing)
{
    (void)nothing;
    com();
    card.how = prepare();
    SetEvent(card.opened);
    HANDLE first[] = {card.over, card.begin}, each[] = {card.over, card.way[WAY_IN].ready, card.way[WAY_OUT].ready};
    if (card.how == FINE && WaitForMultipleObjects(2, first, FALSE, INFINITE) == WAIT_OBJECT_0 + 1) {
        DWORD index = 0, what = 0;
        HANDLE pro = AvSetMmThreadCharacteristicsW(L"Pro Audio", &index);
        BOOL well = starts();
        while (well && (what = WaitForMultipleObjects(3, each, FALSE, INFINITE)) != WAIT_OBJECT_0)
            well = what == WAIT_OBJECT_0 + 1 ? hears() : what == WAIT_OBJECT_0 + 2 && speaks();
        InterlockedExchange(&card.lost, !well);
        if (pro)
            AvRevertMmThreadCharacteristics(pro);
    }
    for (int i = 0; i < 2; i++) {
        shut(&card.way[i]);
        if (card.way[i].device)
            IMMDevice_Release(card.way[i].device);
    }
    return 0;
}

// ---- What `card.rs` asks for

void card_close(void)
{
    HANDLE all[] = {card.thread, card.opened, card.begin, card.over, card.way[WAY_IN].ready, card.way[WAY_OUT].ready};
    if (card.thread) {
        SetEvent(card.over);
        WaitForSingleObject(card.thread, INFINITE);
    }
    for (int i = 0; i < 6; i++)
        if (all[i])
            CloseHandle(all[i]);
    memset(&card, 0, sizeof card);
}

int card_open(const char *which, const char *own, uint32_t input, uint32_t output, uint32_t buffer, struct card *is)
{
    (void)own;
    card_close();
    snprintf(card.name, NAME, "%s", which);
    card.at[WAY_IN] = input;
    card.at[WAY_OUT] = output;
    card.buffer = buffer < MOST ? buffer : MOST;
    card.opened = CreateEventW(NULL, TRUE, FALSE, NULL);
    card.begin = CreateEventW(NULL, TRUE, FALSE, NULL);
    card.over = CreateEventW(NULL, TRUE, FALSE, NULL);
    card.way[WAY_IN].ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    card.way[WAY_OUT].ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    card.how = REFUSED;
    if ((card.thread = CreateThread(NULL, 0, play, NULL, 0, NULL)))
        WaitForSingleObject(card.opened, INFINITE);
    *is = card.is;
    return card.how;
}

void card_channel(int out, uint32_t which, char *text, size_t cap)
{
    (void)out, (void)which, (void)cap;
    *text = 0;      // (Windows doesn't say)
}

int card_start(void) { return SetEvent(card.begin) != 0; }
int card_same(void) { return !card.lost; }
int card_there(void) { return 1; }      // (one that goes is lost, and then it isn't there to be opened)
