// What this plugin and its test use of VST 3's interfaces (Steinberg's, https://github.com/steinbergmedia),
// written again as a host sees them: the order of the functions, the structures and the numbers.
#pragma once
#include <stdint.h>

typedef int32_t Result;
typedef uint8_t Bool;
typedef const char *Text;
typedef char16_t Name[128];

// (on Windows they are COM's: the results, and how an identity is laid out in its 16 bytes)
#ifdef _WIN32
enum : Result { OK = 0, NO = 1, NO_INTERFACE = (Result)0x80004002, NOT_IMPLEMENTED = (Result)0x80004001, INVALID = (Result)0x80070057 };
#define ID(a, b, c, d) {LE(a), (char)((b) >> 16), (char)((b) >> 24), (char)(b), (char)((b) >> 8), BE(c), BE(d)}
#else
enum : Result { OK = 0, NO = 1, NO_INTERFACE = -1, INVALID = 2, NOT_IMPLEMENTED = 3 };
#define ID(a, b, c, d) {BE(a), BE(b), BE(c), BE(d)}
#endif
#define BE(v) (char)((v) >> 24), (char)((v) >> 16), (char)((v) >> 8), (char)(v)
#define LE(v) (char)(v), (char)((v) >> 8), (char)((v) >> 16), (char)((v) >> 24)
#define INTERFACE(a, b, c, d) static constexpr char id[16] = ID(a, b, c, d)

struct Unknown {
    INTERFACE(0x00000000u, 0x00000000u, 0xC0000000u, 0x00000046u);
    virtual Result query(const char *id, void **out) = 0;
    virtual uint32_t retain() = 0;
    virtual uint32_t release() = 0;
};

struct Stream : Unknown { // IBStream
    INTERFACE(0xC3BF6EA2u, 0x30994752u, 0x9B6BF990u, 0x1EE33E9Bu);
    virtual Result read(void *to, int32_t n, int32_t *done) = 0;
    virtual Result write(void *from, int32_t n, int32_t *done) = 0;
    virtual Result seek(int64_t at, int32_t how, int64_t *is) = 0;
    virtual Result tell(int64_t *at) = 0;
};

// ---- The factory

struct FactoryInfo { // PFactoryInfo
    char vendor[64], url[256], email[128];
    int32_t flags; // 16: Unicode
};
struct ClassInfo { // PClassInfo
    char id[16];
    int32_t many; // 0x7FFFFFFF: as many as wanted
    char category[32], name[64];
};
struct ClassInfo2 { // PClassInfo2
    char id[16];
    int32_t many;
    char category[32], name[64];
    uint32_t flags;
    char kinds[128], vendor[64], version[64], sdk[64];
};
struct Factory : Unknown { // IPluginFactory
    INTERFACE(0x7A4D811Cu, 0x52114A1Fu, 0xAED9D2EEu, 0x0B43BF9Fu);
    virtual Result info(FactoryInfo *) = 0;
    virtual int32_t count() = 0;
    virtual Result classInfo(int32_t which, ClassInfo *) = 0;
    virtual Result create(const char *what, const char *as, void **out) = 0;
};
struct Factory2 : Factory { // IPluginFactory2
    INTERFACE(0x0007B650u, 0xF24B4C0Bu, 0xA464EDB9u, 0xF00B2ABBu);
    virtual Result classInfo2(int32_t which, ClassInfo2 *) = 0;
};
// ---- The effect: it processes (Component, Processor) and it is seen (Controller), all in one

struct Base : Unknown { // IPluginBase
    INTERFACE(0x22888DDBu, 0x156E45AEu, 0x8358B348u, 0x08190625u);
    virtual Result initialize(Unknown *host) = 0;
    virtual Result terminate() = 0;
};

enum { AUDIO = 0 };                  // MediaTypes: kAudio, kEvent
enum { INPUT = 0, OUTPUT = 1 };      // BusDirections
struct BusInfo {
    int32_t media, direction, channels;
    Name name;
    int32_t kind;   // 0: the main one
    uint32_t flags; // 1: active from the start
};
struct Route { // RoutingInfo
    int32_t media, bus, channel;
};
struct Component : Base { // IComponent
    INTERFACE(0xE831FF31u, 0xF2D54301u, 0x928EBBEEu, 0x25697802u);
    virtual Result controllerId(char *id) = 0;
    virtual Result setIoMode(int32_t) = 0;
    virtual int32_t busCount(int32_t media, int32_t direction) = 0;
    virtual Result busInfo(int32_t media, int32_t direction, int32_t which, BusInfo &) = 0;
    virtual Result routing(Route &in, Route &out) = 0;
    virtual Result activateBus(int32_t media, int32_t direction, int32_t which, Bool on) = 0;
    virtual Result setActive(Bool on) = 0;
    virtual Result setState(Stream *) = 0;
    virtual Result getState(Stream *) = 0;
};

