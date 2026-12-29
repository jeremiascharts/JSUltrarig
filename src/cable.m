// The cable to a real pedal on a Mac, for `app/real.rs`, which knows what to say: its MIDI, and the serial
// port of a Tank's console. (`cable.c` is the same for Windows.)
#import <Cocoa/Cocoa.h>
#import <CoreMIDI/CoreMIDI.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/serial/IOSerialKeys.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <termios.h>

enum { SERIAL = 1, HEARS = 2, SPEAKS = 4, BUSY = 8 };   // `Cable::open`
enum { TANK = 0x3654, CUBE = 0x301a };                  // their makers' numbers

void cable_midi(const uint8_t *bytes, size_t n);        // whatever comes by MIDI, from any thread
extern BOOL window_listens;

static int port = -1;
static MIDIClientRef client;
static MIDIPortRef in, out;
static MIDIEndpointRef from, to;

/// By its maker: a Cube Baby says nothing of UltraRig in its name. (Or by its name, if it isn't by USB.)
static BOOL its(MIDIEndpointRef e)
{
    CFStringRef name = NULL;
    SInt32 gone = 0, by = 0;
    MIDIObjectGetIntegerProperty(e, kMIDIPropertyOffline, &gone);
    MIDIObjectGetIntegerProperty(e, CFSTR("USBVendorProduct"), &by);
    if (!gone && (by >> 16 == TANK || by >> 16 == CUBE))
        return YES;
    if (gone || MIDIObjectGetStringProperty(e, kMIDIPropertyDisplayName, &name) != noErr || !name)
        return NO;
    return [(__bridge_transfer NSString *)name rangeOfString:@"ultrarig" options:NSCaseInsensitiveSearch].length != 0;
}

static int serial(void)
{
    io_iterator_t all = 0;
    io_object_t one;
    int is = 0;
    if (IOServiceGetMatchingServices(0, IOServiceMatching(kIOSerialBSDServiceValue), &all) != KERN_SUCCESS)
        return 0;
    while ((one = IOIteratorNext(all))) {
        NSNumber *by = (__bridge_transfer NSNumber *)IORegistryEntrySearchCFProperty(
            one, kIOServicePlane, CFSTR("idVendor"), NULL, kIORegistryIterateRecursively | kIORegistryIterateParents);
        NSString *path = (__bridge_transfer NSString *)IORegistryEntryCreateCFProperty(one, CFSTR(kIOCalloutDeviceKey), NULL, 0);
        IOObjectRelease(one);
        if (port >= 0 || by.intValue != TANK || !path)
            continue;
        port = open(path.fileSystemRepresentation, O_RDWR | O_NOCTTY | O_NONBLOCK);
        if (port < 0 && errno == EBUSY)
            is |= BUSY;
    }
    IOObjectRelease(all);
    if (port < 0)
        return is;
    struct termios how;
    ioctl(port, TIOCEXCL);
    tcgetattr(port, &how);
    cfmakeraw(&how);
    how.c_cflag |= CLOCAL | CREAD;
    tcsetattr(port, TCSANOW, &how);
    tcflush(port, TCIOFLUSH);
    return SERIAL;
}

void cable_close(void)
{
    if (port >= 0)
        close(port);
    if (client)
        MIDIClientDispose(client);      // (and its ports)
    port = -1;
    client = in = out = from = to = 0;
}

