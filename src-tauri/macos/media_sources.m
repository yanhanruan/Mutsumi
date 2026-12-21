// Mutsumi: per-source now-playing watcher for the macOS source switcher.
//
// The vendored mediaremote-adapter only reports the source macOS has elected
// as "now playing". This file lists every source instead. It is our own code
// (not upstream), compiled by build.rs into the same MediaRemoteAdapter
// .framework and run by media-sources.pl inside the system /usr/bin/perl,
// which is what lets it talk to MediaRemote on macOS 15.4+.
//
// Reading is per source; controlling is not. MediaRemote delivers commands to
// the elected source whatever player they are addressed to, so the app shows
// non-elected sources read-only (see docs/MACOS-ADAPTATION-PLAN.md, M1).
//
// Output: one JSON line on stdout whenever the list changes,
//   {"type":"sources","sources":[{"bundleIdentifier":..., ...}, ...]}
// using the same payload keys as the adapter's `stream --micros`. The loop
// exits when its parent process goes away.

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>

#include <dlfcn.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

#define MEDIA_REMOTE_PATH \
    "/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote"

static const useconds_t kPollIntervalMicros = 1000 * 1000;
static const int64_t kReplyTimeoutNanos = 2 * NSEC_PER_SEC;
static const unsigned int kPlaybackStatePlaying = 1;

typedef void (^ClientsCompletion)(NSArray *clients);
typedef void (^InfoCompletion)(NSDictionary *info, id unused);
typedef void (^StateCompletion)(unsigned int state);

typedef void (*GetClients_t)(dispatch_queue_t, ClientsCompletion);
typedef id (*GetLocalOrigin_t)(void);
// Follows the CoreFoundation create rule: the caller owns the result.
typedef CFTypeRef (*PlayerPathCreate_t)(CFTypeRef origin, CFTypeRef client,
                                        CFTypeRef player);
typedef void (*GetInfoForPlayer_t)(id path, BOOL includeArtwork,
                                   dispatch_queue_t, InfoCompletion);
typedef void (*GetStateForPlayer_t)(id path, dispatch_queue_t,
                                    StateCompletion);
typedef NSString *(*ClientString_t)(id client);
typedef int (*ClientPID_t)(id client);

typedef struct {
    GetClients_t getClients;
    GetLocalOrigin_t localOrigin;
    PlayerPathCreate_t playerPathCreate;
    GetInfoForPlayer_t infoForPlayer;
    GetStateForPlayer_t stateForPlayer;  // optional: falls back to the rate
    ClientString_t bundleIdentifier;
    ClientString_t parentBundleIdentifier;  // optional
    ClientString_t displayName;             // optional
    ClientPID_t processIdentifier;          // optional
} MediaRemoteSources;

static bool loadMediaRemote(MediaRemoteSources *mr) {
    void *handle = dlopen(MEDIA_REMOTE_PATH, RTLD_NOW);
    if (handle == NULL) {
        return false;
    }
    mr->getClients = dlsym(handle, "MRMediaRemoteGetNowPlayingClients");
    mr->localOrigin = dlsym(handle, "MRMediaRemoteGetLocalOrigin");
    mr->playerPathCreate = dlsym(handle, "MRNowPlayingPlayerPathCreate");
    mr->infoForPlayer =
        dlsym(handle, "MRMediaRemoteGetNowPlayingInfoForPlayer");
    mr->stateForPlayer =
        dlsym(handle, "MRMediaRemoteGetPlaybackStateForPlayer");
    mr->bundleIdentifier =
        dlsym(handle, "MRNowPlayingClientGetBundleIdentifier");
    mr->parentBundleIdentifier =
        dlsym(handle, "MRNowPlayingClientGetParentAppBundleIdentifier");
    mr->displayName = dlsym(handle, "MRNowPlayingClientGetDisplayName");
    mr->processIdentifier =
        dlsym(handle, "MRNowPlayingClientGetProcessIdentifier");
    return mr->getClients && mr->localOrigin && mr->playerPathCreate &&
           mr->infoForPlayer && mr->bundleIdentifier;
}

static NSString *nonEmptyString(id value) {
    return [value isKindOfClass:[NSString class]] && [value length] > 0
               ? value
               : nil;
}

static NSNumber *finiteNumber(id value) {
    return [value isKindOfClass:[NSNumber class]] &&
                   isfinite([value doubleValue])
               ? value
               : nil;
}

static NSNumber *micros(id seconds) {
    NSNumber *number = finiteNumber(seconds);
    return number ? @(floor([number doubleValue] * 1000 * 1000)) : nil;
}

// Display name of the app that owns a source: the parent app for helper
// processes (browser renderers), cached because it never changes.
static NSString *appName(NSString *appID, NSString *fallback,
                         NSMutableDictionary *cache) {
    NSString *cached = cache[appID];
    if (cached != nil) {
        return cached;
    }
    NSRunningApplication *app =
        [NSRunningApplication runningApplicationsWithBundleIdentifier:appID]
            .firstObject;
    NSString *name = nonEmptyString(app.localizedName) ?: fallback;
    if (name != nil) {
        cache[appID] = name;
    }
    return name;
}

static NSMutableDictionary *describeClient(const MediaRemoteSources *mr,
                                           id client,
                                           NSMutableDictionary *names) {
    NSMutableDictionary *row = [NSMutableDictionary dictionary];
    NSString *bundle = nonEmptyString(mr->bundleIdentifier(client));
    NSString *parent = mr->parentBundleIdentifier
                           ? nonEmptyString(mr->parentBundleIdentifier(client))
                           : nil;
    NSString *display =
        mr->displayName ? nonEmptyString(mr->displayName(client)) : nil;
    if (bundle != nil) {
        row[@"bundleIdentifier"] = bundle;
    }
    if (parent != nil) {
        row[@"parentApplicationBundleIdentifier"] = parent;
    }
    NSString *appID = parent ?: bundle;
    NSString *name = appID ? appName(appID, display, names) : display;
    if (name != nil) {
        row[@"name"] = name;
    }
    if (mr->processIdentifier) {
        row[@"processIdentifier"] = @(mr->processIdentifier(client));
    }
    return row;
}

