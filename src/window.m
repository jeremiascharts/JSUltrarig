// The app's window on a Mac, with the page (`page.m`), MIDI (Core MIDI) and the way out. What it asks for
// and is told is in `window.rs`, as for the one of Windows (`window.c`).
#import "page.h"
#import <CoreAudio/CoreAudio.h>
#import <CoreMIDI/CoreMIDI.h>
#import <WebKit/WebKit.h>

int app_url(unichar *out, size_t cap);
int app_may_open(const unichar *with);
void app_opened(void);
void app_midi_name(unichar *out, size_t cap);
void app_midi_list(const unichar *names, int state);
void app_midi_bytes(const uint8_t *bytes, size_t n);
int app_close_asked(void);
void app_end(void);
void app_note(const unichar *line);

static NSString *const ALSO =
    @"\n\nDeja esta ventana abierta mientras tocas: al cerrarla se apaga.";

/// With its end, for as long as the pool lasts.
static const unichar *units(NSString *text)
{
    return [[text stringByAppendingString:@"\0"] dataUsingEncoding:NSUTF16LittleEndianStringEncoding].bytes;
}

static NSString *taken(const unichar *text)
{
    NSUInteger n = 0;
    while (text[n])
        n++;
    return [NSString stringWithCharacters:text length:n];
}

@interface App : NSObject <NSApplicationDelegate, NSWindowDelegate>
@end

@implementation App {
    NSWindow *window;
    Page *view;
    id awake;               // (or macOS slows down a program whose window nobody sees)
    BOOL asking, leaving;
    MIDIClientRef client;
    MIDIPortRef port;
    MIDIEndpointRef plugged;
}

static App *it;
BOOL window_listens;        // Core MIDI has been used here (`cable.m`)

// ---- MIDI, and whatever is plugged in or out

- (void)devices
{
    unichar buffer[256];
    app_midi_name(buffer, 256);
    NSString *chosen = taken(buffer);
    NSMutableArray *names = [NSMutableArray new];
    MIDIEndpointRef is = 0;
    for (ItemCount i = 0; i < MIDIGetNumberOfSources(); i++) {
        CFStringRef name = NULL;
        if (MIDIObjectGetStringProperty(MIDIGetSource(i), kMIDIPropertyDisplayName, &name) != noErr || !name)
            continue;
        [names addObject:CFBridgingRelease(name)];
        if (!is && [names.lastObject isEqual:chosen])
            is = MIDIGetSource(i);
    }
    if (is != plugged) {
        if (plugged)
            MIDIPortDisconnectSource(port, plugged);
        plugged = is && MIDIPortConnectSource(port, is, NULL) == noErr ? is : 0;
    }
    app_midi_list(units([names componentsJoinedByString:@"\n"]), 0);
}

- (void)listen
{
    MIDIClientCreateWithBlock(CFSTR("JS UltraRig"), &client, ^(const MIDINotification *what) {
        if (what->messageID == kMIDIMsgSetupChanged)
            [self devices];
    });
    MIDIInputPortCreateWithBlock(client, CFSTR("Pedalera"), &port, ^(const MIDIPacketList *list, void *from) {
        const MIDIPacket *p = &list->packet[0];
        for (UInt32 i = 0; i < list->numPackets; i++, p = MIDIPacketNext(p))
            app_midi_bytes(p->data, p->length);
    });
    window_listens = YES;
    for (NSNumber *what in @[ @(kAudioHardwarePropertyDevices), @(kAudioHardwarePropertyDefaultInputDevice),
                              @(kAudioHardwarePropertyDefaultOutputDevice) ]) {
        AudioObjectPropertyAddress at = {what.unsignedIntValue, kAudioObjectPropertyScopeGlobal, 0};
        AudioObjectAddPropertyListenerBlock(kAudioObjectSystemObject, &at, dispatch_get_main_queue(),
                                            ^(UInt32 n, const AudioObjectPropertyAddress *all) { [self devices]; });
    }
    [self devices];
}

// ---- From the start to the end

/// Each of `items`: what it says, what it does and its key. An empty one: a line.
- (void)menu:(NSString *)title in:(NSMenu *)bar with:(NSArray<NSArray<NSString *> *> *)items
{
    NSMenu *menu = [[NSMenu alloc] initWithTitle:title];
    for (NSArray<NSString *> *i in items)
        [menu addItem:i.count ? [[NSMenuItem alloc] initWithTitle:i[0] action:NSSelectorFromString(i[1])
                                                    keyEquivalent:i[2]]
                              : NSMenuItem.separatorItem];
    [bar addItemWithTitle:title action:nil keyEquivalent:@""].submenu = menu;
}

