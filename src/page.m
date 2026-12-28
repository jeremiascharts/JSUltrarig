#import "page.h"
#import <WebKit/WebKit.h>

#define INK [NSColor colorWithSRGBRed:234 / 255. green:240 / 255. blue:234 / 255. alpha:1]

static NSString *const IN_BROWSER = @"JS UltraRig está abierto en tu navegador.";
static NSString *const TOO_OLD =
    @"Este Mac no puede mostrar aquí el editor de UltraRig, así que se ha abierto en el navegador.\n\n"
    @"Si no se ve bien, instala Google Chrome y vuelve a intentarlo.";

@interface NAMED (Page) () <WKNavigationDelegate, WKUIDelegate, WKDownloadDelegate>
@end

@implementation NAMED (Page) {
    WKWebView *web;
    NSTextField *words;
    NSButton *open;
    NSURL *page;
    BOOL old;
    int deaths;
}

- (instancetype)initWithFrame:(NSRect)frame
{
    self = [super initWithFrame:frame];
    if (@available(macOS 10.14, *))
        self.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    NSRect middle = NSInsetRect(self.bounds, (self.bounds.size.width - 560) / 2, 0);
    words = [NSTextField wrappingLabelWithString:@"Abriendo JS UltraRig…"];
    words.alignment = NSTextAlignmentCenter;
    words.font = [NSFont systemFontOfSize:16];
    words.textColor = INK;
    words.frame = NSMakeRect(middle.origin.x, self.bounds.size.height / 2, 560, 220);
    open = [NSButton buttonWithTitle:@"Abrir la página otra vez" target:self action:@selector(browse)];
    open.hidden = YES;
    open.frame = NSMakeRect(middle.origin.x + 170, self.bounds.size.height / 2 - 50, 220, 32);
    for (NSView *v in @[ words, open ]) {
        v.autoresizingMask = NSViewMinXMargin | NSViewMaxXMargin | NSViewMinYMargin | NSViewMaxYMargin;
        [self addSubview:v];
    }
    return self;
}

- (void)drawRect:(NSRect)what
{
    [PAPER set];
    NSRectFill(what);
}

- (void)say:(NSString *)text
{
    [web removeFromSuperview];
    web.navigationDelegate = nil;
    web = nil;
    words.stringValue = text;
    words.hidden = NO;
    open.hidden = YES;
}

- (void)show:(NSURL *)what
{
    [self say:words.stringValue];
    page = what;
    WKWebViewConfiguration *how = [WKWebViewConfiguration new];
    if (@available(macOS 12.3, *))
        how.preferences.elementFullscreenEnabled = YES;
    web = [[WKWebView alloc] initWithFrame:self.bounds configuration:how];
    web.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    web.navigationDelegate = self;
    web.UIDelegate = self;
    web.hidden = YES;       // (until there is something to see: it is white)
    [self addSubview:web];
    [self load];
}

- (void)load
{
    [web loadRequest:[NSURLRequest requestWithURL:page]];
}

/// In the person's browser; if this Mac is old, in one that isn't, if there is one.
- (void)browse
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

- (void)show:(NSURL *)what inBrowser:(NSString *)why
{
    if (self.note)
        self.note(why);
    page = what;
    [self say:[old ? TOO_OLD : IN_BROWSER stringByAppendingString:self.also ?: @""]];
    open.hidden = NO;
    [self browse];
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
            return [self show:self->page inBrowser:@"el WebKit de este macOS es anterior a la página"];
        }
        w.hidden = NO;
        self->words.hidden = YES;
        if (self.opened)
            self.opened(w);
    }];
}

- (void)webView:(WKWebView *)w didFailProvisionalNavigation:(WKNavigation *)n withError:(NSError *)e
{
    if (w.hidden)
        [self show:page inBrowser:e.localizedDescription];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)w
{
    if (++deaths > 3)
        return [self show:page inBrowser:@"la página se cierra sola"];
    if (self.note)
        self.note(@"la página se cerró sola, y se carga otra vez");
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
    [panel beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse said) {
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
    [panel beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse said) {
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
    [alert beginSheetModalForWindow:self.window completionHandler:nil];
}

@end
