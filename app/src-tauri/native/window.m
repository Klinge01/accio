// Other applications' windows, through the Accessibility API. Rust owns every decision;
// this file reads and writes window frames, lists the displays and reports the next
// change of a modifier key.

#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#include <stdbool.h>

// In the coordinates windows use: points, origin at the top left of the main display.
typedef struct {
  double x, y, width, height;
} accio_rect;

// An application that does not answer within this many seconds is given up on.
static const float ANSWER_WITHIN = 1.0;

// The focused window of the application `pid`, or NULL. The caller releases it with
// `accio_window_release`.
void *accio_window_focused(int pid) {
  AXUIElementRef app = AXUIElementCreateApplication(pid);
  if (!app) return NULL;
  AXUIElementSetMessagingTimeout(app, ANSWER_WITHIN);
  CFTypeRef window = NULL;
  if (AXUIElementCopyAttributeValue(app, kAXFocusedWindowAttribute, &window) != kAXErrorSuccess || !window) {
    window = NULL;
    // Some applications only say which window is their main one.
    AXUIElementCopyAttributeValue(app, kAXMainWindowAttribute, &window);
  }
  CFRelease(app);
  if (!window) return NULL;
  if (CFGetTypeID(window) != AXUIElementGetTypeID()) {
    CFRelease(window);
    return NULL;
  }
  AXUIElementSetMessagingTimeout((AXUIElementRef)window, ANSWER_WITHIN);
  return (void *)window;
}

void accio_window_release(void *window) {
  if (window) CFRelease(window);
}

bool accio_window_same(void *first, void *second) { return first && second && CFEqual(first, second); }

bool accio_window_frame(void *window, accio_rect *frame) {
  AXUIElementRef element = window;
  CFTypeRef position = NULL;
  CFTypeRef size = NULL;
  CGPoint origin;
  CGSize extent;
  bool read = AXUIElementCopyAttributeValue(element, kAXPositionAttribute, &position) == kAXErrorSuccess &&
              AXUIElementCopyAttributeValue(element, kAXSizeAttribute, &size) == kAXErrorSuccess &&
              AXValueGetValue(position, kAXValueTypeCGPoint, &origin) &&
              AXValueGetValue(size, kAXValueTypeCGSize, &extent);
  if (position) CFRelease(position);
  if (size) CFRelease(size);
  if (read) *frame = (accio_rect){origin.x, origin.y, extent.width, extent.height};
  return read;
}

// 0: the window can be moved and resized. 1: it can only be moved. 2: neither, or it is
// in full screen.
int accio_window_limits(void *window) {
  AXUIElementRef element = window;
  CFTypeRef full = NULL;
  bool filling = AXUIElementCopyAttributeValue(element, CFSTR("AXFullScreen"), &full) == kAXErrorSuccess && full &&
                 CFGetTypeID(full) == CFBooleanGetTypeID() && CFBooleanGetValue(full);
  if (full) CFRelease(full);
  if (filling) return 2;
  Boolean movable = false;
  Boolean resizable = false;
  AXUIElementIsAttributeSettable(element, kAXPositionAttribute, &movable);
  if (!movable) return 2;
  AXUIElementIsAttributeSettable(element, kAXSizeAttribute, &resizable);
  return resizable ? 0 : 1;
}

static bool set_value(AXUIElementRef element, CFStringRef attribute, AXValueType type, const void *value) {
  AXValueRef boxed = AXValueCreate(type, value);
  if (!boxed) return false;
  bool set = AXUIElementSetAttributeValue(element, attribute, boxed) == kAXErrorSuccess;
  CFRelease(boxed);
  return set;
}

