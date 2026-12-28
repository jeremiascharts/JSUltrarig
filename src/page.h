// The page in the system's own web view (WKWebView): in the app's window, and in the plugin's. The web view
// is as old as the system: where it can't show UltraRig's editor as it is (before Safari 16.2), the page
// opens in a browser that can, and this says so.
#import <Cocoa/Cocoa.h>

// (in a DAW the names of the classes are everybody's: the plugin gives them others)
#ifndef NAMED
#define NAMED(x) x
#endif

#define PAPER [NSColor colorWithSRGBRed:7 / 255. green:24 / 255. blue:25 / 255. alpha:1]

@interface NAMED (Page) : NSView
/// What else is said while it is in a browser.
@property(copy) NSString *also;
/// What is done once it is seen, and with what goes wrong.
@property(copy) void (^opened)(NSView *web);
@property(copy) void (^note)(NSString *text);
/// Words, and no page.
- (void)say:(NSString *)text;
- (void)show:(NSURL *)page;
- (void)show:(NSURL *)page inBrowser:(NSString *)why;
@end