- (void)applicationWillFinishLaunching:(NSNotification *)n
{
    NSMenu *bar = [NSMenu new];
    [self menu:@"JS UltraRig" in:bar with:@[
        @[ @"Acerca de JS UltraRig", @"orderFrontStandardAboutPanel:", @"" ], @[],
        @[ @"Ocultar JS UltraRig", @"hide:", @"h" ], @[ @"Ocultar otros", @"hideOtherApplications:", @"" ], @[],
        @[ @"Salir de JS UltraRig", @"leave:", @"q" ],
    ]];
    [self menu:@"Edición" in:bar with:@[
        @[ @"Deshacer", @"undo:", @"z" ], @[ @"Rehacer", @"redo:", @"Z" ], @[],
        @[ @"Cortar", @"cut:", @"x" ], @[ @"Copiar", @"copy:", @"c" ], @[ @"Pegar", @"paste:", @"v" ],
        @[ @"Seleccionar todo", @"selectAll:", @"a" ],
    ]];
    [self menu:@"Ventana" in:bar with:@[
        @[ @"Minimizar", @"performMiniaturize:", @"m" ], @[ @"Zoom", @"performZoom:", @"" ],
        @[ @"Pantalla completa", @"toggleFullScreen:", @"f" ], @[], @[ @"Cerrar", @"performClose:", @"w" ],
    ]];
    [bar.itemArray.lastObject.submenu itemWithTitle:@"Pantalla completa"].keyEquivalentModifierMask =
        NSEventModifierFlagCommand | NSEventModifierFlagControl;
    NSApp.mainMenu = bar;

    NSRect screen = NSScreen.mainScreen.visibleFrame;
    window = [[NSWindow alloc]
        initWithContentRect:NSMakeRect(0, 0, MIN(1360, screen.size.width), MIN(860, screen.size.height - 28))
                  styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable |
                            NSWindowStyleMaskResizable
                    backing:NSBackingStoreBuffered
                      defer:NO];
    window.releasedWhenClosed = NO;
    window.delegate = self;
    window.title = @"JS UltraRig";
    window.backgroundColor = PAPER;
    window.titlebarAppearsTransparent = YES;
    window.collectionBehavior = NSWindowCollectionBehaviorFullScreenPrimary;
    window.contentMinSize = NSMakeSize(MIN(1000, screen.size.width), MIN(640, screen.size.height - 28));
    if (@available(macOS 10.14, *))
        window.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    [window center];
    [window setFrameAutosaveName:@"ventana"];

    view = [[Page alloc] initWithFrame:window.contentView.bounds];
    view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    view.also = ALSO;
    view.note = ^(NSString *text) { app_note(units([@"Ventana: " stringByAppendingString:text])); };
    view.opened = ^(NSView *web) {
        [it->window makeFirstResponder:web];
        app_opened();
    };
    [window.contentView addSubview:view];
}

- (void)applicationDidFinishLaunching:(NSNotification *)n
{
    awake = [NSProcessInfo.processInfo
        beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical
                          reason:@"Una guitarra suena en directo"];
    [window makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];

    unichar text[1200];
    int begun = app_url(text, 1200);
    if (!begun)
        return [view say:taken(text)];
    NSURL *page = [NSURL URLWithString:taken(text)];
    // (Core MIDI may take a second to answer the first time)
    [self performSelector:@selector(listen) withObject:nil afterDelay:0.5];

    NSString *version = [NSBundle bundleForClass:WKWebView.class].infoDictionary[@"CFBundleVersion"];
    if (NSEvent.modifierFlags & NSEventModifierFlagShift)
        return [view show:page inBrowser:@"con Mayús"];
    if (!app_may_open(units([@"WebKit " stringByAppendingString:version ?: @""])))
        return [view show:page inBrowser:@"la última vez no llegó a abrirse"];
    [view show:page];
}

/// The second time the person wants out whatever the page says. (macOS pays no attention to it.)
- (void)leave:(id)sender
{
    asking ? [self quit] : [NSApp terminate:nil];
}

- (BOOL)windowShouldClose:(NSWindow *)w
{
    [self leave:nil];
    return NO;
}

/// The page may have something unsaved: it is asked, and has three seconds to say that it knows.
- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)a
{
    if (leaving || !app_close_asked())
        return NSTerminateNow;
    asking = YES;
    [self performSelector:@selector(quit) withObject:nil afterDelay:3 inModes:@[ NSRunLoopCommonModes ]];
    return NSTerminateLater;
}

- (void)forget
{
    [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(quit) object:nil];
}

- (void)quit
{
    leaving = YES;
    if (asking)
        [NSApp replyToApplicationShouldTerminate:YES];
    else
        [NSApp terminate:nil];
}

- (void)stay
{
    [self forget];
    if (asking)
        [NSApp replyToApplicationShouldTerminate:NO];
    asking = NO;
}

- (void)applicationWillTerminate:(NSNotification *)n
{
    [window orderOut:nil];
    app_end();
}

- (BOOL)applicationSupportsSecureRestorableState:(NSApplication *)a
{
    return YES;
}

@end

// ---- For `window.rs`, from any thread

static void later(SEL what)
{
    [it performSelectorOnMainThread:what withObject:nil waitUntilDone:NO modes:@[ NSRunLoopCommonModes ]];
}
void window_quit(void) { later(@selector(quit)); }
void window_wait(void) { later(@selector(forget)); }
void window_stay(void) { later(@selector(stay)); }
void window_midi_changed(void) { later(@selector(devices)); }

void window_main(void)
{
    @autoreleasepool {
        // (one at a time: they would write in the same files)
        NSRunningApplication *me = NSRunningApplication.currentApplication;
        for (NSRunningApplication *a in
             [NSRunningApplication runningApplicationsWithBundleIdentifier:me.bundleIdentifier ?: @""])
            if (![a isEqual:me]) {
                [a activateWithOptions:NSApplicationActivateIgnoringOtherApps];
                return;
            }
        [NSApplication sharedApplication].delegate = it = [App new];
        NSApp.activationPolicy = NSApplicationActivationPolicyRegular;
        [NSApp run];
    }
}
