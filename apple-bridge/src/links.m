// Opening a web page behind the crate's links API: through UIKit on iPad and
// AppKit on the Mac.

#include <TargetConditionals.h>
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#else
#import <UIKit/UIKit.h>
#endif

void aftermine_apple_bridge_open_link(const char *text) {
    @autoreleasepool {
        NSString *string = [NSString stringWithUTF8String:text];
        NSURL *url = string == nil ? nil : [NSURL URLWithString:string];
        if (url == nil) {
            return;
        }
#if TARGET_OS_OSX
        [NSWorkspace.sharedWorkspace openURL:url];
#else
        [UIApplication.sharedApplication openURL:url
                                         options:@{}
                               completionHandler:nil];
#endif
    }
}
