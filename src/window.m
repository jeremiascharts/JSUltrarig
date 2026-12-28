// The app's window on a Mac: the page in the system's own web view (WKWebView), MIDI (Core MIDI) and the
// way out. What it asks for and is told is in `window.rs`, as for the one of Windows (`window.c`).
//
// The web view is as old as the system. Where it can't show UltraRig's editor as it is (before Safari
// 16.2), the page opens in a browser that can, and this window says so.
#import <Cocoa/Cocoa.h>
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

#define PAPER [NSColor colorWithSRGBRed:7 / 255. green:24 / 255. blue:25 / 255. alpha:1]
#define INK [NSColor colorWithSRGBRed:234 / 255. green:240 / 255. blue:234 / 255. alpha:1]

static NSString *const IN_BROWSER =
    @"JS UltraRig está abierto en tu navegador.\n\nDeja esta ventana abierta mientras tocas: al cerrarla se apaga.";
static NSString *const TOO_OLD =
    @"Este Mac no puede mostrar aquí el editor de UltraRig, así que se ha abierto en el navegador.\n\n"
    @"Si no se ve bien, instala Google Chrome y vuelve a abrir la app.\n\n"
    @"Deja esta ventana abierta mientras tocas: al cerrarla se apaga.";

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

@interface App : NSObject <NSApplicationDelegate, NSWindowDelegate, WKNavigationDelegate, WKUIDelegate, WKDownloadDelegate>
@end

@implementation App {
    NSWindow *window;
    WKWebView *web;
    NSTextField *words;
    NSButton *open;
    NSURL *page;
    id awake;               // (or macOS slows down a program whose window nobody sees)
    BOOL old, asking, leaving;
    int deaths;
    MIDIClientRef client;
    MIDIPortRef port;
    MIDIEndpointRef plugged;
}

static App *it;

// ---- What is seen

- (void)say:(NSString *)text
{
    [web removeFromSuperview];
    web.navigationDelegate = nil;
    web = nil;
    words.stringValue = text;
    words.hidden = NO;
}

/// The page in the person's browser; if this Mac is old, in one that isn't, if there is one.
- (void)browse:(id)sender
{
    NSWorkspace *all = NSWorkspace.sharedWorkspace;
    NSURL *with = nil;
    for (NSString *name in old ? @[ @"com.google.Chrome", @"com.microsoft.edgemac", @"com.brave.Browser",
                                    @"com.vivaldi.Vivaldi", @"com.operasoftware.Opera", @"org.mozilla.firefox" ] : @[])
        with = with ?: [all URLForApplicationWithBundleIdentifier:name];
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"        // (what came instead needs macOS 10.15)
    if (!(with && [all openURLs:@[ page ] withApplicationAtURL:with options:0 configuration:@{} error:nil]) &&
        ![all openURL:page])
        [self say:[@"No se pudo abrir ningún navegador. Abre en uno esta dirección:\n\n"
                      stringByAppendingString:page.absoluteString]];
#pragma clang diagnostic pop
}

- (void)inBrowser:(NSString *)why
{
    app_note(units([@"Ventana: " stringByAppendingString:why]));
    [self say:old ? TOO_OLD : IN_BROWSER];
    open.hidden = NO;
    [self browse:nil];
}

- (void)load
{
    [web loadRequest:[NSURLRequest requestWithURL:page]];
}

- (void)webView:(WKWebView *)w didFinishNavigation:(WKNavigation *)n
{
    // (the newest of what UltraRig's page is drawn with)
    NSString *ask = @"CSS.supports('color', 'color-mix(in srgb, red, blue)') && CSS.supports('selector(:has(a))')";
    [w evaluateJavaScript:ask completionHandler:^(id can, NSError *e) {
        if (w != self->web)
            return;
        if (![can isKindOfClass:NSNumber.class] || ![can boolValue]) {
            self->old = YES;
            return [self inBrowser:@"el WebKit de este macOS es anterior a la página"];
        }
        w.hidden = NO;
        self->words.hidden = YES;
        [self->window makeFirstResponder:w];
        app_opened();
    }];
}

- (void)webView:(WKWebView *)w didFailProvisionalNavigation:(WKNavigation *)n withError:(NSError *)e
{
    if (w.hidden)
        [self inBrowser:e.localizedDescription];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)w
{
    if (++deaths > 3)
        return [self inBrowser:@"la página se cierra sola"];
    app_note(units(@"Ventana: la página se cerró sola, y se carga otra vez"));
    [self load];
}

// ---- Where the page can go: its own addresses and those of its pedals. The rest is for the browser