static void addInfo(NSMutableDictionary *row, NSDictionary *info) {
    if (![info isKindOfClass:[NSDictionary class]]) {
        return;
    }
    NSString *title = nonEmptyString(info[@"kMRMediaRemoteNowPlayingInfoTitle"]);
    NSString *artist =
        nonEmptyString(info[@"kMRMediaRemoteNowPlayingInfoArtist"]);
    NSNumber *rate =
        finiteNumber(info[@"kMRMediaRemoteNowPlayingInfoPlaybackRate"]);
    NSNumber *duration = micros(info[@"kMRMediaRemoteNowPlayingInfoDuration"]);
    NSNumber *elapsed =
        micros(info[@"kMRMediaRemoteNowPlayingInfoElapsedTime"]);
    id timestamp = info[@"kMRMediaRemoteNowPlayingInfoTimestamp"];
    if (title != nil) {
        row[@"title"] = title;
    }
    if (artist != nil) {
        row[@"artist"] = artist;
    }
    if (rate != nil) {
        row[@"playbackRate"] = rate;
    }
    if (duration != nil) {
        row[@"durationMicros"] = duration;
    }
    if (elapsed != nil) {
        row[@"elapsedTimeMicros"] = elapsed;
    }
    if ([timestamp isKindOfClass:[NSDate class]]) {
        row[@"timestampEpochMicros"] =
            @(floor([timestamp timeIntervalSince1970] * 1000 * 1000));
    }
}

// One snapshot of every source, or nil when MediaRemote did not answer in
// time (the caller skips that round instead of reporting a partial list).
static NSArray *collectSources(const MediaRemoteSources *mr,
                               dispatch_queue_t queue,
                               NSMutableDictionary *names) {
    id origin = mr->localOrigin();
    if (origin == nil) {
        return nil;
    }
    // Rows are only touched on `queue`, which is serial.
    NSMutableArray<NSMutableDictionary *> *rows = [NSMutableArray array];
    dispatch_group_t group = dispatch_group_create();
    dispatch_group_enter(group);
    mr->getClients(queue, ^(NSArray *clients) {
      for (id client in clients) {
          NSMutableDictionary *row = describeClient(mr, client, names);
          [rows addObject:row];
          id path = CFBridgingRelease(mr->playerPathCreate(
              (__bridge CFTypeRef)origin, (__bridge CFTypeRef)client, NULL));
          if (path == nil) {
              continue;
          }
          dispatch_group_enter(group);
          mr->infoForPlayer(path, NO, queue, ^(NSDictionary *info, __unused id artwork) {
            addInfo(row, info);
            dispatch_group_leave(group);
          });
          if (mr->stateForPlayer) {
              dispatch_group_enter(group);
              mr->stateForPlayer(path, queue, ^(unsigned int state) {
                row[@"playbackState"] = @(state);
                dispatch_group_leave(group);
              });
          }
      }
      dispatch_group_leave(group);
    });
    if (dispatch_group_wait(group, dispatch_time(DISPATCH_TIME_NOW,
                                                 kReplyTimeoutNanos)) != 0) {
        return nil;
    }

    __block NSMutableArray *result = [NSMutableArray array];
    dispatch_sync(queue, ^{
      for (NSMutableDictionary *row in rows) {
          NSNumber *state = row[@"playbackState"];
          [row removeObjectForKey:@"playbackState"];
          bool playing = state != nil
                             ? state.unsignedIntValue == kPlaybackStatePlaying
                             : [row[@"playbackRate"] doubleValue] > 0;
          row[@"playing"] = @(playing);
          [result addObject:[row copy]];
      }
    });
    return result;
}

static NSString *serialize(NSArray *sources) {
    NSDictionary *message = @{@"type" : @"sources", @"sources" : sources};
    if (![NSJSONSerialization isValidJSONObject:message]) {
        return nil;
    }
    NSData *data =
        [NSJSONSerialization dataWithJSONObject:message
                                        options:NSJSONWritingSortedKeys
                                          error:nil];
    return data ? [[NSString alloc] initWithData:data
                                        encoding:NSUTF8StringEncoding]
                : nil;
}

// Entry point called by media-sources.pl. Never returns normally.
__attribute__((visibility("default"))) void mutsumi_media_sources(void) {
    MediaRemoteSources mr = {0};
    if (!loadMediaRemote(&mr)) {
        fputs("MediaRemote per-source functions are unavailable\n", stderr);
        exit(1);
    }
    dispatch_queue_t queue =
        dispatch_queue_create("mutsumi.media-sources", DISPATCH_QUEUE_SERIAL);
    NSMutableDictionary *names = [NSMutableDictionary dictionary];
    NSString *last = nil;
    const pid_t parent = getppid();
    while (getppid() == parent) {
        @autoreleasepool {
            NSArray *sources = collectSources(&mr, queue, names);
            NSString *line = sources ? serialize(sources) : nil;
            if (line != nil && ![line isEqualToString:last]) {
                if (fprintf(stdout, "%s\n", line.UTF8String) < 0 ||
                    fflush(stdout) != 0) {
                    exit(0);  // the reader went away
                }
                last = line;
            }
        }
        usleep(kPollIntervalMicros);
    }
    exit(0);
}