int cable_open(void)
{
    @autoreleasepool {
        cable_close();
        // (a program only knows what is plugged in later if the thread that used Core MIDI first is the window's)
        if (NSApp && !window_listens)
            return 0;
        int is = serial();
        MIDIClientCreateWithBlock(CFSTR("JS UltraRig, pedalera"), &client, NULL);
        MIDIInputPortCreateWithBlock(client, CFSTR("Oye"), &in, ^(const MIDIPacketList *list, void *nothing) {
            const MIDIPacket *p = &list->packet[0];
            for (UInt32 i = 0; i < list->numPackets; i++, p = MIDIPacketNext(p))
                cable_midi(p->data, p->length);
        });
        MIDIOutputPortCreate(client, CFSTR("Habla"), &out);
        for (ItemCount i = 0; !from && i < MIDIGetNumberOfSources(); i++)
            from = its(MIDIGetSource(i)) ? MIDIGetSource(i) : 0;
        for (ItemCount i = 0; !to && i < MIDIGetNumberOfDestinations(); i++)
            to = its(MIDIGetDestination(i)) ? MIDIGetDestination(i) : 0;
        if (from && MIDIPortConnectSource(in, from, NULL) == noErr)
            is |= HEARS;
        return is | (to ? SPEAKS : 0);
    }
}

// To its console: by the serial port, or else a whole long message. 0: it didn't get there.
int cable_send(const uint8_t *bytes, size_t n)
{
    if (port >= 0)
        return write(port, bytes, n) == (ssize_t)n;
    Byte room[1024];
    MIDIPacketList *list = (MIDIPacketList *)room;
    MIDIPacket *p = MIDIPacketListInit(list);
    return to && MIDIPacketListAdd(list, sizeof room, p, 0, n, bytes) && MIDISend(out, to, list) == noErr;
}

// What the serial port has, or gets in a moment. -1: it isn't there any more.
int cable_read(uint8_t *to, size_t cap)
{
    struct pollfd its = {port, POLLIN, 0};
    if (poll(&its, 1, 20) <= 0)
        return 0;
    ssize_t n = its.revents & POLLIN ? read(port, to, cap) : 0;
    return n > 0 ? (int)n : -1;
}

// ---- What `app/units.rs` says to a multi-effects of somebody's, by its own cable

/// What an output is called. Nil: it isn't there.
static NSString *name_of(MIDIEndpointRef e)
{
    CFStringRef name = NULL;
    SInt32 gone = 0;
    MIDIObjectGetIntegerProperty(e, kMIDIPropertyOffline, &gone);
    if (gone || MIDIObjectGetStringProperty(e, kMIDIPropertyDisplayName, &name) != noErr || !name)
        return nil;
    return (__bridge_transfer NSString *)name;
}

// The outputs there are now, a name per line.
void cable_outs(char *to, size_t cap)
{
    @autoreleasepool {
        NSMutableString *all = [NSMutableString new];
        // (as `cable_open`)
        for (ItemCount i = 0; !(NSApp && !window_listens) && i < MIDIGetNumberOfDestinations(); i++) {
            NSString *name = name_of(MIDIGetDestination(i));
            if (name)
                [all appendFormat:@"%@\n", name];
        }
        strlcpy(to, all.UTF8String, cap);
    }
}

// Tells the output with that name a message. 0: there is none. 1: it went. 2: it couldn't go.
int cable_tell(const char *name, const uint8_t *bytes, size_t n)
{
    @autoreleasepool {
        MIDIEndpointRef there = 0;
        for (ItemCount i = 0; !(NSApp && !window_listens) && !there && i < MIDIGetNumberOfDestinations(); i++)
            there = [name_of(MIDIGetDestination(i)) isEqualToString:@(name)] ? MIDIGetDestination(i) : 0;
        if (!there)
            return 0;
        MIDIClientRef its = 0;
        MIDIPortRef say = 0;
        Byte room[64];
        MIDIPacketList *list = (MIDIPacketList *)room;
        MIDIPacket *p = MIDIPacketListInit(list);
        BOOL went = MIDIClientCreateWithBlock(CFSTR("JS UltraRig, multiefectos"), &its, NULL) == noErr
            && MIDIOutputPortCreate(its, CFSTR("Habla"), &say) == noErr
            && MIDIPacketListAdd(list, sizeof room, p, 0, n, bytes) && MIDISend(say, there, list) == noErr;
        usleep(50000);      // (it goes by itself: it is waited for before the client goes)
        if (its)
            MIDIClientDispose(its);
        return went ? 1 : 2;
    }
}
