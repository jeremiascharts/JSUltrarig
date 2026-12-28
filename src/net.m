// Files from the internet as macOS itself gets them, for `net.rs`: its proxy and its certificates. (On a
// Mac of 2018, those that `curl` has no longer open GitHub.)
#import <Foundation/Foundation.h>

typedef int (*taking)(void *with, const uint8_t *bytes, size_t n);

@interface Get : NSObject <NSURLSessionDataDelegate>
@end

@implementation Get {
  @public
    taking take;
    void *with;
    int end;
    dispatch_semaphore_t over;
}

- (void)URLSession:(NSURLSession *)s
                          task:(NSURLSessionTask *)t
    willPerformHTTPRedirection:(NSHTTPURLResponse *)r
                    newRequest:(NSURLRequest *)to
             completionHandler:(void (^)(NSURLRequest *))go
{
    go([to.URL.scheme isEqual:@"https"] ? to : nil);
}

- (void)URLSession:(NSURLSession *)s
              dataTask:(NSURLSessionDataTask *)t
    didReceiveResponse:(NSURLResponse *)r
     completionHandler:(void (^)(NSURLSessionResponseDisposition))go
{
    NSInteger status = [(NSHTTPURLResponse *)r statusCode];
    end = status == 200 ? 0 : (int)status;
    go(end ? NSURLSessionResponseCancel : NSURLSessionResponseAllow);
}

- (void)URLSession:(NSURLSession *)s dataTask:(NSURLSessionDataTask *)t didReceiveData:(NSData *)data
{
    [data enumerateByteRangesUsingBlock:^(const void *bytes, NSRange range, BOOL *stop) {
        *stop = !self->take(self->with, bytes, range.length);
        if (*stop)
            [t cancel];
    }];
}

- (void)URLSession:(NSURLSession *)s task:(NSURLSessionTask *)t didCompleteWithError:(NSError *)e
{
    if (e && !end)
        end = (int)e.code;
    dispatch_semaphore_signal(over);
}

@end

/// Waits until `take` has had it all, in pieces, or answers 0. What comes back is 0 if it is whole, the
/// status if it isn't 200, or an error of `NSURLErrorDomain`: those are negative.
int web_get(const char *url, const char *agent, taking take, void *with)
{
    @autoreleasepool {
        Get *get = [Get new];
        get->take = take;
        get->with = with;
        get->over = dispatch_semaphore_create(0);
        NSURLSessionConfiguration *how = NSURLSessionConfiguration.ephemeralSessionConfiguration;
        how.HTTPAdditionalHeaders = @{@"User-Agent" : @(agent)};
        how.timeoutIntervalForRequest = 30;     // (without anything coming)
        NSURLSession *session = [NSURLSession sessionWithConfiguration:how delegate:get delegateQueue:nil];
        [[session dataTaskWithURL:[NSURL URLWithString:@(url)]] resume];
        [session finishTasksAndInvalidate];
        dispatch_semaphore_wait(get->over, DISPATCH_TIME_FOREVER);
        return get->end;
    }
}