// Moves the window to `frame`, and gives it that size when `resize` is set.
bool accio_window_set_frame(void *window, accio_rect frame, bool resize) {
  AXUIElementRef element = window;
  CGPoint origin = CGPointMake(frame.x, frame.y);
  CGSize extent = CGSizeMake(frame.width, frame.height);
  // Applications that turn on this attribute for assistive tools animate every change of
  // their frame, which makes the steps below arrive out of order. It is off for the move.
  AXUIElementRef app = NULL;
  pid_t pid = 0;
  bool enhanced = false;
  if (AXUIElementGetPid(element, &pid) == kAXErrorSuccess && (app = AXUIElementCreateApplication(pid))) {
    AXUIElementSetMessagingTimeout(app, ANSWER_WITHIN);
    CFTypeRef value = NULL;
    enhanced = AXUIElementCopyAttributeValue(app, CFSTR("AXEnhancedUserInterface"), &value) == kAXErrorSuccess &&
               value && CFGetTypeID(value) == CFBooleanGetTypeID() && CFBooleanGetValue(value);
    if (value) CFRelease(value);
    if (enhanced) AXUIElementSetAttributeValue(app, CFSTR("AXEnhancedUserInterface"), kCFBooleanFalse);
  }
  // A window may not grow past the edge of its display, so it is sized where it is, moved,
  // and sized again where it has the room.
  if (resize) set_value(element, kAXSizeAttribute, kAXValueTypeCGSize, &extent);
  bool moved = set_value(element, kAXPositionAttribute, kAXValueTypeCGPoint, &origin);
  if (resize) set_value(element, kAXSizeAttribute, kAXValueTypeCGSize, &extent);
  if (app) {
    if (enhanced) AXUIElementSetAttributeValue(app, CFSTR("AXEnhancedUserInterface"), kCFBooleanTrue);
    CFRelease(app);
  }
  return moved;
}

// The usable area of a display: the display without the menu bar and the Dock. AppKit
// measures from the bottom left of the main display, windows from its top left, which is
// `top` above that.
static accio_rect usable_area(NSScreen *screen, CGFloat top) {
  NSRect usable = screen.visibleFrame;
  return (accio_rect){usable.origin.x, top - NSMaxY(usable), usable.size.width, usable.size.height};
}

// The usable area of each display. Returns how many were written. Main thread.
int accio_window_areas(accio_rect *areas, int limit) {
  @autoreleasepool {
    NSArray<NSScreen *> *screens = NSScreen.screens;
    if (screens.count == 0) return 0;
    CGFloat top = NSMaxY(screens[0].frame);
    int count = 0;
    for (NSScreen *screen in screens) {
      if (count == limit) break;
      areas[count] = usable_area(screen, top);
      count += 1;
    }
    return count;
  }
}

// The usable area of the display the mouse pointer is on. False without a display. Any
// thread: the displays are read on the main one.
bool accio_window_pointer_area(accio_rect *area) {
  __block bool found = false;
  void (^read)(void) = ^{
    @autoreleasepool {
      NSArray<NSScreen *> *screens = NSScreen.screens;
      if (screens.count == 0) return;
      NSPoint pointer = NSEvent.mouseLocation;
      // Between two displays for a moment, the pointer counts as on the main one.
      NSScreen *under = screens[0];
      for (NSScreen *screen in screens) {
        if (NSMouseInRect(pointer, screen.frame, NO)) {
          under = screen;
          break;
        }
      }
      *area = usable_area(under, NSMaxY(screens[0].frame));
      found = true;
    }
  };
  if (NSThread.isMainThread) {
    read();
  } else {
    dispatch_sync(dispatch_get_main_queue(), read);
  }
  return found;
}

// The system alert sound.
void accio_window_refuse(void) {
  dispatch_async(dispatch_get_main_queue(), ^{
    NSBeep();
  });
}

static id global_monitor;
static id local_monitor;

// Calls `handler` once, on the main thread, when a modifier key next goes down or up, and
// stops listening. Does nothing while an earlier call still waits. Main thread.
void accio_modifiers_next(void (*handler)(void)) {
  if (global_monitor) return;
  void (^changed)(void) = ^{
    if (!global_monitor) return;
    [NSEvent removeMonitor:global_monitor];
    if (local_monitor) [NSEvent removeMonitor:local_monitor];
    global_monitor = nil;
    local_monitor = nil;
    handler();
  };
  // The global monitor sees other applications' events, the local one Accio's own.
  global_monitor = [NSEvent addGlobalMonitorForEventsMatchingMask:NSEventMaskFlagsChanged
                                                          handler:^(NSEvent *event) {
                                                            (void)event;
                                                            changed();
                                                          }];
  local_monitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskFlagsChanged
                                                        handler:^NSEvent *(NSEvent *event) {
                                                          changed();
                                                          return event;
                                                        }];
}