enum { REALTIME = 0, PREFETCH = 1, OFFLINE = 2 }; // ProcessModes
enum { FLOATS = 0, DOUBLES = 1 };                 // SymbolicSampleSizes
enum : uint64_t { STEREO = 3, MONO = 1 << 19 };   // SpeakerArr: kStereo, kMono
struct Setup { // ProcessSetup
    int32_t mode, sample, most;
    double rate;
};
struct Bus { // AudioBusBuffers
    int32_t channels;
    uint64_t silent;
    float **pages;
};
struct ValueQueue : Unknown { // IParamValueQueue: one parameter's changes in a block
    virtual uint32_t parameter() = 0;
    virtual int32_t count() = 0;
    virtual Result point(int32_t which, int32_t &offset, double &value) = 0;
    virtual Result add(int32_t offset, double value, int32_t &which) = 0;
};
struct Changes : Unknown { // IParameterChanges
    virtual int32_t count() = 0;
    virtual ValueQueue *queue(int32_t which) = 0;
    virtual ValueQueue *add(const uint32_t &parameter, int32_t &which) = 0;
};
struct Data { // ProcessData
    int32_t mode, sample, frames, inputCount, outputCount;
    Bus *inputs, *outputs;
    Changes *parametersIn, *parametersOut;
    void *eventsIn, *eventsOut, *context;
};
struct Processor : Unknown { // IAudioProcessor
    INTERFACE(0x42043F99u, 0xB7DA453Cu, 0xA569E79Du, 0x9AAEC33Du);
    virtual Result setArrangements(uint64_t *in, int32_t inputs, uint64_t *out, int32_t outputs) = 0;
    virtual Result arrangement(int32_t direction, int32_t which, uint64_t &) = 0;
    virtual Result canProcess(int32_t sample) = 0;
    virtual uint32_t latency() = 0;
    virtual Result setup(Setup &) = 0;
    virtual Result setProcessing(Bool on) = 0;
    virtual Result process(Data &) = 0;
    virtual uint32_t tail() = 0;
};

enum { VALUES_CHANGED = 1 << 2, LATENCY_CHANGED = 1 << 3 }; // RestartFlags: kParamValuesChanged, kLatencyChanged
struct Handler : Unknown { // IComponentHandler
    INTERFACE(0x93A0BEA3u, 0x0BD045DBu, 0x8E890B0Cu, 0xC1E46AC6u);
    virtual Result beginEdit(uint32_t) = 0;
    virtual Result performEdit(uint32_t, double) = 0;
    virtual Result endEdit(uint32_t) = 0;
    virtual Result restart(int32_t flags) = 0;
};
struct Handler2 : Unknown { // IComponentHandler2
    INTERFACE(0xF040B4B3u, 0xA36045ECu, 0xABCDC045u, 0xB4D5A2CCu);
    virtual Result setDirty(Bool) = 0;
    virtual Result requestOpenEditor(Text) = 0;
    virtual Result startGroupEdit() = 0;
    virtual Result finishGroupEdit() = 0;
};
enum { CAN_AUTOMATE = 1, IS_LIST = 8 }; // ParameterFlags: kCanAutomate, kIsList
struct Parameter {                     // ParameterInfo
    uint32_t id;
    Name title, shortTitle, units;
    int32_t steps; // 0: continuous
    double usual;
    int32_t unit, flags;
};
struct View;
struct Controller : Base { // IEditController
    INTERFACE(0xDCD7BBE3u, 0x7742448Du, 0xA874AACCu, 0x979C759Eu);
    virtual Result setComponentState(Stream *) = 0;
    virtual Result setSeen(Stream *) = 0; // setState, getState: of what is seen, and not of the sound
    virtual Result getSeen(Stream *) = 0;
    virtual int32_t parameterCount() = 0;
    virtual Result parameterInfo(int32_t which, Parameter &) = 0;
    virtual Result parameterText(uint32_t id, double, char16_t *) = 0;
    virtual Result parameterValue(uint32_t id, char16_t *, double &) = 0;
    virtual double toPlain(uint32_t id, double) = 0;
    virtual double toNormalized(uint32_t id, double) = 0;
    virtual double parameter(uint32_t id) = 0;
    virtual Result setParameter(uint32_t id, double) = 0;
    virtual Result setHandler(Handler *) = 0;
    virtual View *createView(Text what) = 0;
};

// ---- What is seen of it

struct Rect { // ViewRect
    int32_t left, top, right, bottom;
};
struct Frame : Unknown { // IPlugFrame
    INTERFACE(0x367FAF01u, 0xAFA94693u, 0x8D4DA2A0u, 0xED0882A3u);
    virtual Result resize(View *, Rect *) = 0;
};
struct View : Unknown { // IPlugView
    INTERFACE(0x5BC32507u, 0xD06049EAu, 0xA6151B52u, 0x2B755B29u);
    virtual Result supports(Text kind) = 0; // "NSView", "HWND"
    virtual Result attached(void *parent, Text kind) = 0;
    virtual Result removed() = 0;
    virtual Result onWheel(float) = 0;
    virtual Result onKeyDown(char16_t, int16_t, int16_t) = 0;
    virtual Result onKeyUp(char16_t, int16_t, int16_t) = 0;
    virtual Result getSize(Rect *) = 0;
    virtual Result onSize(Rect *) = 0;
    virtual Result onFocus(Bool) = 0;
    virtual Result setFrame(Frame *) = 0;
    virtual Result canResize() = 0;
    virtual Result constrain(Rect *) = 0;
};
struct Scale : Unknown { // IPlugViewContentScaleSupport
    INTERFACE(0x65ED9690u, 0x8AC44525u, 0x8AADEF7Au, 0x72EA703Fu);
    virtual Result setScale(float) = 0;
};