- (void)webView:(WKWebView *)w
    decidePolicyForNavigationAction:(WKNavigationAction *)a
                    decisionHandler:(void (^)(WKNavigationActionPolicy))decide
{
    NSURL *to = a.request.URL;
    if (@available(macOS 11.3, *))
        if (a.shouldPerformDownload)
            return decide(WKNavigationActionPolicyDownload);
    BOOL ours = [to.scheme isEqual:@"http"] && [to.host isEqual:page.host];
    BOOL inside = ours || [@[ @"about", @"data", @"blob" ] containsObject:to.scheme ?: @""];
    if (a.targetFrame && (a.targetFrame.mainFrame ? ours && [to.port isEqual:page.port] : inside))
        return decide(WKNavigationActionPolicyAllow);
    if ([@[ @"http", @"https", @"mailto" ] containsObject:to.scheme ?: @""])
        [NSWorkspace.sharedWorkspace openURL:to];
    decide(WKNavigationActionPolicyCancel);
}

- (void)webView:(WKWebView *)w
    runOpenPanelWithParameters:(WKOpenPanelParameters *)what
              initiatedByFrame:(WKFrameInfo *)frame
             completionHandler:(void (^)(NSArray<NSURL *> *))done
{
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.allowsMultipleSelection = what.allowsMultipleSelection;
    [panel beginSheetModalForWindow:window completionHandler:^(NSModalResponse said) {
        done(said == NSModalResponseOK ? panel.URLs : nil);
    }];
}

- (void)webView:(WKWebView *)w navigationAction:(WKNavigationAction *)a didBecomeDownload:(WKDownload *)d
    API_AVAILABLE(macos(11.3))
{
    d.delegate = self;
}

- (void)download:(WKDownload *)d
    decideDestinationUsingResponse:(NSURLResponse *)r
                 suggestedFilename:(NSString *)name
                 completionHandler:(void (^)(NSURL *))done API_AVAILABLE(macos(11.3))
{
    NSSavePanel *panel = [NSSavePanel savePanel];
    panel.nameFieldStringValue = name;
    [panel beginSheetModalForWindow:window completionHandler:^(NSModalResponse said) {
        if (said != NSModalResponseOK)
            return done(nil);
        // (it has been asked whether it can take its place, and a download never does)
        [NSFileManager.defaultManager removeItemAtURL:panel.URL error:nil];
        done(panel.URL);
    }];
}

- (void)download:(WKDownload *)d didFailWithError:(NSError *)e resumeData:(NSData *)rest API_AVAILABLE(macos(11.3))
{
    if (e.code == NSURLErrorCancelled)
        return;
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"No se pudo guardar el archivo";
    alert.informativeText = e.localizedDescription;
    [alert beginSheetModalForWindow:window completionHandler:nil];
}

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

    NSView *inside = window.contentView;
    NSRect middle = NSInsetRect(inside.bounds, (inside.bounds.size.width - 560) / 2, 0);
    words = [NSTextField wrappingLabelWithString:@"Abriendo JS UltraRig…"];
    words.alignment = NSTextAlignmentCenter;
    words.font = [NSFont systemFontOfSize:16];
    words.textColor = INK;
    words.frame = NSMakeRect(middle.origin.x, inside.bounds.size.height / 2, 560, 220);
    open = [NSButton buttonWithTitle:@"Abrir la página otra vez" target:self action:@selector(browse:)];
    open.hidden = YES;
    open.frame = NSMakeRect(middle.origin.x + 170, inside.bounds.size.height / 2 - 50, 220, 32);
    for (NSView *v in @[ words, open ]) {
        v.autoresizingMask = NSViewMinXMargin | NSViewMaxXMargin | NSViewMinYMargin | NSViewMaxYMargin;
        [inside addSubview:v];
    }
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
        return [self say:taken(text)];
    page = [NSURL URLWithString:taken(text)];
    // (Core MIDI may take a second to answer the first time)
    [self performSelector:@selector(listen) withObject:nil afterDelay:0.5];

    NSString *version = [NSBundle bundleForClass:WKWebView.class].infoDictionary[@"CFBundleVersion"];
    if (NSEvent.modifierFlags & NSEventModifierFlagShift)
        return [self inBrowser:@"con Mayús"];
    if (!app_may_open(units([@"WebKit " stringByAppendingString:version ?: @""])))
        return [self inBrowser:@"la última vez no llegó a abrirse"];
    WKWebViewConfiguration *how = [WKWebViewConfiguration new];
    if (@available(macOS 12.3, *))
        how.preferences.elementFullscreenEnabled = YES;
    web = [[WKWebView alloc] initWithFrame:window.contentView.bounds configuration:how];
    web.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    web.navigationDelegate = self;
    web.UIDelegate = self;
    web.hidden = YES;       // (until there is something to see: it is white)
    [window.contentView addSubview:web];
    [self load];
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
